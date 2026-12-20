//! Windows system font path discovery.

use std::path::{Path, PathBuf};

/// Common Windows font directory.
pub fn fonts_directory() -> PathBuf {
    PathBuf::from(r"C:\Windows\Fonts")
}

/// Whitelist of fonts actually needed: avoid reading the entire Windows font directory into the process.
/// Emoji fonts are placed last and are only matched as a fallback when regular fonts lack a glyph.
const PREFERRED_FONTS: [&str; 15] = [
    "segoeui.ttf",
    "msyh.ttc",
    "consola.ttf",
    "arial.ttf",
    "simsun.ttc",
    "seguiemj.ttf",
    // Math symbol fallback: only matched when the fonts above lack glyphs such as ∑ ∫ √ ∞.
    "seguisym.ttf",
    "cambria.ttc",
    // True italic faces: used for body text emphasis to avoid jagged edges from synthetic shear.
    "segoeuii.ttf",
    "ariali.ttf",
    // Serif faces dedicated to math formulas: upright for digits/operators, italic for variables.
    "cambriai.ttf",
    "georgia.ttf",
    "times.ttf",
    "timesi.ttf",
    "georgiai.ttf",
];

/// Body italic font family names, in priority order; falls back to synthetic italics if none are found.
pub const ITALIC_FAMILIES: [&str; 2] = ["segoeuii", "ariali"];

/// Upright (serif) font family names for math formulas, in priority order.
pub const MATH_FAMILIES: [&str; 3] = ["cambria", "times", "georgia"];

/// Italic (serif) font family names for math formulas, in priority order.
pub const MATH_ITALIC_FAMILIES: [&str; 3] = ["cambriai", "timesi", "georgiai"];

/// Candidate font files: returns only common UI fonts, Chinese fonts, and emoji fonts; missing files are skipped during loading.
pub fn candidate_paths() -> Vec<PathBuf> {
    let directory = fonts_directory();
    PREFERRED_FONTS
        .iter()
        .map(|name| directory.join(name))
        .collect()
}

/// Infer the font family name from a file name.
pub fn family_from_path(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("unknown")
        .to_owned()
}
