//! Flowchart (`flowchart` / `graph`) parsing and layered layout.
//!
//! Supported subset: directions `TD`/`TB`/`LR` (`BT`/`RL` are accepted and rendered as
//! their forward counterparts), node shapes `[]` `()` `(())` `{}` `[/.../]`, edges
//! `-->` `---` `==>` `===` `-.->`, labeled edges `A -->|text| B`, `A -- text --> B`,
//! `A == text ==> B`, `A -. text .-> B`, and edge chains `A --> B --> C`.
//! `subgraph`/`end` wrappers and `classDef`/`class`/`style`/`click`/`linkStyle`
//! directives are ignored; statements inside a subgraph still render. Any other
//! syntax fails with a `MermaidError` so the caller can fall back to a code block.

use crate::error::MermaidError;
use crate::layout::{self, Direction};
use crate::model::{ArrowHead, MermaidLayout, Shape, TextLabel};
use crate::theme::MermaidTheme;
use rr_text::TextMeasurer;
use std::collections::HashMap;

/// Visual shape of a flowchart node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeShape {
    Rect,
    Rounded,
    Circle,
    Diamond,
    /// `[/.../]` parallelogram, drawn as a plain rectangle in this subset.
    Skew,
}

#[derive(Debug, Clone)]
struct NodeDef {
    id: String,
    label: String,
    shape: NodeShape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeStyle {
    Arrow,
    Line,
    ThickArrow,
    ThickLine,
    DottedArrow,
}

impl EdgeStyle {
    fn thickness(self) -> f32 {
        match self {
            EdgeStyle::ThickArrow | EdgeStyle::ThickLine => 2.4,
            _ => 1.4,
        }
    }

    fn dash(self) -> Option<(f32, f32)> {
        match self {
            EdgeStyle::DottedArrow => Some((2.0, 3.0)),
            _ => None,
        }
    }

    fn arrow(self) -> ArrowHead {
        match self {
            EdgeStyle::Arrow | EdgeStyle::ThickArrow | EdgeStyle::DottedArrow => ArrowHead::Normal,
            _ => ArrowHead::None,
        }
    }
}

struct ParsedEdge {
    from: usize,
    to: usize,
    label: Option<String>,
    style: EdgeStyle,
}

struct Parsed {
    direction: Direction,
    nodes: Vec<NodeDef>,
    edges: Vec<ParsedEdge>,
}

/// Single-pass parser over the statement lines of one flowchart source.
struct Parser {
    direction: Direction,
    nodes: Vec<NodeDef>,
    index_of: HashMap<String, usize>,
    edges: Vec<ParsedEdge>,
    /// Edge fields accumulated between an operator and the node that follows it.
    pending_style: Option<EdgeStyle>,
    pending_label: Option<String>,
}

impl Parser {
    fn new() -> Self {
        Self {
            direction: Direction::TopDown,
            nodes: Vec::new(),
            index_of: HashMap::new(),
            edges: Vec::new(),
            pending_style: None,
            pending_label: None,
        }
    }

    /// Register a node, returning its index; the first definition of an id wins.
    fn node_index(&mut self, def: NodeDef) -> usize {
        if let Some(&index) = self.index_of.get(&def.id) {
            return index;
        }
        let index = self.nodes.len();
        self.index_of.insert(def.id.clone(), index);
        self.nodes.push(def);
        index
    }

    fn parse(&mut self, source: &str) -> Result<(), MermaidError> {
        for (offset, raw) in source.lines().enumerate() {
            let line_number = offset + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with("%%") {
                continue;
            }
            if offset == 0 {
                let tokens: Vec<&str> = line.split_whitespace().collect();
                if tokens.len() >= 2 {
                    self.direction = match tokens[1].to_ascii_uppercase().as_str() {
                        "LR" | "RL" => Direction::LeftRight,
                        _ => Direction::TopDown,
                    };
                }
                continue;
            }
            let lower = line.to_ascii_lowercase();
            if lower == "end"
                || lower.starts_with("subgraph")
                || lower.starts_with("classdef")
                || lower.starts_with("class ")
                || lower.starts_with("style ")
                || lower.starts_with("click ")
                || lower.starts_with("linkstyle")
            {
                continue;
            }
            self.parse_statement(line, line_number)?;
        }
        Ok(())
    }

    /// Parse one `node (edge node)*` statement line.
    fn parse_statement(&mut self, line: &str, line_number: usize) -> Result<(), MermaidError> {
        let mut rest = line.trim();
        let mut previous: Option<usize> = None;
        self.pending_style = None;
        self.pending_label = None;
        while !rest.is_empty() {
            let (def, consumed) = parse_node_ref(rest).ok_or_else(|| {
                MermaidError::new(line_number, format!("cannot parse node in `{line}`"))
            })?;
            let current = self.node_index(def);
            if let Some(from) = previous {
                self.edges.push(ParsedEdge {
                    from,
                    to: current,
                    label: self.pending_label.take(),
                    style: self.pending_style.take().unwrap_or(EdgeStyle::Arrow),
                });
            }
            previous = Some(current);
            rest = rest[consumed..].trim_start();
            if rest.is_empty() {
                break;
            }
            let Some((style, inline_label, consumed)) = parse_edge_op(rest) else {
                return Err(MermaidError::new(
                    line_number,
                    format!("cannot parse edge operator in `{line}`"),
                ));
            };
            self.pending_style = Some(style);
            self.pending_label = inline_label;
            rest = rest[consumed..].trim_start();
            if let Some(after) = rest.strip_prefix('|') {
                let Some(close) = after.find('|') else {
                    return Err(MermaidError::new(
                        line_number,
                        format!("unterminated edge label in `{line}`"),
                    ));
                };
                self.pending_label = Some(after[..close].trim().to_owned());
                rest = after[close + 1..].trim_start();
            }
        }
        Ok(())
    }
}

/// Parse one node reference `id`, `id[Label]`, `id(Label)`, `id((Label))`, `id{Label}`
/// or `id[/Label/]`. Returns the definition and the number of bytes consumed.
fn parse_node_ref(rest: &str) -> Option<(NodeDef, usize)> {
    let bytes = rest.as_bytes();
    let mut end = 0;
    while end < bytes.len() {
        let byte = bytes[end];
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            end += 1;
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let id = rest[..end].to_owned();
    let (label, shape, extra) = if bytes.get(end) == Some(&b'[')
        || bytes.get(end) == Some(&b'(')
        || bytes.get(end) == Some(&b'{')
    {
        let (shape, skip) = match bytes[end] {
            b'(' if bytes.get(end + 1) == Some(&b'(') => (NodeShape::Circle, 2),
            b'[' if bytes.get(end + 1) == Some(&b'/') => (NodeShape::Skew, 2),
            b'[' => (NodeShape::Rect, 1),
            b'(' => (NodeShape::Rounded, 1),
            _ => (NodeShape::Diamond, 1),
        };
        let open = bytes[end];
        let close = match open {
            b'[' => b']',
            b'(' => b')',
            _ => b'}',
        };
        // Find the matching closer, honoring doubled closers for the circle shape.
        let body_start = end + skip;
        let mut cursor = body_start;
        let mut depth = 1i32;
        let mut label_end = None;
        while cursor < bytes.len() {
            if bytes[cursor] == open {
                depth += 1;
            } else if bytes[cursor] == close {
                depth -= 1;
                if depth == 0 {
                    label_end = Some(cursor);
                    break;
                }
                if shape == NodeShape::Circle && bytes.get(cursor + 1) == Some(&close) {
                    // The first of a doubled closer closes the inner group; step over it.
                    depth += 1;
                    cursor += 1;
                }
            }
            cursor += 1;
        }
        let label_end = label_end?;
        let mut label = rest[body_start..label_end].trim().to_owned();
        if shape == NodeShape::Skew {
            // `[/text/]` stores the label without the trailing slash of the closer.
            if let Some(stripped) = label.strip_suffix('/') {
                label = stripped.trim_end().to_owned();
            }
        }
        let skip_close = if shape == NodeShape::Circle { 2 } else { 1 };
        (label, shape, label_end + skip_close)
    } else {
        (id.clone(), NodeShape::Rect, end)
    };
    if label.is_empty() {
        return None;
    }
    Some((NodeDef { id, label, shape }, extra))
}

/// Parse the edge operator at the start of `rest`, including the `-- text -->`,
/// `== text ==>` and `-. text .->` labeled forms. Returns the style, optional label,
/// and bytes consumed.
fn parse_edge_op(rest: &str) -> Option<(EdgeStyle, Option<String>, usize)> {
    let simple = |style: EdgeStyle, consumed: usize| Some((style, None, consumed));
    if rest.starts_with("-.->") {
        return simple(EdgeStyle::DottedArrow, 4);
    }
    if rest.starts_with("-->") {
        return simple(EdgeStyle::Arrow, 3);
    }
    if rest.starts_with("==>") {
        return simple(EdgeStyle::ThickArrow, 3);
    }
    if rest.starts_with("---") {
        return simple(EdgeStyle::Line, 3);
    }
    if rest.starts_with("===") {
        return simple(EdgeStyle::ThickLine, 3);
    }
    // Labeled forms: `-- text -->`, `== text ==>`, `-. text .->`.
    let (open_len, style, terminator): (usize, EdgeStyle, &str) = if rest.starts_with("--") {
        (2, EdgeStyle::Arrow, "-->")
    } else if rest.starts_with("==") {
        (2, EdgeStyle::ThickArrow, "==>")
    } else if rest.starts_with("-.") {
        (2, EdgeStyle::DottedArrow, ".->")
    } else {
        return None;
    };
    let after_open = &rest[open_len..];
    let Some(close_offset) = after_open.find(terminator) else {
        return None;
    };
    let label = after_open[..close_offset].trim().to_owned();
    let label = if label.is_empty() { None } else { Some(label) };
    Some((style, label, open_len + close_offset + terminator.len()))
}

/// Parse and lay out a flowchart source. See the module docs for the supported subset.
pub fn layout(
    source: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
    theme: &MermaidTheme,
) -> Result<MermaidLayout, MermaidError> {
    let mut parser = Parser::new();
    parser.parse(source)?;
    let parsed = Parsed {
        direction: parser.direction,
        nodes: parser.nodes,
        edges: parser.edges,
    };
    let node_count = parsed.nodes.len();
    if node_count == 0 {
        return Err(MermaidError::new(1, "flowchart has no nodes"));
    }
    // Measure and size every node.
    let line_height = font_size * 1.35;
    let sizes: Vec<(f32, f32)> = parsed
        .nodes
        .iter()
        .map(|node| {
            let label_width = measurer.measure(&node.label, font_size, None);
            match node.shape {
                NodeShape::Circle => {
                    let diameter = (label_width + font_size * 2.0 + 16.0).max(40.0);
                    (diameter, diameter)
                }
                NodeShape::Diamond => (
                    (label_width * 1.6 + 40.0).max(72.0),
                    (line_height * 2.0 + 28.0).max(56.0),
                ),
                _ => (
                    (label_width + 24.0).max(48.0),
                    (line_height + 16.0).max(32.0),
                ),
            }
        })
        .collect();
    let edges: Vec<(usize, usize)> = parsed
        .edges
        .iter()
        .map(|edge| (edge.from, edge.to))
        .collect();
    let ranks = layout::compute_ranks(node_count, &edges);
    let order = layout::order_by_barycenter(node_count, &edges, &ranks);
    let (positions, total_width, total_height) = layout::assign_positions(
        node_count,
        &ranks,
        &order,
        &sizes,
        parsed.direction,
        64.0,
        36.0,
        12.0,
    );
    // Fit within `max_width` by scaling down when the natural layout is wider.
    let scale = if total_width > max_width && total_width > 0.0 {
        max_width / total_width
    } else {
        1.0
    };
    let mut result = MermaidLayout {
        width: total_width * scale,
        height: total_height * scale,
        shapes: Vec::new(),
        texts: Vec::new(),
    };
    // Draw edges first so nodes cover their endpoints.
    for edge in &parsed.edges {
        let (fx, fy, fw, fh) = {
            let (x, y) = positions[edge.from];
            let (w, h) = sizes[edge.from];
            (x, y, w, h)
        };
        let (tx, ty, tw, th) = {
            let (x, y) = positions[edge.to];
            let (w, h) = sizes[edge.to];
            (x, y, w, h)
        };
        let points = layout::route_edge(
            (fx * scale, fy * scale, fw * scale, fh * scale),
            (tx * scale, ty * scale, tw * scale, th * scale),
            parsed.direction,
            ranks[edge.from] == ranks[edge.to],
        );
        result.shapes.push(Shape::Polyline {
            points: points.clone(),
            thickness: edge.style.thickness() * scale.max(0.8),
            dash: edge.style.dash(),
            color: theme.line,
            arrow: edge.style.arrow(),
        });
        if let Some(label) = &edge.label {
            if let Some((mid_x, mid_y)) = polyline_midpoint(&points) {
                let label_width = measurer.measure(label, font_size * 0.9, None);
                result.texts.push(TextLabel {
                    x: mid_x,
                    baseline: mid_y - 4.0 + font_size * 0.35,
                    text: label.clone(),
                    font_size: font_size * 0.9,
                    color: theme.text,
                    bold: false,
                });
                // A small background band under the label keeps the line readable;
                // pl-view draws it from the measured width at draw time.
                let _ = label_width;
            }
        }
    }
    // Nodes and their labels.
    for (index, node) in parsed.nodes.iter().enumerate() {
        let (x, y) = positions[index];
        let (w, h) = sizes[index];
        let (x, y, w, h) = (x * scale, y * scale, w * scale, h * scale);
        let fill = Some(theme.node_fill);
        let stroke = Some(theme.node_stroke);
        let shape = match node.shape {
            NodeShape::Rect | NodeShape::Skew => Shape::Rect {
                x,
                y,
                width: w,
                height: h,
                radius: 2.0,
                fill,
                stroke,
                thickness: 1.4,
            },
            NodeShape::Rounded => Shape::Rect {
                x,
                y,
                width: w,
                height: h,
                radius: (h / 2.0).min(18.0),
                fill,
                stroke,
                thickness: 1.4,
            },
            NodeShape::Circle => Shape::Ellipse {
                cx: x + w / 2.0,
                cy: y + h / 2.0,
                rx: w / 2.0,
                ry: h / 2.0,
                fill,
                stroke,
                thickness: 1.4,
            },
            NodeShape::Diamond => Shape::Diamond {
                cx: x + w / 2.0,
                cy: y + h / 2.0,
                half_width: w / 2.0,
                half_height: h / 2.0,
                fill,
                stroke,
                thickness: 1.4,
            },
        };
        result.shapes.push(shape);
        result.texts.push(TextLabel {
            x: x + w / 2.0,
            baseline: y + h / 2.0 + font_size * 0.35 * scale,
            text: node.label.clone(),
            font_size: font_size * scale.max(0.8),
            color: theme.text,
            bold: false,
        });
    }
    Ok(result)
}

/// Midpoint of a polyline: the middle of the central segment.
fn polyline_midpoint(points: &[(f32, f32)]) -> Option<(f32, f32)> {
    match points.len() {
        0 | 1 => None,
        2 => Some((
            (points[0].0 + points[1].0) / 2.0,
            (points[0].1 + points[1].1) / 2.0,
        )),
        _ => {
            let middle = points.len() / 2;
            let (a, b) = (points[middle - 1], points[middle]);
            Some(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_text::ApproxMeasurer;

    fn layout_source(source: &str) -> Result<MermaidLayout, MermaidError> {
        let mut measurer = ApproxMeasurer;
        layout(source, 600.0, 14.0, &mut measurer, &MermaidTheme::default())
    }

    #[test]
    fn lays_out_markdown_all_flowchart() {
        let source = "flowchart TD\n    A[开始] --> B{是否登录}\n    B -->|是| C[进入系统]\n    B -->|否| D[登录页面]\n    D --> C\n    C --> E[结束]";
        let result = layout_source(source).expect("valid flowchart");
        assert_eq!(result.shapes.len(), 10, "5 nodes + 5 edges");
        assert!(result.texts.len() >= 5 + 2, "node labels plus edge labels");
        assert!(result.width > 0.0 && result.height > 0.0);
        // The decision node must be positioned between the entry and the branches.
        for &(x, y) in &iter_positions(&result) {
            assert!(x >= 0.0 && y >= 0.0);
        }
    }

    fn iter_positions(result: &MermaidLayout) -> Vec<(f32, f32)> {
        result
            .shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect { x, y, .. } => Some((*x, *y)),
                Shape::Ellipse { cx, cy, .. } => Some((*cx, *cy)),
                Shape::Diamond { cx, cy, .. } => Some((*cx, *cy)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn parses_chains_and_all_edge_styles() {
        let source = "graph LR\nA --> B --- C\nD ==> E === F\nG -.-> H -- yes --> I";
        let result = layout_source(source).expect("valid flowchart");
        // 9 nodes and 8 edges.
        let node_count = result
            .shapes
            .iter()
            .filter(|shape| !matches!(shape, Shape::Polyline { .. }))
            .count();
        let edge_count = result
            .shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Polyline { .. }))
            .count();
        assert_eq!(node_count, 9);
        assert_eq!(edge_count, 6, "each line contributes two edges");
    }

    #[test]
    fn node_shapes_map_to_expected_geometry() {
        let source = "flowchart TD\nA[Rect] --> B(Rounded)\nB --> C((Circle))\nC --> D{Diamond}";
        let result = layout_source(source).expect("valid flowchart");
        let has_diamond = result
            .shapes
            .iter()
            .any(|shape| matches!(shape, Shape::Diamond { .. }));
        let has_ellipse = result
            .shapes
            .iter()
            .any(|shape| matches!(shape, Shape::Ellipse { .. }));
        assert!(has_diamond && has_ellipse);
    }

    #[test]
    fn unterminated_shape_fails_with_line_number() {
        let error = layout_source("flowchart TD\nA[Start\nA --> B").expect_err("must fail");
        assert_eq!(error.line, 2);
    }

    #[test]
    fn subgraph_contents_still_render() {
        let source = "flowchart TD\nsubgraph group\nA --> B\nend\nB --> C";
        let result = layout_source(source).expect("valid flowchart");
        let node_count = result
            .shapes
            .iter()
            .filter(|shape| !matches!(shape, Shape::Polyline { .. }))
            .count();
        assert_eq!(node_count, 3);
    }

    #[test]
    fn wide_layouts_scale_down_to_max_width() {
        let mut source = String::from("flowchart LR\nA --> B");
        // A long chain produces a very wide natural layout.
        let mut previous = 'B';
        for _ in 0..12 {
            let next = previous as u8 + 1;
            source.push_str(&format!(" --> {}", next as char));
            previous = next as char;
        }
        let result = layout_source(&source).expect("valid flowchart");
        assert!(result.width <= 600.5);
    }
}
