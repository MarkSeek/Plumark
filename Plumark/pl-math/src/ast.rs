//! Syntax tree nodes for a commonly used subset of LaTeX.

/// A formula syntax tree node. Only covers the common structures needed for preview;
/// unknown commands degrade to ordinary glyphs.
#[derive(Debug, Clone)]
pub enum Node {
    /// A single glyph. `big` marks large operators such as sum/integral that can carry
    /// upper and lower limits.
    Atom {
        text: String,
        italic: bool,
        big: bool,
    },
    /// A brace group, concatenated in horizontal order.
    Group(Vec<Node>),
    /// A fraction: numerator above, denominator below, with a rule drawn between them.
    Frac { num: Box<Node>, den: Box<Node> },
    /// A square root: the radical glyph plus a rule over the radicand.
    Sqrt(Box<Node>),
    /// Subscripts and superscripts. For a `big` base in display math, the limits are
    /// placed above/below the symbol.
    Script {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
    },
    /// A bmatrix, with `\\` separating rows and `&` separating columns.
    Matrix { rows: Vec<Vec<Node>> },
}
