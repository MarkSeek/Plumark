//! Class diagram (`classDiagram`) parsing and a simple grid layout.
//!
//! Supported subset: `class Name`, `class Name { members }` blocks, one-line members
//! via `Name : member`, and relations `A --|> B`, `A ..|> B`, `A --> B`, `A ..> B`,
//! `A -- B`, `A o-- B`, `A *-- B` with optional `: label`, in both directions
//! (`<|--`, `o--`, etc.). Layout is a fixed grid of boxes with straight connectors;
//! this is intentionally simpler than the official renderer. Mermaid's `direction`,
//! `note`, generics `~T~` and custom class labels are not supported.

use crate::error::MermaidError;
use crate::model::{ArrowHead, MermaidLayout, Shape, TextLabel};
use crate::theme::MermaidTheme;
use rr_text::TextMeasurer;

const TITLE_BAND: f32 = 26.0;

struct ClassBox {
    name: String,
    members: Vec<String>,
}

struct Relation {
    from: usize,
    to: usize,
    /// Arrow style drawn at the `to` end.
    arrow: ArrowHead,
    /// True when the connector is dashed.
    dashed: bool,
    /// True when the arrow points at `from` instead of `to` (reversed forms like `<|--`).
    reversed: bool,
    label: Option<String>,
}

struct Parsed {
    classes: Vec<ClassBox>,
    relations: Vec<Relation>,
}

/// Recognize a relation token, returning the arrow head, dash flag, and whether the
/// declared left side receives the arrow head.
fn relation_kind(token: &str) -> Option<(ArrowHead, bool, bool)> {
    match token {
        "--|>" => Some((ArrowHead::Open, false, false)),
        "<|--" => Some((ArrowHead::Open, false, true)),
        "..|>" => Some((ArrowHead::Open, true, false)),
        "<|.." => Some((ArrowHead::Open, true, true)),
        "-->" => Some((ArrowHead::Normal, false, false)),
        "..>" => Some((ArrowHead::Open, true, false)),
        "<--" => Some((ArrowHead::Normal, false, true)),
        "<.." => Some((ArrowHead::Open, true, true)),
        "--" | "o--" | "*--" => Some((ArrowHead::None, false, false)),
        ".." | "o.." | "*.." => Some((ArrowHead::None, true, false)),
        _ => None,
    }
}

fn parse(source: &str) -> Result<Parsed, MermaidError> {
    let mut classes: Vec<ClassBox> = Vec::new();
    let mut index_of: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut relations: Vec<Relation> = Vec::new();
    let declare = |name: &str,
                   classes: &mut Vec<ClassBox>,
                   index_of: &mut std::collections::HashMap<String, usize>|
     -> usize {
        if let Some(&index) = index_of.get(name) {
            return index;
        }
        let index = classes.len();
        index_of.insert(name.to_owned(), index);
        classes.push(ClassBox {
            name: name.to_owned(),
            members: Vec::new(),
        });
        index
    };
    let mut in_block: Option<usize> = None;
    for (offset, raw) in source.lines().enumerate() {
        let line_number = offset + 1;
        let line = raw.trim();
        if offset == 0 || line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("direction") || lower.starts_with("note") {
            return Err(MermaidError::new(
                line_number,
                format!("unsupported class directive `{line}`"),
            ));
        }
        // Inside a `class X {` block every line is a member until `}`.
        if let Some(index) = in_block {
            if line == "}" {
                in_block = None;
            } else if !line.is_empty() {
                classes[index]
                    .members
                    .push(line.trim_matches('~').to_owned());
            }
            continue;
        }
        // `class Foo {` block opener (closing brace may follow on later lines).
        if lower.starts_with("class ") && line.contains('{') {
            let name = line[6..]
                .trim()
                .trim_end_matches('{')
                .trim()
                .trim_matches('"')
                .to_owned();
            if name.is_empty() {
                return Err(MermaidError::new(
                    line_number,
                    format!("bad class block `{line}`"),
                ));
            }
            let index = declare(&name, &mut classes, &mut index_of);
            in_block = Some(index);
            continue;
        }
        if let Some(rest) = strip_keyword(line, "class") {
            let name = rest.trim().trim_matches('"');
            if name.is_empty() {
                return Err(MermaidError::new(line_number, "empty class name"));
            }
            declare(name, &mut classes, &mut index_of);
            continue;
        }
        // Relations are checked before member lines because a labeled relation like
        // `Animal --> Food : eats` also contains ` : `.
        let (endpoints, label) = match line.split_once(':') {
            Some((endpoints, label)) => (endpoints.trim(), Some(label.trim().to_owned())),
            None => (line, None),
        };
        let mut matched = None;
        for token in [
            "--|>", "<|--", "..|>", "<|..", "-->", "<--", "..>", "<..", "o--", "--", "*--", "o..",
            "..", "*..",
        ] {
            if let Some((left, right)) = endpoints.split_once(token) {
                matched = Some((left.trim().to_owned(), token, right.trim().to_owned()));
                break;
            }
        }
        if let Some((left, token, right)) = matched {
            if left.is_empty() || right.is_empty() {
                return Err(MermaidError::new(
                    line_number,
                    format!("empty endpoint in `{line}`"),
                ));
            }
            let (arrow, dashed, reversed) = relation_kind(token).ok_or_else(|| {
                MermaidError::new(line_number, format!("unknown relation `{token}`"))
            })?;
            let left_index = declare(&left, &mut classes, &mut index_of);
            let right_index = declare(&right, &mut classes, &mut index_of);
            relations.push(Relation {
                from: left_index,
                to: right_index,
                arrow,
                dashed,
                reversed,
                label,
            });
            continue;
        }
        // One-line member: `Foo : +member`.
        if let Some((name, member)) = line.split_once(" : ") {
            let name = name.trim();
            let member = member.trim();
            if name.is_empty() || member.is_empty() {
                return Err(MermaidError::new(
                    line_number,
                    format!("bad member line `{line}`"),
                ));
            }
            let index = declare(name, &mut classes, &mut index_of);
            classes[index].members.push(member.to_owned());
            continue;
        }
        return Err(MermaidError::new(
            line_number,
            format!("cannot parse relation in `{line}`"),
        ));
    }
    Ok(Parsed { classes, relations })
}

/// Strip a leading keyword and return the remainder.
fn strip_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let prefix = line.get(..keyword.len())?;
    if prefix.eq_ignore_ascii_case(keyword)
        && line[keyword.len()..].starts_with(|byte: char| byte.is_ascii_whitespace())
    {
        Some(line[keyword.len()..].trim())
    } else {
        None
    }
}

/// Parse and lay out a class diagram source on a fixed grid.
pub fn layout(
    source: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
    theme: &MermaidTheme,
) -> Result<MermaidLayout, MermaidError> {
    let parsed = parse(source)?;
    if parsed.classes.is_empty() {
        return Err(MermaidError::new(1, "class diagram has no classes"));
    }
    let label_font = font_size * 0.95;
    let line_height = font_size * 1.35;
    // Box sizes from the widest member line.
    let sizes: Vec<(f32, f32)> = parsed
        .classes
        .iter()
        .map(|class| {
            let title_width = measurer.measure(&class.name, label_font, None) + 24.0;
            let member_width = class
                .members
                .iter()
                .map(|member| measurer.measure(member, label_font * 0.92, None) + 24.0)
                .fold(0.0f32, f32::max);
            let width = title_width.max(member_width).max(96.0).min(220.0);
            let height = TITLE_BAND + class.members.len() as f32 * line_height * 0.92 + 8.0;
            (width, height.max(TITLE_BAND + 16.0))
        })
        .collect();
    // Grid layout: square-ish arrangement, left to right then top to bottom.
    let count = parsed.classes.len();
    let columns = ((count as f32).sqrt().ceil() as usize).max(1);
    let cell_width = sizes.iter().map(|size| size.0).fold(0.0f32, f32::max) + 48.0;
    let cell_height = sizes.iter().map(|size| size.1).fold(0.0f32, f32::max) + 48.0;
    let rows = (count + columns - 1) / columns;
    let total_width = (columns as f32 * cell_width + 16.0).min(max_width.max(cell_width + 16.0));
    let total_height = rows as f32 * cell_height + 16.0;
    let mut centers = vec![(0.0f32, 0.0f32); count];
    for (index, center) in centers.iter_mut().enumerate() {
        let column = index % columns;
        let row = index / columns;
        *center = (
            8.0 + column as f32 * cell_width + cell_width / 2.0,
            8.0 + row as f32 * cell_height + cell_height / 2.0,
        );
    }
    let mut result = MermaidLayout {
        width: total_width,
        height: total_height,
        shapes: Vec::new(),
        texts: Vec::new(),
    };
    // Relations first so boxes cover their endpoints.
    for relation in &parsed.relations {
        let (from, to) = if relation.reversed {
            (relation.to, relation.from)
        } else {
            (relation.from, relation.to)
        };
        let (fx, fy) = centers[from];
        let (fw, fh) = sizes[from];
        let (tx, ty) = centers[to];
        let (_tw, _th) = sizes[to];
        // Straight connector trimmed at the box borders along the center line.
        let (start, end) = trim_segment((fx, fy), (tx, ty), (fw, fh), sizes[to]);
        result.shapes.push(Shape::Polyline {
            points: vec![start, end],
            thickness: 1.4,
            dash: if relation.dashed {
                Some((4.0, 4.0))
            } else {
                None
            },
            color: theme.line,
            arrow: relation.arrow,
        });
        if let Some(label) = &relation.label {
            if !label.is_empty() {
                result.texts.push(TextLabel {
                    x: (start.0 + end.0) / 2.0,
                    baseline: (start.1 + end.1) / 2.0 - 4.0 + label_font * 0.85 * 0.35,
                    text: label.clone(),
                    font_size: label_font * 0.85,
                    color: theme.text,
                    bold: false,
                });
            }
        }
    }
    // Class boxes: title band, optional member list, centered labels.
    for (index, class) in parsed.classes.iter().enumerate() {
        let (cx, cy) = centers[index];
        let (w, h) = sizes[index];
        let x = cx - w / 2.0;
        let y = cy - h / 2.0;
        result.shapes.push(Shape::Rect {
            x,
            y,
            width: w,
            height: h,
            radius: 2.0,
            fill: Some(theme.node_fill),
            stroke: Some(theme.node_stroke),
            thickness: 1.4,
        });
        // Title band: a thin underline drawn as a polyline.
        result.shapes.push(Shape::Polyline {
            points: vec![(x, y + TITLE_BAND), (x + w, y + TITLE_BAND)],
            thickness: 1.2,
            dash: None,
            color: theme.node_stroke,
            arrow: ArrowHead::None,
        });
        result.texts.push(TextLabel {
            x: cx,
            baseline: y + TITLE_BAND / 2.0 + label_font * 0.35,
            text: class.name.clone(),
            font_size: label_font,
            color: theme.text,
            bold: true,
        });
        for (member_index, member) in class.members.iter().enumerate() {
            let member_font = label_font * 0.92;
            let baseline = y + TITLE_BAND + line_height * 0.92 * (member_index as f32 + 0.7);
            let member_width = measurer.measure(member, member_font, None);
            result.texts.push(TextLabel {
                x: x + 12.0 + member_width / 2.0,
                baseline,
                text: member.clone(),
                font_size: member_font,
                color: theme.text,
                bold: false,
            });
        }
    }
    Ok(result)
}

/// Trim a center-to-center segment so it starts and ends on the box borders.
fn trim_segment(
    from: (f32, f32),
    to: (f32, f32),
    from_size: (f32, f32),
    to_size: (f32, f32),
) -> ((f32, f32), (f32, f32)) {
    let trim = |center: (f32, f32), size: (f32, f32), other: (f32, f32)| -> (f32, f32) {
        let dx = other.0 - center.0;
        let dy = other.1 - center.1;
        if dx.abs() < 0.5 {
            return (center.0, center.1 + dy.signum() * size.1 / 2.0);
        }
        if dy.abs() < 0.5 {
            return (center.0 + dx.signum() * size.0 / 2.0, center.1);
        }
        // Border crossing parameter for the half-width and half-height walls.
        let half_width = size.0 / 2.0;
        let half_height = size.1 / 2.0;
        let t_x = half_width / dx.abs();
        let t_y = half_height / dy.abs();
        let t = t_x.min(t_y);
        (center.0 + dx * t, center.1 + dy * t)
    };
    (trim(from, from_size, to), trim(to, to_size, from))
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
    fn parses_blocks_members_and_relations() {
        let source = "classDiagram\nclass Animal {\n  +String name\n  +eat()\n}\nclass Dog\nAnimal <|-- Dog\nDog : +bark()\nAnimal --> Food : eats";
        let parsed = parse(source).expect("valid class diagram");
        assert_eq!(parsed.classes.len(), 3, "Animal, Dog, Food");
        let animal = &parsed.classes[0];
        assert_eq!(animal.name, "Animal");
        assert_eq!(animal.members, ["+String name", "+eat()"]);
        assert_eq!(parsed.relations.len(), 2);
        assert!(
            parsed.relations[0].reversed,
            "`<|--` points at the left side"
        );
    }

    #[test]
    fn renders_boxes_and_connectors() {
        let source = "classDiagram\nAnimal <|-- Dog\nAnimal --> Food";
        let result = layout_source(source).expect("valid class diagram");
        let boxes = result
            .shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Rect { .. }))
            .count();
        let connectors = result
            .shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Polyline { .. }))
            .count();
        assert_eq!(boxes, 3);
        assert_eq!(connectors, 5, "2 relations + 3 title underlines");
        assert!(result.width > 0.0 && result.height > 0.0);
    }

    #[test]
    fn grid_positions_are_non_negative() {
        let source = "classDiagram\nA -- B\nA -- C\nA -- D\nA -- E";
        let result = layout_source(source).expect("valid class diagram");
        for shape in &result.shapes {
            if let Shape::Rect { x, y, .. } = shape {
                assert!(*x >= 0.0 && *y >= 0.0);
            }
        }
    }

    #[test]
    fn direction_directive_is_unsupported() {
        let error = layout_source("classDiagram\ndirection LR\nA -- B").expect_err("unsupported");
        assert_eq!(error.line, 2);
    }
}
