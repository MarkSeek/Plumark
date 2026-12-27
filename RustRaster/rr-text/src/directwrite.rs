//! Windows DirectWrite glyph rasterization backend.
//!
//! Calls the system `dwrite.dll` through Microsoft's official `windows` crate, outputting ClearType
//! three-channel coverage masks. In line with Chrome / Firefox / Electron: text is rasterized
//! to a bitmap by the system, then blended into the CPU frame buffer by the custom-rendering engine based on subpixel coverage values.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::PathBuf;

use rr_core::{FontId, Result, RrError};
use rr_font::FontFace;
use rr_image::{GlyphMask, LcdImage};
use rr_render::{ClearTypeBlend, TextRenderingParams};
use windows::core::{Interface, HSTRING};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXTURE_CLEARTYPE_3x1, DWriteCreateFactory, IDWriteFactory, IDWriteFontFace,
    IDWriteRenderingParams, IDWriteRenderingParams1, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_FACE_TYPE_TRUETYPE, DWRITE_FONT_FACE_TYPE_TRUETYPE_COLLECTION,
    DWRITE_FONT_SIMULATIONS_BOLD, DWRITE_FONT_SIMULATIONS_NONE, DWRITE_FONT_SIMULATIONS_OBLIQUE,
    DWRITE_GLYPH_OFFSET, DWRITE_GLYPH_RUN, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PIXEL_GEOMETRY_BGR, DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL,
};

use crate::atlas::{GlyphBitmap, GlyphKey, STANDARD_BOLD_WEIGHT};

/// Number of bytes per pixel in a ClearType mask: the three subpixel channels R, G, B.
const BYTES_PER_PIXEL: usize = 3;

/// DirectWrite context: a shared factory and faces cached by (font, bold, italic).
pub(crate) struct DwContext {
    factory: IDWriteFactory,
    faces: HashMap<(FontId, bool, bool), IDWriteFontFace>,
    blend: ClearTypeBlend,
}

impl DwContext {
    /// Create a shared DWrite factory; returns None if the system lacks dwrite.dll so swash can be used as a fallback.
    pub(crate) fn new() -> Option<Self> {
        let factory =
            unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) }.ok()?;
        let blend = Self::read_blend(&factory);
        Some(Self {
            factory,
            faces: HashMap::new(),
            blend,
        })
    }

    /// Currently active coverage correction parameters, corrected by Microsoft's formula by default.
    pub(crate) fn blend(&self) -> ClearTypeBlend {
        self.blend
    }

    /// Read system ClearType rendering parameters; degrades to linear blending when PLUMARK_CLEARTYPE_LINEAR is set.
    fn read_blend(factory: &IDWriteFactory) -> ClearTypeBlend {
        if std::env::var_os("PLUMARK_CLEARTYPE_LINEAR").is_some() {
            return ClearTypeBlend::linear();
        }
        let Ok(params) = (unsafe { factory.CreateRenderingParams() }) else {
            return ClearTypeBlend::linear();
        };
        let params = Self::rendering_params(&params);
        ClearTypeBlend::new(params)
    }

    fn rendering_params(params: &IDWriteRenderingParams) -> TextRenderingParams {
        let cleartype_level = unsafe { params.GetClearTypeLevel() };
        let enhanced_contrast = unsafe { params.GetEnhancedContrast() };
        let grayscale_enhanced_contrast = params
            .cast::<IDWriteRenderingParams1>()
            .map(|params| unsafe { params.GetGrayscaleEnhancedContrast() })
            .unwrap_or(enhanced_contrast);
        TextRenderingParams {
            gamma: unsafe { params.GetGamma() },
            enhanced_contrast,
            grayscale_enhanced_contrast,
            cleartype_level,
            cleartype: cleartype_level > 0.0,
            pixel_geometry_bgr: unsafe { params.GetPixelGeometry() } == DWRITE_PIXEL_GEOMETRY_BGR,
        }
    }

    /// Rasterize a single glyph into a ClearType mask.
    pub(crate) fn rasterize(&mut self, face: &FontFace, key: GlyphKey) -> Result<GlyphBitmap> {
        let dwrite_face = self.font_face(face, key.weight >= STANDARD_BOLD_WEIGHT, key.oblique)?;
        let glyph_id = key.glyph_id;
        let advance = 0.0f32;
        let offset = DWRITE_GLYPH_OFFSET::default();
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(dwrite_face)),
            // With pixelsPerDip set to 1.0 and no transform, DIPs correspond one-to-one with physical pixels;
            // size_px has already been DPI-scaled by rr-frame, so it is used directly as the em size.
            fontEmSize: key.size_px as f32,
            glyphCount: 1,
            glyphIndices: &glyph_id,
            glyphAdvances: &advance,
            glyphOffsets: &offset,
            isSideways: false.into(),
            bidiLevel: 0,
        };
        let analysis = unsafe {
            self.factory.CreateGlyphRunAnalysis(
                &run,
                1.0,
                None,
                DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL,
                DWRITE_MEASURING_MODE_NATURAL,
                0.0,
                0.0,
            )
        };
        // DWRITE_GLYPH_RUN only borrows fontFace without incrementing the reference count; retrieve and release the cloned reference.
        let _face_guard = unsafe { ManuallyDrop::take(&mut run.fontFace) };
        let analysis = analysis.map_err(|error| {
            RrError::Font(format!("DirectWrite glyph analysis failed: {error}"))
        })?;

        let bounds = unsafe { analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_CLEARTYPE_3x1) }
            .map_err(|error| {
                RrError::Font(format!("DirectWrite failed to get glyph bounds: {error}"))
            })?;
        let width = (bounds.right - bounds.left).max(0) as u32;
        let height = (bounds.bottom - bounds.top).max(0) as u32;
        // DWrite's top is positive downward from the baseline (negative above); the atlas convention treats top as the distance above the baseline.
        let top = -bounds.top;
        if width == 0 || height == 0 {
            return Ok(GlyphBitmap {
                left: bounds.left,
                top,
                mask: GlyphMask::Lcd(LcdImage::new(0, 0)),
            });
        }

        let mut bytes = vec![0u8; (width as usize) * (height as usize) * BYTES_PER_PIXEL];
        unsafe { analysis.CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1, &bounds, &mut bytes) }
            .map_err(|error| {
            RrError::Font(format!(
                "DirectWrite failed to generate ClearType mask: {error}"
            ))
        })?;
        let mask = LcdImage::from_mask(width, height, bytes)?;
        Ok(GlyphBitmap {
            left: bounds.left,
            top,
            mask: GlyphMask::Lcd(mask),
        })
    }

    /// Create a DWrite face from the same font file as swash, ensuring glyph IDs match.
    ///
    /// Italics are generated during rasterization via DWrite's OBLIQUE simulation, and the mask retains ClearType
    /// subpixel antialiasing, which is sharper than per-row shifting at the blit stage.
    fn font_face(&mut self, face: &FontFace, bold: bool, oblique: bool) -> Result<IDWriteFontFace> {
        let key = (face.id, bold, oblique);
        if let Some(cached) = self.faces.get(&key) {
            return Ok(cached.clone());
        }
        let path: &PathBuf = face.path.as_ref().ok_or_else(|| {
            RrError::Font(format!(
                "font {:?} has no file path, so DirectWrite cannot be used",
                face.id
            ))
        })?;
        let lossy = path.to_string_lossy();
        let wide = HSTRING::from(lossy.as_ref());
        let file =
            unsafe { self.factory.CreateFontFileReference(&wide, None) }.map_err(|error| {
                RrError::Font(format!("DirectWrite failed to open font file: {error}"))
            })?;
        let face_type = if face.is_collection {
            DWRITE_FONT_FACE_TYPE_TRUETYPE_COLLECTION
        } else {
            DWRITE_FONT_FACE_TYPE_TRUETYPE
        };
        let mut simulations = DWRITE_FONT_SIMULATIONS_NONE;
        if bold {
            simulations |= DWRITE_FONT_SIMULATIONS_BOLD;
        }
        if oblique {
            simulations |= DWRITE_FONT_SIMULATIONS_OBLIQUE;
        }
        let dwrite_face = unsafe {
            self.factory
                .CreateFontFace(face_type, &[Some(file)], face.index as u32, simulations)
        }
        .map_err(|error| {
            RrError::Font(format!("DirectWrite failed to create font face: {error}"))
        })?;
        self.faces.insert(key, dwrite_face.clone());
        Ok(dwrite_face)
    }
}
