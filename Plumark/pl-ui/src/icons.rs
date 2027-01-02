//! Embed SVG icons from assets/icons and rasterize them into RgbaImage.
//!
//! The SVGs use `currentColor`; at render time the color is replaced with the target color
//! by injecting CSS. Results are cached by (icon, color, size) to avoid re-parsing during
//! immediate-mode drawing. Embedding at compile time keeps the standalone exe self-contained.

use resvg::{tiny_skia, usvg};
use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_image::RgbaImage;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
const SVG_VIEWBOX: f32 = 24.0;
/// Rasterize at 4x resolution and let the renderer resample to the target size, so small icons stay sharp.
const ICON_SUPERSAMPLE: u32 = 4;
/// Icon bitmap cache limit; clear the cache once exceeded to avoid unbounded growth across color/size combinations.
const ICON_CACHE_LIMIT: usize = 128;
/// Maximum side length for remote SVGs, preventing malicious documents from requesting huge bitmaps.
const MAX_SVG_SIZE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Search,
    File,
    Folder,
    Agent,
    Calendar,
    Journals,
    Plus,
    More,
    /// Six-dot drag handle to the left of a paragraph.
    GripVertical,
    TabClose,
    ChatBubble,
    Related,
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    WindowClose,
    Send,
    CaretDown,
    ChevronDown,
    ChevronRight,
    Spark,
    Source,
    Blocks,
    Split,
    Model,
    NewChat,
    Edit,
    Link,
    Settings,
    /// Conversation history button in the top-right of the Chat page.
    History,
    Copy,
    SidebarCollapse,
    SidebarExpand,
    RightSidebarCollapse,
    RightSidebarExpand,
    TaskChecked,
    TaskUnchecked,
    /// Vault row actions: New File, New Folder, Refresh, Collapse All, Close Folder.
    VaultNewFile,
    VaultNewFolder,
    VaultRefresh,
    VaultCollapse,
    VaultCloseFolder,
    /// Infinite canvas tool bar icons (Excalidraw-style).
    CanvasSelect,
    CanvasHand,
    CanvasRect,
    CanvasDiamond,
    CanvasEllipse,
    CanvasArrow,
    CanvasLine,
    CanvasDraw,
    CanvasText,
    /// Canvas properties card controls (inline SVGs).
    CanvasFillHachure,
    CanvasFillCross,
    CanvasFillSolid,
    CanvasWidthSmall,
    CanvasWidthMedium,
    CanvasWidthLarge,
    CanvasDashSolid,
    CanvasDashDashed,
    CanvasDashDotted,
    CanvasCornerSharp,
    CanvasCornerRound,
    CanvasLayerBack,
    CanvasLayerBackward,
    CanvasLayerForward,
    CanvasLayerFront,
    CanvasDelete,
    /// Canvas right-click context menu icons (inline SVGs).
    CanvasMenuPaste,
    CanvasMenuPng,
    CanvasMenuSvg,
    CanvasMenuSelectAll,
    CanvasMenuGrid,
    CanvasMenuMagnet,
}

impl Icon {
    fn file_name(self) -> &'static str {
        match self {
            Icon::Search => "search.svg",
            Icon::File => "file.svg",
            Icon::Folder => "folder.svg",
            Icon::Agent => "agent.svg",
            Icon::Calendar => "calendar.svg",
            Icon::Journals => "journals.svg",
            Icon::Plus => "plus.svg",
            Icon::More => "more-vertical.svg",
            Icon::GripVertical => "grip-vertical.svg",
            Icon::TabClose => "tab_close.svg",
            Icon::ChatBubble => "chat_bubble.svg",
            Icon::Related => "chat_related.svg",
            Icon::WindowMinimize => "window_minimize.svg",
            Icon::WindowMaximize => "window_maximize.svg",
            Icon::WindowRestore => "window_restore.svg",
            Icon::WindowClose => "window_close.svg",
            Icon::Send => "chat_send.svg",
            Icon::CaretDown => "caret_down.svg",
            Icon::ChevronDown => "chevron_down.svg",
            Icon::ChevronRight => "chevron_right.svg",
            Icon::Spark => "chat_mode.svg",
            Icon::Source => "source.svg",
            Icon::Blocks => "blocks.svg",
            Icon::Split => "split.svg",
            Icon::Model => "chat_model.svg",
            Icon::NewChat => "chat_new.svg",
            Icon::Edit => "edit.svg",
            Icon::Link => "link-square.svg",
            Icon::Settings => "settings.svg",
            Icon::History => "history.svg",
            Icon::Copy => "copy.svg",
            Icon::SidebarCollapse => "sidebar_collapse.svg",
            Icon::SidebarExpand => "sidebar_expand.svg",
            Icon::RightSidebarCollapse => "right_sidebar_collapse.svg",
            Icon::RightSidebarExpand => "right_sidebar_expand.svg",
            Icon::TaskChecked => "task_checked.svg",
            Icon::TaskUnchecked => "task_unchecked.svg",
            Icon::VaultNewFile => "vault_new_file.svg",
            Icon::VaultNewFolder => "vault_new_folder.svg",
            Icon::VaultRefresh => "vault_refresh.svg",
            Icon::VaultCollapse => "vault_collapse.svg",
            Icon::VaultCloseFolder => "vault_close_folder.svg",
            Icon::CanvasSelect => "canvas_select.svg",
            Icon::CanvasHand => "canvas_hand.svg",
            Icon::CanvasRect => "canvas_rect.svg",
            Icon::CanvasDiamond => "canvas_diamond.svg",
            Icon::CanvasEllipse => "canvas_ellipse.svg",
            Icon::CanvasArrow => "canvas_arrow.svg",
            Icon::CanvasLine => "canvas_line.svg",
            Icon::CanvasDraw => "canvas_draw.svg",
            Icon::CanvasText => "canvas_text.svg",
            Icon::CanvasFillHachure => "canvas_fill_hachure.svg",
            Icon::CanvasFillCross => "canvas_fill_cross.svg",
            Icon::CanvasFillSolid => "canvas_fill_solid.svg",
            Icon::CanvasWidthSmall => "canvas_width_small.svg",
            Icon::CanvasWidthMedium => "canvas_width_medium.svg",
            Icon::CanvasWidthLarge => "canvas_width_large.svg",
            Icon::CanvasDashSolid => "canvas_dash_solid.svg",
            Icon::CanvasDashDashed => "canvas_dash_dashed.svg",
            Icon::CanvasDashDotted => "canvas_dash_dotted.svg",
            Icon::CanvasCornerSharp => "canvas_corner_sharp.svg",
            Icon::CanvasCornerRound => "canvas_corner_round.svg",
            Icon::CanvasLayerBack => "canvas_layer_back.svg",
            Icon::CanvasLayerBackward => "canvas_layer_backward.svg",
            Icon::CanvasLayerForward => "canvas_layer_forward.svg",
            Icon::CanvasLayerFront => "canvas_layer_front.svg",
            Icon::CanvasDelete => "canvas_delete.svg",
            Icon::CanvasMenuPaste => "canvas_menu_paste.svg",
            Icon::CanvasMenuPng => "canvas_menu_png.svg",
            Icon::CanvasMenuSvg => "canvas_menu_svg.svg",
            Icon::CanvasMenuSelectAll => "canvas_menu_select_all.svg",
            Icon::CanvasMenuGrid => "canvas_menu_grid.svg",
            Icon::CanvasMenuMagnet => "canvas_menu_magnet.svg",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    icon: Icon,
    color: u32,
    size: u32,
}

static CACHE: OnceLock<Mutex<HashMap<CacheKey, Arc<RgbaImage>>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<CacheKey, Arc<RgbaImage>>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Draw an SVG icon at the specified position.
pub fn draw(frame: &mut Frame, icon: Icon, x: i32, y: i32, size: i32, color: Color) {
    // The icon color is baked into the bitmap during rasterization, so resolve it against the theme before generating or looking up the cache.
    let color = pl_theme::resolve_color(color);
    let size = size.max(1) as u32;
    let key = CacheKey {
        icon,
        color: color.to_rgba_u32(),
        size,
    };
    if let Some(image) = cache().lock().ok().and_then(|map| map.get(&key).cloned()) {
        frame.image_scaled(x, y, size as i32, size as i32, image);
        return;
    }
    match render(icon, size, color) {
        Ok(image) => {
            if let Ok(mut map) = cache().lock() {
                if map.len() >= ICON_CACHE_LIMIT {
                    map.clear();
                }
                map.insert(key, image.clone());
            }
            frame.image_scaled(x, y, size as i32, size as i32, image);
        }
        Err(error) => eprintln!("Failed to load icon {}: {error}", icon.file_name()),
    }
}

/// Draw an icon centered inside a rectangle.
pub fn draw_centered(frame: &mut Frame, icon: Icon, rect: RectI, size: i32, color: Color) {
    let size = size.max(1);
    draw(
        frame,
        icon,
        rect.x + (rect.width - size) / 2,
        rect.y + (rect.height - size) / 2,
        size,
        color,
    );
}

/// Task checkboxes use inline SVGs, avoiding extra asset files for the two states.
fn task_svg(icon: Icon, color: Color) -> Vec<u8> {
    let check = pl_theme::resolve_color(pl_theme::TASK_CHECK);
    let svg = match icon {
        Icon::TaskChecked => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="1" y="1" width="22" height="22" rx="5" fill="#{:02x}{:02x}{:02x}"/><path d="M6.5 12.5 L10 16 L17.5 8" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"##,
            color.r, color.g, color.b, check.r, check.g, check.b
        ),
        _ => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2.5" y="2.5" width="19" height="19" rx="5" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-width="2.4"/></svg>"##,
            color.r, color.g, color.b
        ),
    };
    svg.into_bytes()
}

/// Vertical offset of each Vault icon's ink within the 24×24 viewBox; after correction the ink centers all land at y=12,
/// keeping the five button icons in the same row visually aligned on one horizontal line.
fn vault_icon_vertical_offset(icon: Icon) -> f32 {
    match icon {
        Icon::VaultNewFile => 0.0,
        Icon::VaultNewFolder => -0.5,
        Icon::VaultRefresh => 1.0,
        Icon::VaultCollapse => 1.5,
        Icon::VaultCloseFolder => -0.5,
        _ => 0.0,
    }
}

/// Vault row action icons use inline SVGs, avoiding extra asset files for the five buttons.
fn vault_action_svg(icon: Icon, color: Color) -> Vec<u8> {
    let c = format!("{:02x}{:02x}{:02x}", color.r, color.g, color.b);
    let dy = vault_icon_vertical_offset(icon);
    let body = match icon {
        Icon::VaultNewFile => concat!(
            "<path d=\"M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z\"/>",
            "<path d=\"M14 3v5h5\"/>",
            "<path d=\"M12 12v6M9 15h6\"/>"
        ),
        Icon::VaultNewFolder => concat!(
            "<path d=\"M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z\"/>",
            "<path d=\"M12 11v6M9 14h6\"/>"
        ),
        Icon::VaultRefresh => concat!(
            "<path d=\"M20 11a8 8 0 1 0-2.34 5.66\"/>",
            "<path d=\"M20 5v6h-6\"/>"
        ),
        // Collapse: the foreground rounded rectangle contains a minus sign; only the exposed part of the background rectangle is stroked, with covered edges omitted.
        Icon::VaultCollapse => concat!(
            "<path d=\"M16 6h1a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3h-6a3 3 0 0 1-3-3\" opacity=\"0.6\"/>",
            "<rect x=\"4\" y=\"3\" width=\"12\" height=\"12\" rx=\"3\"/>",
            "<path d=\"M7 9h6\"/>"
        ),
        Icon::VaultCloseFolder => concat!(
            "<path d=\"M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z\"/>",
            "<path d=\"M9.5 12l5 5M14.5 12l-5 5\"/>"
        ),
        _ => "",
    };
    let body = format!("<g transform=\"translate(0 {dy})\">{body}</g>");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#{c}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
    )
    .into_bytes()
}

/// The history button uses an inline SVG, avoiding an extra asset file for a single icon.
fn history_svg(_icon: Icon, color: Color) -> Vec<u8> {
    let c = format!("{:02x}{:02x}{:02x}", color.r, color.g, color.b);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#{c}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12a8 8 0 1 1-2.34-5.66"/><path d="M20 4v5h-5"/><path d="M12 8v4l3 2"/></svg>"##
    )
    .into_bytes()
}

/// Canvas properties card controls use inline SVGs, keeping the icon-only property buttons crisp without extra asset files.
fn canvas_property_svg(icon: Icon, color: Color) -> Vec<u8> {
    let c = format!("{:02x}{:02x}{:02x}", color.r, color.g, color.b);
    let body: String = match icon {
        Icon::CanvasFillHachure => r##"<defs><clipPath id="h"><rect x="4" y="4" width="16" height="16" rx="2"/></clipPath></defs><rect x="4" y="4" width="16" height="16" rx="2"/><g clip-path="url(#h)"><path d="M2 10 L10 2 M2 16 L16 2 M4 21 L21 4 M10 22 L22 10 M16 22 L22 16"/></g>"##.to_owned(),
        Icon::CanvasFillCross => r##"<defs><clipPath id="h"><rect x="4" y="4" width="16" height="16" rx="2"/></clipPath></defs><rect x="4" y="4" width="16" height="16" rx="2"/><g clip-path="url(#h)"><path d="M2 10 L10 2 M2 16 L16 2 M4 21 L21 4 M10 22 L22 10 M16 22 L22 16 M14 2 L2 14 M20 4 L4 20 M22 12 L12 22 M22 18 L18 22"/></g>"##.to_owned(),
        Icon::CanvasFillSolid => format!(
            r##"<rect x="4" y="4" width="16" height="16" rx="2" fill="#{c}" stroke="none"/>"##
        ),
        Icon::CanvasWidthSmall => r##"<path d="M4 12 H20" stroke-width="1.2"/>"##.to_owned(),
        Icon::CanvasWidthMedium => r##"<path d="M4 12 H20" stroke-width="2"/>"##.to_owned(),
        Icon::CanvasWidthLarge => r##"<path d="M4 12 H20" stroke-width="3.4"/>"##.to_owned(),
        Icon::CanvasDashSolid => r##"<path d="M4 12 H20"/>"##.to_owned(),
        Icon::CanvasDashDashed => r##"<path d="M4 12 H8 M11 12 H15 M18 12 H20"/>"##.to_owned(),
        Icon::CanvasDashDotted => format!(
            r##"<circle cx="6" cy="12" r="1.2" fill="#{c}" stroke="none"/><circle cx="12" cy="12" r="1.2" fill="#{c}" stroke="none"/><circle cx="18" cy="12" r="1.2" fill="#{c}" stroke="none"/>"##
        ),
        Icon::CanvasCornerSharp => r##"<path d="M5 5 H19 V19 H5 Z" stroke-linejoin="miter"/>"##.to_owned(),
        Icon::CanvasCornerRound => r##"<rect x="5" y="5" width="14" height="14" rx="5"/>"##.to_owned(),
        Icon::CanvasLayerBack => r##"<path d="M12 4 V15"/><path d="M6 9 L12 15 L18 9"/><path d="M5 20 H19"/>"##.to_owned(),
        Icon::CanvasLayerBackward => r##"<path d="M12 4 V19"/><path d="M6 13 L12 19 L18 13"/>"##.to_owned(),
        Icon::CanvasLayerForward => r##"<path d="M12 20 V5"/><path d="M6 11 L12 5 L18 11"/>"##.to_owned(),
        Icon::CanvasLayerFront => r##"<path d="M12 20 V9"/><path d="M6 15 L12 9 L18 15"/><path d="M5 4 H19"/>"##.to_owned(),
        Icon::CanvasDelete => r##"<path d="M4 7 H20"/><path d="M9.5 7 V4.5 H14.5 V7"/><path d="M6.5 7 L7.5 20 H16.5 L17.5 7"/><path d="M10 11 V16.5"/><path d="M14 11 V16.5"/>"##.to_owned(),
        Icon::CanvasMenuPaste => r##"<rect x="5" y="4" width="14" height="17" rx="2"/><rect x="8.5" y="2.5" width="7" height="4" rx="1" fill="#{c}" stroke="none"/><path d="M8 11 H16 M8 15 H13"/>"##.replace("{c}", &c),
        Icon::CanvasMenuPng => r##"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8" cy="9" r="1.4" fill="#{c}" stroke="none"/><path d="M4 17 L9 12 L13 16 L16 13 L20 17"/>"##.replace("{c}", &c),
        Icon::CanvasMenuSvg => r##"<path d="M4 17 C7 6, 11 6, 14 14 S 18 14, 20 7"/><circle cx="4" cy="17" r="1.7" fill="#{c}" stroke="none"/><circle cx="20" cy="7" r="1.7" fill="#{c}" stroke="none"/>"##.replace("{c}", &c),
        Icon::CanvasMenuSelectAll => r##"<rect x="3.5" y="3.5" width="17" height="17" rx="1" stroke-dasharray="2.5 2.5"/><rect x="8" y="8" width="8" height="8" rx="1" fill="#{c}" stroke="none"/>"##.replace("{c}", &c),
        Icon::CanvasMenuGrid => r##"<path d="M9 4 V20 M15 4 V20 M4 9 H20 M4 15 H20"/>"##.to_owned(),
        Icon::CanvasMenuMagnet => r##"<path d="M5 4 V12 A7 7 0 0 0 19 12 V4 H15 V12 A3 3 0 0 1 9 12 V4 Z"/><path d="M5 8 H9 M15 8 H19"/>"##.to_owned(),
        _ => String::new(),
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#{c}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
    )
    .into_bytes()
}

/// Rasterize external SVG bytes into an RGBA bitmap, shared by remote images and local SVGs.
pub fn decode_svg(bytes: &[u8]) -> Result<Arc<RgbaImage>, String> {
    decode_svg_with_options(bytes, usvg::Options::default())
}

/// Rasterize a standalone SVG document with system fonts loaded, used for canvas PNG clipboard exports.
pub fn decode_svg_with_fonts(bytes: &[u8]) -> Result<Arc<RgbaImage>, String> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut database = usvg::fontdb::Database::new();
        database.load_system_fonts();
        Arc::new(database)
    });
    let mut options = usvg::Options::default();
    options.fontdb = fonts.clone();
    decode_svg_with_options(bytes, options)
}

fn decode_svg_with_options(bytes: &[u8], options: usvg::Options) -> Result<Arc<RgbaImage>, String> {
    let tree = usvg::Tree::from_data(bytes, &options).map_err(|error| error.to_string())?;
    let size = tree.size();
    let width = size.width().round().max(1.0) as u32;
    let height = size.height().round().max(1.0) as u32;
    if width > MAX_SVG_SIZE || height > MAX_SVG_SIZE {
        return Err(format!("SVG size exceeds limit: {width}x{height}"));
    }
    let scale_x = width as f32 / size.width().max(f32::EPSILON);
    let scale_y = height as f32 / size.height().max(f32::EPSILON);
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "Failed to create SVG bitmap".to_owned())?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );
    let rgba = unpremultiply(pixmap.data());
    let image = RgbaImage::from_rgba(width, height, &rgba).map_err(|error| error.to_string())?;
    Ok(Arc::new(image))
}

/// Return the SVG bytes embedded at compile time for file-backed icons.
fn embedded_svg(icon: Icon) -> Option<&'static [u8]> {
    let bytes: &'static [u8] = match icon {
        Icon::Search => include_bytes!("../../assets/icons/search.svg"),
        Icon::File => include_bytes!("../../assets/icons/file.svg"),
        Icon::Folder => include_bytes!("../../assets/icons/folder.svg"),
        Icon::Agent => include_bytes!("../../assets/icons/agent.svg"),
        Icon::Calendar => include_bytes!("../../assets/icons/calendar.svg"),
        Icon::Journals => include_bytes!("../../assets/icons/journals.svg"),
        Icon::Plus => include_bytes!("../../assets/icons/plus.svg"),
        Icon::More => include_bytes!("../../assets/icons/more-vertical.svg"),
        Icon::GripVertical => include_bytes!("../../assets/icons/grip-vertical.svg"),
        Icon::TabClose => include_bytes!("../../assets/icons/tab_close.svg"),
        Icon::ChatBubble => include_bytes!("../../assets/icons/chat_bubble.svg"),
        Icon::Related => include_bytes!("../../assets/icons/chat_related.svg"),
        Icon::WindowMinimize => include_bytes!("../../assets/icons/window_minimize.svg"),
        Icon::WindowMaximize => include_bytes!("../../assets/icons/window_maximize.svg"),
        Icon::WindowRestore => include_bytes!("../../assets/icons/window_restore.svg"),
        Icon::WindowClose => include_bytes!("../../assets/icons/window_close.svg"),
        Icon::Send => include_bytes!("../../assets/icons/chat_send.svg"),
        Icon::CaretDown => include_bytes!("../../assets/icons/caret_down.svg"),
        Icon::ChevronDown => include_bytes!("../../assets/icons/chevron_down.svg"),
        Icon::ChevronRight => include_bytes!("../../assets/icons/chevron_right.svg"),
        Icon::Spark => include_bytes!("../../assets/icons/chat_mode.svg"),
        Icon::Source => include_bytes!("../../assets/icons/source.svg"),
        Icon::Blocks => include_bytes!("../../assets/icons/blocks.svg"),
        Icon::Split => include_bytes!("../../assets/icons/split.svg"),
        Icon::Model => include_bytes!("../../assets/icons/chat_model.svg"),
        Icon::NewChat => include_bytes!("../../assets/icons/chat_new.svg"),
        Icon::Edit => include_bytes!("../../assets/icons/edit.svg"),
        Icon::Link => include_bytes!("../../assets/icons/link-square.svg"),
        Icon::Settings => include_bytes!("../../assets/icons/settings.svg"),
        Icon::Copy => include_bytes!("../../assets/icons/copy.svg"),
        Icon::SidebarCollapse => include_bytes!("../../assets/icons/sidebar_collapse.svg"),
        Icon::SidebarExpand => include_bytes!("../../assets/icons/sidebar_expand.svg"),
        Icon::RightSidebarCollapse => {
            include_bytes!("../../assets/icons/right_sidebar_collapse.svg")
        }
        Icon::RightSidebarExpand => include_bytes!("../../assets/icons/right_sidebar_expand.svg"),
        Icon::CanvasSelect => include_bytes!("../../assets/icons/canvas_select.svg"),
        Icon::CanvasHand => include_bytes!("../../assets/icons/canvas_hand.svg"),
        Icon::CanvasRect => include_bytes!("../../assets/icons/canvas_rect.svg"),
        Icon::CanvasDiamond => include_bytes!("../../assets/icons/canvas_diamond.svg"),
        Icon::CanvasEllipse => include_bytes!("../../assets/icons/canvas_ellipse.svg"),
        Icon::CanvasArrow => include_bytes!("../../assets/icons/canvas_arrow.svg"),
        Icon::CanvasLine => include_bytes!("../../assets/icons/canvas_line.svg"),
        Icon::CanvasDraw => include_bytes!("../../assets/icons/canvas_draw.svg"),
        Icon::CanvasText => include_bytes!("../../assets/icons/canvas_text.svg"),
        Icon::TaskChecked
        | Icon::TaskUnchecked
        | Icon::VaultNewFile
        | Icon::VaultNewFolder
        | Icon::VaultRefresh
        | Icon::VaultCollapse
        | Icon::VaultCloseFolder
        | Icon::History
        | Icon::CanvasFillHachure
        | Icon::CanvasFillCross
        | Icon::CanvasFillSolid
        | Icon::CanvasWidthSmall
        | Icon::CanvasWidthMedium
        | Icon::CanvasWidthLarge
        | Icon::CanvasDashSolid
        | Icon::CanvasDashDashed
        | Icon::CanvasDashDotted
        | Icon::CanvasCornerSharp
        | Icon::CanvasCornerRound
        | Icon::CanvasLayerBack
        | Icon::CanvasLayerBackward
        | Icon::CanvasLayerForward
        | Icon::CanvasLayerFront
        | Icon::CanvasDelete
        | Icon::CanvasMenuPaste
        | Icon::CanvasMenuPng
        | Icon::CanvasMenuSvg
        | Icon::CanvasMenuSelectAll
        | Icon::CanvasMenuGrid
        | Icon::CanvasMenuMagnet => return None,
    };
    Some(bytes)
}

fn render(icon: Icon, size: u32, color: Color) -> Result<Arc<RgbaImage>, String> {
    let bytes: Cow<'static, [u8]> = match icon {
        Icon::TaskChecked | Icon::TaskUnchecked => Cow::Owned(task_svg(icon, color)),
        Icon::VaultNewFile
        | Icon::VaultNewFolder
        | Icon::VaultRefresh
        | Icon::VaultCollapse
        | Icon::VaultCloseFolder => Cow::Owned(vault_action_svg(icon, color)),
        Icon::History => Cow::Owned(history_svg(icon, color)),
        Icon::CanvasFillHachure
        | Icon::CanvasFillCross
        | Icon::CanvasFillSolid
        | Icon::CanvasWidthSmall
        | Icon::CanvasWidthMedium
        | Icon::CanvasWidthLarge
        | Icon::CanvasDashSolid
        | Icon::CanvasDashDashed
        | Icon::CanvasDashDotted
        | Icon::CanvasCornerSharp
        | Icon::CanvasCornerRound
        | Icon::CanvasLayerBack
        | Icon::CanvasLayerBackward
        | Icon::CanvasLayerForward
        | Icon::CanvasLayerFront
        | Icon::CanvasDelete
        | Icon::CanvasMenuPaste
        | Icon::CanvasMenuPng
        | Icon::CanvasMenuSvg
        | Icon::CanvasMenuSelectAll
        | Icon::CanvasMenuGrid
        | Icon::CanvasMenuMagnet => Cow::Owned(canvas_property_svg(icon, color)),
        _ => Cow::Borrowed(
            embedded_svg(icon)
                .ok_or_else(|| format!("No embedded SVG for icon {}", icon.file_name()))?,
        ),
    };
    let mut options = usvg::Options::default();
    options.style_sheet = Some(format!(
        "svg {{ color: #{:02x}{:02x}{:02x}; }}",
        color.r, color.g, color.b
    ));
    let tree = usvg::Tree::from_data(&bytes, &options).map_err(|error| error.to_string())?;
    let raster_size = (size * ICON_SUPERSAMPLE).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(raster_size, raster_size)
        .ok_or_else(|| "Failed to create icon bitmap".to_owned())?;
    let scale = raster_size as f32 / SVG_VIEWBOX;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = unpremultiply(pixmap.data());
    let image =
        RgbaImage::from_rgba(raster_size, raster_size, &rgba).map_err(|error| error.to_string())?;
    Ok(Arc::new(image))
}

/// tiny-skia outputs premultiplied alpha, while rr-render expects straight alpha.
fn unpremultiply(data: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(data.len());
    for pixel in data.chunks_exact(4) {
        let alpha = pixel[3] as u32;
        if alpha == 0 {
            output.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let channel =
            |value: u8| -> u8 { (((value as u32 * 255 + alpha / 2) / alpha).min(255)) as u8 };
        output.extend_from_slice(&[
            channel(pixel[0]),
            channel(pixel[1]),
            channel(pixel[2]),
            pixel[3],
        ]);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_search_icon() {
        let image = render(Icon::Search, 24, pl_theme::ICON).expect("search icon should render");
        assert_eq!(image.width, 24 * ICON_SUPERSAMPLE);
        assert_eq!(image.height, 24 * ICON_SUPERSAMPLE);
        assert!(image.pixels.iter().any(|pixel| *pixel != 0));
    }

    #[test]
    fn renders_more_vertical_icon() {
        let image = render(Icon::More, 24, pl_theme::ICON).expect("more icon should render");
        assert_eq!(image.width, 24 * ICON_SUPERSAMPLE);
        assert_eq!(image.height, 24 * ICON_SUPERSAMPLE);
        assert!(image.pixels.iter().any(|pixel| *pixel != 0));
    }

    #[test]
    fn renders_grip_vertical_icon() {
        let image =
            render(Icon::GripVertical, 16, pl_theme::ICON).expect("grip icon should render");
        assert_eq!(image.width, 16 * ICON_SUPERSAMPLE);
        assert_eq!(image.height, 16 * ICON_SUPERSAMPLE);
        assert!(image.pixels.iter().any(|pixel| *pixel != 0));
    }

    #[test]
    fn decodes_external_svg() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4"><rect width="8" height="4" fill="red"/></svg>"##;
        let image = decode_svg(svg).expect("external svg should decode");
        assert_eq!((image.width, image.height), (8, 4));
        assert!(image.to_rgba().chunks_exact(4).any(|pixel| pixel[3] > 0));
    }

    #[test]
    fn window_control_glyphs_fill_viewbox_like_toolbar_icons() {
        fn visible_extent(icon: Icon) -> i32 {
            let image = render(icon, 24, pl_theme::ICON).expect("icon should render");
            let mut min_x = image.width as i32;
            let mut max_x = -1;
            for y in 0..image.height {
                for x in 0..image.width {
                    let pixel = image.pixels[y as usize * image.width as usize + x as usize];
                    if (pixel >> 24) as u8 > 40 {
                        min_x = min_x.min(x as i32);
                        max_x = max_x.max(x as i32);
                    }
                }
            }
            max_x - min_x + 1
        }

        let toolbar = visible_extent(Icon::ChatBubble);
        for icon in [
            Icon::WindowMinimize,
            Icon::WindowMaximize,
            Icon::WindowRestore,
            Icon::WindowClose,
        ] {
            let extent = visible_extent(icon);
            assert!(
                extent * 100 >= toolbar * 85,
                "{icon:?} graphic width {extent} is much smaller than toolbar icon {toolbar}"
            );
        }
    }

    #[test]
    fn renders_task_checkbox_icons() {
        for icon in [Icon::TaskChecked, Icon::TaskUnchecked] {
            let image = render(icon, 16, pl_theme::TASK_CHECKED).expect("task icon should render");
            assert_eq!(image.width, 16 * ICON_SUPERSAMPLE);
            assert_eq!(image.height, 16 * ICON_SUPERSAMPLE);
            assert!(image.pixels.iter().any(|pixel| *pixel != 0));
        }
    }

    #[test]
    fn renders_history_icon() {
        let image = render(Icon::History, 14, pl_theme::ICON).expect("history icon should render");
        assert_eq!(image.width, 14 * ICON_SUPERSAMPLE);
        assert!(image.pixels.iter().any(|pixel| *pixel != 0));
    }

    #[test]
    fn renders_vault_action_icons() {
        for icon in [
            Icon::VaultNewFile,
            Icon::VaultNewFolder,
            Icon::VaultRefresh,
            Icon::VaultCollapse,
            Icon::VaultCloseFolder,
        ] {
            let image = render(icon, 14, pl_theme::TEXT_FAINT).expect("vault icon should render");
            assert_eq!(image.width, 14 * ICON_SUPERSAMPLE);
            assert!(image.pixels.iter().any(|pixel| *pixel != 0));
        }
    }

    #[test]
    fn vault_action_icons_share_horizontal_center() {
        fn vertical_center(icon: Icon) -> f32 {
            let image = render(icon, 24, pl_theme::TEXT_FAINT).expect("vault icon should render");
            let mut top = image.height as i32;
            let mut bottom = -1;
            for y in 0..image.height {
                for x in 0..image.width {
                    let pixel = image.pixels[y as usize * image.width as usize + x as usize];
                    if (pixel >> 24) as u8 > 40 {
                        top = top.min(y as i32);
                        bottom = bottom.max(y as i32);
                    }
                }
            }
            (top + bottom) as f32 / (2 * ICON_SUPERSAMPLE) as f32
        }

        let centers: Vec<(Icon, f32)> = [
            Icon::VaultNewFile,
            Icon::VaultNewFolder,
            Icon::VaultRefresh,
            Icon::VaultCollapse,
            Icon::VaultCloseFolder,
        ]
        .into_iter()
        .map(|icon| (icon, vertical_center(icon)))
        .collect();
        let min = centers
            .iter()
            .map(|(_, c)| *c)
            .fold(f32::INFINITY, f32::min);
        let max = centers
            .iter()
            .map(|(_, c)| *c)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max - min <= 0.25,
            "Vault icon ink centers are not on the same horizontal line: {centers:?}"
        );
    }

    #[test]
    fn renders_all_embedded_icons() {
        let icons = [
            Icon::Search,
            Icon::File,
            Icon::Folder,
            Icon::Agent,
            Icon::Calendar,
            Icon::Journals,
            Icon::Plus,
            Icon::More,
            Icon::GripVertical,
            Icon::TabClose,
            Icon::ChatBubble,
            Icon::Related,
            Icon::WindowMinimize,
            Icon::WindowMaximize,
            Icon::WindowRestore,
            Icon::WindowClose,
            Icon::Send,
            Icon::CaretDown,
            Icon::ChevronDown,
            Icon::ChevronRight,
            Icon::Spark,
            Icon::Source,
            Icon::Blocks,
            Icon::Split,
            Icon::Model,
            Icon::NewChat,
            Icon::Edit,
            Icon::Link,
            Icon::Settings,
            Icon::Copy,
            Icon::SidebarCollapse,
            Icon::SidebarExpand,
            Icon::RightSidebarCollapse,
            Icon::RightSidebarExpand,
            Icon::CanvasSelect,
            Icon::CanvasHand,
            Icon::CanvasRect,
            Icon::CanvasDiamond,
            Icon::CanvasEllipse,
            Icon::CanvasArrow,
            Icon::CanvasLine,
            Icon::CanvasDraw,
            Icon::CanvasText,
            Icon::CanvasFillHachure,
            Icon::CanvasFillCross,
            Icon::CanvasFillSolid,
            Icon::CanvasWidthSmall,
            Icon::CanvasWidthMedium,
            Icon::CanvasWidthLarge,
            Icon::CanvasDashSolid,
            Icon::CanvasDashDashed,
            Icon::CanvasDashDotted,
            Icon::CanvasCornerSharp,
            Icon::CanvasCornerRound,
            Icon::CanvasLayerBack,
            Icon::CanvasLayerBackward,
            Icon::CanvasLayerForward,
            Icon::CanvasLayerFront,
            Icon::CanvasDelete,
            Icon::CanvasMenuPaste,
            Icon::CanvasMenuPng,
            Icon::CanvasMenuSvg,
            Icon::CanvasMenuSelectAll,
            Icon::CanvasMenuGrid,
            Icon::CanvasMenuMagnet,
        ];
        for icon in icons {
            let image = render(icon, 24, pl_theme::ICON)
                .unwrap_or_else(|error| panic!("{} should render: {error}", icon.file_name()));
            assert!(
                image.pixels.iter().any(|pixel| *pixel != 0),
                "{} rendered an empty bitmap",
                icon.file_name()
            );
        }
    }
}
