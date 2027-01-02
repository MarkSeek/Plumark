//! Scene data model: elements, styles, camera, tools, and drag state.

use rr_core::{Color, Rect, RectI};

/// A world-space point; `f64` keeps panning accurate over effectively unbounded coordinates.
pub type Point = [f64; 2];

/// Packed RGBA color (`0xAARRGGBB`), compatible with `rr_core::Color::to_rgba_u32`.
pub type Rgba = u32;

/// Excalidraw-inspired default stroke palette.
pub const STROKE_PALETTE: [Rgba; 6] = [
    0xff1e1e1e, 0xffe03131, 0xff2f9e44, 0xff1971c2, 0xfff08c00, 0xff9c36b5,
];

/// Excalidraw-inspired default fill palette; `None` means transparent.
pub const FILL_PALETTE: [Option<Rgba>; 6] = [
    None,
    Some(0xffffc9c9),
    Some(0xffb2f2bb),
    Some(0xffa5d8ff),
    Some(0xffffec99),
    Some(0xffd0bfff),
];

/// Available stroke widths in world units.
pub const WIDTH_PALETTE: [f32; 3] = [1.5, 2.5, 4.0];

/// Minimum and maximum zoom factors.
pub const MIN_ZOOM: f64 = 0.1;
pub const MAX_ZOOM: f64 = 8.0;

/// Stroke dash pattern, matching Excalidraw's solid / dashed / dotted styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl StrokeStyle {
    pub const ALL: [StrokeStyle; 3] =
        [StrokeStyle::Solid, StrokeStyle::Dashed, StrokeStyle::Dotted];

    /// Dash and gap lengths in world units before zoom/scaling by stroke width.
    pub fn dash(self) -> Option<(f32, f32)> {
        match self {
            StrokeStyle::Solid => None,
            StrokeStyle::Dashed => Some((8.0, 6.0)),
            StrokeStyle::Dotted => Some((1.5, 6.0)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StrokeStyle::Solid => "Solid",
            StrokeStyle::Dashed => "Dashed",
            StrokeStyle::Dotted => "Dotted",
        }
    }
}

/// How a filled shape's background is painted: diagonal hatching, cross-hatching, or solid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillStyle {
    Hachure,
    CrossHatch,
    #[default]
    Solid,
}

impl FillStyle {
    pub const ALL: [FillStyle; 3] = [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Solid];

    pub fn tag(self) -> &'static str {
        match self {
            FillStyle::Hachure => "hachure",
            FillStyle::CrossHatch => "cross-hatch",
            FillStyle::Solid => "solid",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag {
            "hachure" => FillStyle::Hachure,
            "cross-hatch" => FillStyle::CrossHatch,
            _ => FillStyle::Solid,
        }
    }
}

/// Style shared by every canvas element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementStyle {
    pub stroke: Rgba,
    pub fill: Option<Rgba>,
    pub fill_style: FillStyle,
    pub stroke_width: f32,
    pub stroke_style: StrokeStyle,
    /// Rounded corners on rectangles when true.
    pub roundness: bool,
    /// Opacity percentage (0..=100).
    pub opacity: u8,
}

impl Default for ElementStyle {
    fn default() -> Self {
        Self {
            stroke: STROKE_PALETTE[0],
            fill: None,
            fill_style: FillStyle::Solid,
            stroke_width: WIDTH_PALETTE[1],
            stroke_style: StrokeStyle::Solid,
            roundness: true,
            opacity: 100,
        }
    }
}

impl ElementStyle {
    /// Convert the packed stroke color into an engine color for the active canvas background.
    pub fn stroke_color(self, dark: bool) -> Color {
        let stroke = crate::theme::resolve_stroke(self.stroke, dark);
        self.with_opacity(Color::from_rgba_u32(stroke))
    }

    /// Convert the packed fill color into an engine color, if filled.
    pub fn fill_color(self, dark: bool) -> Option<Color> {
        crate::theme::resolve_fill(self.fill, dark)
            .map(|value| self.with_opacity(Color::from_rgba_u32(value)))
    }

    fn with_opacity(self, color: Color) -> Color {
        if self.opacity >= 100 {
            return color;
        }
        color.with_alpha((color.a as u16 * self.opacity.min(100) as u16 / 100) as u8)
    }
}

/// Geometry variant of a canvas element.
#[derive(Debug, Clone, PartialEq)]
pub enum ElementKind {
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    Ellipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    Diamond {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    Line {
        start: Point,
        end: Point,
    },
    Arrow {
        start: Point,
        end: Point,
    },
    Freedraw {
        points: Vec<Point>,
    },
    Text {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        font_size: f32,
        text: String,
    },
}

/// One drawable element on the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasElement {
    pub id: u64,
    pub style: ElementStyle,
    pub kind: ElementKind,
    /// Optional hyperlink URL attached to the element.
    pub link: Option<String>,
}

impl CanvasElement {
    pub fn new(id: u64, kind: ElementKind, style: ElementStyle) -> Self {
        Self {
            id,
            kind,
            style,
            link: None,
        }
    }

    /// The kind tag, used by serialization and tool handling.
    pub fn kind_tag(&self) -> &'static str {
        match self.kind {
            ElementKind::Rect { .. } => "rect",
            ElementKind::Ellipse { .. } => "ellipse",
            ElementKind::Diamond { .. } => "diamond",
            ElementKind::Line { .. } => "line",
            ElementKind::Arrow { .. } => "arrow",
            ElementKind::Freedraw { .. } => "freedraw",
            ElementKind::Text { .. } => "text",
        }
    }
}

/// An ordered collection of canvas elements. `id`s are unique within a scene.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CanvasScene {
    pub version: u32,
    pub elements: Vec<CanvasElement>,
}

impl CanvasScene {
    pub fn new() -> Self {
        Self {
            version: 1,
            elements: Vec::new(),
        }
    }

    /// Generate an id that does not collide with existing elements.
    pub fn next_id(&self) -> u64 {
        let max = self.elements.iter().map(|e| e.id).max().unwrap_or(0);
        max.saturating_add(1)
    }

    pub fn get(&self, id: u64) -> Option<&CanvasElement> {
        self.elements.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut CanvasElement> {
        self.elements.iter_mut().find(|e| e.id == id)
    }

    pub fn push(&mut self, element: CanvasElement) {
        self.elements.push(element);
    }

    /// Remove all elements whose ids are in `ids`, preserving z-order of the rest.
    pub fn remove_ids(&mut self, ids: &[u64]) {
        self.elements.retain(|e| !ids.contains(&e.id));
    }
}

/// Camera mapping world coordinates to logical screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasCamera {
    pub offset_x: f64,
    pub offset_y: f64,
    pub zoom: f64,
}

impl Default for CanvasCamera {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl CanvasCamera {
    pub fn new(offset_x: f64, offset_y: f64, zoom: f64) -> Self {
        Self {
            offset_x,
            offset_y,
            zoom: zoom.clamp(MIN_ZOOM, MAX_ZOOM),
        }
    }

    /// World -> logical screen.
    pub fn world_to_screen(&self, point: Point) -> Point {
        [
            point[0] * self.zoom + self.offset_x,
            point[1] * self.zoom + self.offset_y,
        ]
    }

    /// Logical screen -> world.
    pub fn screen_to_world(&self, point: Point) -> Point {
        [
            (point[0] - self.offset_x) / self.zoom,
            (point[1] - self.offset_y) / self.zoom,
        ]
    }

    /// Zoom by `factor` while keeping the world point under `screen_anchor` fixed.
    pub fn zoom_at(&mut self, screen_anchor: Point, factor: f64) {
        let world = self.screen_to_world(screen_anchor);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.offset_x = screen_anchor[0] - world[0] * self.zoom;
        self.offset_y = screen_anchor[1] - world[1] * self.zoom;
    }

    /// Pan by a screen-space delta.
    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.offset_x += dx;
        self.offset_y += dy;
    }

    /// Fit a world bounding box into `viewport` with padding.
    pub fn fit(&mut self, bounds: (Point, Point), viewport: RectI, padding: f64) {
        let width = (bounds.1[0] - bounds.0[0]).max(1.0);
        let height = (bounds.1[1] - bounds.0[1]).max(1.0);
        let avail_w = (viewport.width as f64 - padding * 2.0).max(32.0);
        let avail_h = (viewport.height as f64 - padding * 2.0).max(32.0);
        let zoom = (avail_w / width).min(avail_h / height).clamp(MIN_ZOOM, 4.0);
        self.zoom = zoom;
        let cx = (bounds.0[0] + bounds.1[0]) * 0.5;
        let cy = (bounds.0[1] + bounds.1[1]) * 0.5;
        self.offset_x = viewport.x as f64 + viewport.width as f64 * 0.5 - cx * zoom;
        self.offset_y = viewport.y as f64 + viewport.height as f64 * 0.5 - cy * zoom;
    }

    /// World-space AABB currently visible in `viewport`.
    pub fn world_viewport(&self, viewport: RectI) -> (Point, Point) {
        let a = self.screen_to_world([viewport.x as f64, viewport.y as f64]);
        let b = self.screen_to_world([
            (viewport.x + viewport.width) as f64,
            (viewport.y + viewport.height) as f64,
        ]);
        (
            [a[0].min(b[0]), a[1].min(b[1])],
            [a[0].max(b[0]), a[1].max(b[1])],
        )
    }

    /// Convert a world AABB to a screen `RectI` (may extend outside any viewport).
    pub fn world_rect_to_screen(&self, bounds: (Point, Point)) -> RectI {
        let a = self.world_to_screen(bounds.0);
        let b = self.world_to_screen(bounds.1);
        let x = a[0].min(b[0]).floor() as i32;
        let y = a[1].min(b[1]).floor() as i32;
        let right = a[0].max(b[0]).ceil() as i32;
        let bottom = a[1].max(b[1]).ceil() as i32;
        RectI::new(x, y, (right - x).max(0), (bottom - y).max(0))
    }
}

/// Active drawing/selection tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Hand,
    Rect,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    Freedraw,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Select,
        Tool::Hand,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Diamond,
        Tool::Line,
        Tool::Arrow,
        Tool::Freedraw,
        Tool::Text,
    ];

    /// Single-key shortcut for the tool.
    pub fn shortcut(self) -> &'static str {
        match self {
            Tool::Select => "V",
            Tool::Hand => "H",
            Tool::Rect => "R",
            Tool::Ellipse => "O",
            Tool::Diamond => "D",
            Tool::Line => "L",
            Tool::Arrow => "A",
            Tool::Freedraw => "P",
            Tool::Text => "T",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Hand => "Hand",
            Tool::Rect => "Rect",
            Tool::Ellipse => "Ellipse",
            Tool::Diamond => "Diamond",
            Tool::Line => "Line",
            Tool::Arrow => "Arrow",
            Tool::Freedraw => "Draw",
            Tool::Text => "Text",
        }
    }
}

/// Eight resize handles around an element's bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeHandle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
    Start,
    End,
}

impl ResizeHandle {
    /// Cursor kind hint for hit-testing feedback.
    pub fn diagonal(self) -> bool {
        matches!(
            self,
            ResizeHandle::Nw | ResizeHandle::Ne | ResizeHandle::Se | ResizeHandle::Sw
        )
    }

    pub fn horizontal(self) -> bool {
        matches!(self, ResizeHandle::E | ResizeHandle::W)
    }

    pub fn vertical(self) -> bool {
        matches!(self, ResizeHandle::N | ResizeHandle::S)
    }
}

/// Orientation of an alignment guide shown while snapping to other elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapAxis {
    /// Vertical line at a world x coordinate, indicating horizontal alignment.
    Vertical,
    /// Horizontal line at a world y coordinate, indicating vertical alignment.
    Horizontal,
}

/// Active snap alignment between the moving selection and a stationary reference element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapGuide {
    pub axis: SnapAxis,
    /// World coordinate of the guide line (x for vertical, y for horizontal).
    pub position: f64,
    /// World-space bounding box of the stationary reference element.
    pub reference: (Point, Point),
}

/// Current in-progress interaction.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasDrag {
    None,
    Pan {
        last_screen: Point,
    },
    Draw {
        tool: Tool,
        start: Point,
        current: Point,
        points: Vec<Point>,
    },
    Move {
        start: Point,
        originals: Vec<(u64, ElementKind)>,
    },
    Resize {
        handle: ResizeHandle,
        element_id: u64,
        original: ElementKind,
        start: Point,
    },
    Marquee {
        start: Point,
        current: Point,
        additive: bool,
        base_selection: Vec<u64>,
    },
}

impl CanvasDrag {
    pub fn is_active(&self) -> bool {
        !matches!(self, CanvasDrag::None)
    }
}

/// Style settings used when creating a new element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasStyle {
    pub stroke: Rgba,
    pub fill: Option<Rgba>,
    pub fill_style: FillStyle,
    pub stroke_width: f32,
    pub stroke_style: StrokeStyle,
    pub roundness: bool,
    pub opacity: u8,
    pub font_size: f32,
}

impl Default for CanvasStyle {
    fn default() -> Self {
        let base = ElementStyle::default();
        Self {
            stroke: base.stroke,
            fill: base.fill,
            fill_style: base.fill_style,
            stroke_width: base.stroke_width,
            stroke_style: base.stroke_style,
            roundness: base.roundness,
            opacity: base.opacity,
            font_size: 20.0,
        }
    }
}

impl CanvasStyle {
    pub fn element_style(self) -> ElementStyle {
        ElementStyle {
            stroke: self.stroke,
            fill: self.fill,
            fill_style: self.fill_style,
            stroke_width: self.stroke_width,
            stroke_style: self.stroke_style,
            roundness: self.roundness,
            opacity: self.opacity,
        }
    }
}

/// Preview of a canvas scene embedded in a Markdown code block.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasPreview {
    pub scene: CanvasScene,
    pub camera: CanvasCamera,
    pub width: f32,
    pub height: f32,
}

impl CanvasPreview {
    /// Fit `scene` into `max_width` with a sensible minimum height.
    pub fn from_scene(scene: &CanvasScene, max_width: f32) -> Self {
        let bounds = super::geometry::scene_bounds(scene)
            .unwrap_or(([0.0, 0.0], [max_width as f64 * 0.8, 180.0]));
        let width = (max_width as f64).clamp(240.0, 2400.0) as f32;
        let ratio = (bounds.1[1] - bounds.0[1]) / (bounds.1[0] - bounds.0[0]).max(1.0);
        let height = ((width as f64 * ratio).clamp(120.0, 720.0)) as f32;
        let viewport = RectI::new(0, 0, width as i32, height as i32);
        let mut camera = CanvasCamera::default();
        camera.fit(bounds, viewport, 20.0);
        Self {
            scene: scene.clone(),
            camera,
            width,
            height,
        }
    }
}

/// Convert an `rr_core::Rect` into a world-space AABB pair.
pub fn rect_to_bounds(rect: Rect) -> (Point, Point) {
    (
        [rect.x as f64, rect.y as f64],
        [(rect.x + rect.width) as f64, (rect.y + rect.height) as f64],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_stroke_is_light_on_dark_canvas_and_dark_on_light_canvas() {
        let style = ElementStyle::default();
        let dark = style.stroke_color(true);
        let light = style.stroke_color(false);
        assert_eq!(
            dark,
            Color::from_rgba_u32(crate::theme::STROKE_PALETTE_DARK[0])
        );
        assert_eq!(light, Color::from_rgba_u32(STROKE_PALETTE[0]));
        assert!(dark.r > 200 && dark.g > 200 && dark.b > 200);
        assert!(light.r < 60 && light.g < 60 && light.b < 60);
    }

    #[test]
    fn opacity_is_applied_after_theme_color_resolution() {
        let mut style = ElementStyle::default();
        style.opacity = 50;
        let dark = style.stroke_color(true);
        assert_eq!((dark.r, dark.g, dark.b), (0xe3, 0xe3, 0xe3));
        assert_eq!(dark.a, 127);
    }
}
