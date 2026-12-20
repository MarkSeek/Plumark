//! Loaded font faces and font manager.

use crate::system::{
    candidate_paths, family_from_path, ITALIC_FAMILIES, MATH_FAMILIES, MATH_ITALIC_FAMILIES,
};
use memmap2::Mmap;
use rr_core::{FontId, Result, RrError};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Font byte source: a file mapping or heap data for tests.
#[derive(Debug, Clone)]
pub enum FontData {
    Mapped(Arc<Mmap>),
    Owned(Arc<[u8]>),
}

impl FontData {
    /// Borrow as a byte slice that swash can parse.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Mapped(map) => &**map,
            Self::Owned(data) => data,
        }
    }
}

/// A piece of loaded font data that swash can borrow and parse.
#[derive(Debug, Clone)]
pub struct FontFace {
    pub id: FontId,
    pub data: FontData,
    pub family: String,
    pub index: usize,
    /// Source path of the font file; DirectWrite needs to create the face from the same file to reuse glyph IDs.
    pub path: Option<PathBuf>,
    /// Whether this is a TTC/OTC collection, which determines the DirectWrite face type.
    pub is_collection: bool,
}

impl FontFace {
    /// Load a font via a read-only file mapping, avoiding loading the whole font file into the process's private heap.
    pub fn from_file(path: &Path, id: FontId) -> Result<Self> {
        let file = File::open(path)?;
        let map = unsafe { Mmap::map(&file) }?;
        let is_collection = matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("ttc" | "otc")
        );
        Self::from_data(
            FontData::Mapped(Arc::new(map)),
            id,
            family_from_path(path),
            Some(path.to_path_buf()),
            is_collection,
        )
    }

    pub fn from_bytes(data: Vec<u8>, id: FontId, family: String) -> Result<Self> {
        let data: Arc<[u8]> = data.into();
        Self::from_data(FontData::Owned(data), id, family, None, false)
    }

    fn from_data(
        data: FontData,
        id: FontId,
        family: String,
        path: Option<PathBuf>,
        is_collection: bool,
    ) -> Result<Self> {
        if swash::FontRef::from_index(data.as_bytes(), 0).is_none() {
            return Err(RrError::Font(format!("Could not parse font: {family}")));
        }
        Ok(Self {
            id,
            data,
            family,
            index: 0,
            path,
            is_collection,
        })
    }

    pub fn swash(&self) -> swash::FontRef<'_> {
        swash::FontRef::from_index(self.data.as_bytes(), self.index)
            .expect("font was validated at load time")
    }

    /// Whether this font contains the given character.
    pub fn has_char(&self, character: char) -> bool {
        self.swash().charmap().map(character) != 0
    }
}

/// System font collection and fallback chain.
#[derive(Debug, Clone)]
pub struct FontManager {
    faces: Vec<FontFace>,
    fallback_order: Vec<FontId>,
    next_id: u64,
}

impl Default for FontManager {
    fn default() -> Self {
        Self::new().unwrap_or_else(|_| Self {
            faces: Vec::new(),
            fallback_order: Vec::new(),
            next_id: 1,
        })
    }
}

impl FontManager {
    pub fn new() -> Result<Self> {
        let mut manager = Self {
            faces: Vec::new(),
            fallback_order: Vec::new(),
            next_id: 1,
        };
        for path in candidate_paths() {
            let id = FontId::new(manager.next_id);
            match FontFace::from_file(&path, id) {
                Ok(face) => {
                    manager.next_id += 1;
                    manager.fallback_order.push(id);
                    manager.faces.push(face);
                }
                Err(RrError::Io(_)) => continue,
                Err(error) => return Err(error),
            }
        }
        if manager.faces.is_empty() {
            return Err(RrError::Font("No usable system font found".to_owned()));
        }
        Ok(manager)
    }

    pub fn faces(&self) -> &[FontFace] {
        &self.faces
    }

    pub fn face(&self, id: FontId) -> Option<&FontFace> {
        self.faces.iter().find(|face| face.id == id)
    }

    pub fn default_font(&self) -> Result<FontId> {
        self.fallback_order
            .first()
            .copied()
            .ok_or_else(|| RrError::Font("Font fallback chain is empty".to_owned()))
    }

    /// Find a loaded font by family name (the file name stem).
    pub fn find_family(&self, family: &str) -> Option<FontId> {
        self.faces
            .iter()
            .find(|face| face.family.eq_ignore_ascii_case(family))
            .map(|face| face.id)
    }

    /// Find a true italic face for body text; falls back to synthetic shear if none exists.
    pub fn find_italic(&self) -> Option<FontId> {
        ITALIC_FAMILIES
            .iter()
            .find_map(|family| self.find_family(family))
    }

    /// Find an upright (serif) face for math formulas; falls back to the default font if not loaded.
    pub fn find_math(&self) -> Option<FontId> {
        MATH_FAMILIES
            .iter()
            .find_map(|family| self.find_family(family))
    }

    /// Find an italic (serif) face for math formulas; falls back to body italics or synthetic shear if not loaded.
    pub fn find_math_italic(&self) -> Option<FontId> {
        MATH_ITALIC_FAMILIES
            .iter()
            .find_map(|family| self.find_family(family))
    }

    /// Find the first font in fallback order that contains the given character.
    pub fn find_fallback(&self, character: char) -> Option<FontId> {
        self.fallback_order.iter().copied().find(|id| {
            self.face(*id)
                .map(|face| face.has_char(character))
                .unwrap_or(false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{FontFace, FontManager};
    use rr_core::FontId;

    #[test]
    fn rejects_invalid_font_bytes() {
        assert!(FontFace::from_bytes(vec![0, 1, 2], FontId::new(1), "bad".into()).is_err());
    }

    #[test]
    fn loads_an_italic_face_for_all_italic_text() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        assert!(
            manager.find_italic().is_some(),
            "the system should load at least one real italic face"
        );
    }

    #[test]
    fn loads_serif_faces_for_math_formulas() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        assert!(
            manager.find_math().is_some() && manager.find_math_italic().is_some(),
            "the system should load serif upright and italic faces for math formulas"
        );
    }
}
