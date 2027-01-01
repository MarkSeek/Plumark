//! State diagram (`stateDiagram-v2` / `stateDiagram`) parsing and layout.
//!
//! Supported subset: `[*]` start/end pseudo states, `state "Label" as Id` aliases,
//! plain ids, and transitions `A --> B` with optional `: label`. Composite states and
//! notes are unsupported and fail with a `MermaidError`. Layout reuses the shared
//! layered DAG engine from `crate::layout`.

use crate::error::MermaidError;
use crate::layout::{self, Direction};
use crate::model::{ArrowHead, MermaidLayout, Shape, TextLabel};
use crate::theme::MermaidTheme;
use rr_text::TextMeasurer;

const START: &str = "[*]";

struct ParsedEdge {
    from: String,
    to: String,
    label: Option<String>,
}

struct Parsed {
    states: Vec<(String, String)>, // (id, label)
    edges: Vec<ParsedEdge>,
}

fn parse(source: &str) -> Result<Parsed, MermaidError> {
    let mut states: Vec<(String, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut edges: Vec<ParsedEdge> = Vec::new();
    let declare = |id: String,
                   label: String,
                   states: &mut Vec<(String, String)>,
                   seen: &mut std::collections::HashSet<String>| {
        if !id.is_empty() && seen.insert(id.clone()) {
            states.push((id, label));
        }
    };
    for (offset, raw) in source.lines().enumerate() {
        let line_number = offset + 1;
        let line = raw.trim();
        if offset == 0 || line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("note ") {
            return Err(MermaidError::new(
                line_number,
                format!("unsupported state directive `{line}`"),
            ));
        }
        // Composite states (opening braces) and `direction` are unsupported / ignored.
        if lower.starts_with("state ") && line.contains('{') {
            return Err(MermaidError::new(
                line_number,
                format!("composite states are unsupported: `{line}`"),
            ));
        }
        if lower.starts_with("direction") {
            continue;
        }
        // Alias declaration: `state "Long label" as Id`.
        if lower.starts_with("state ") && line.contains(" as ") {
            let rest = line[6..].trim();
            let Some(as_offset) = rest.to_ascii_lowercase().find(" as ") else {
                return Err(MermaidError::new(
                    line_number,
                    format!("bad state alias in `{line}`"),
                ));
            };
            let label = rest[..as_offset].trim().trim_matches('"').to_owned();
            let id = rest[as_offset + 4..].trim().to_owned();
            if id.is_empty() || label.is_empty() {
                return Err(MermaidError::new(
                    line_number,
                    format!("bad state alias in `{line}`"),
                ));
            }
            declare(id, label, &mut states, &mut seen);
            continue;
        }
        // Transition: `From --> To [: label]`.
        let (endpoints, label) = match line.split_once(':') {
            Some((endpoints, label)) => (endpoints.trim(), Some(label.trim().to_owned())),
            None => (line, None),
        };
        let Some((from_raw, to_raw)) = endpoints.split_once("-->") else {
            return Err(MermaidError::new(
                line_number,
                format!("cannot parse transition in `{line}`"),
            ));
        };
        let from = normalize_state(from_raw.trim());
        let to = normalize_state(to_raw.trim());
        if from.is_empty() || to.is_empty() {
            return Err(MermaidError::new(
                line_number,
                format!("empty state in `{line}`"),
            ));
        }
        declare(from.clone(), from.clone(), &mut states, &mut seen);
        declare(to.clone(), to.clone(), &mut states, &mut seen);
        edges.push(ParsedEdge { from, to, label });
    }
    Ok(Parsed { states, edges })
}

/// Map `[*]` to a sentinel id and pass everything else through.
fn normalize_state(raw: &str) -> String {
    raw.to_owned()
}

/// True when a state id refers to the start/end pseudo state.
fn is_pseudo(id: &str) -> bool {
    id == START
}

/// Parse and lay out a state diagram source.
pub fn layout(
    source: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
    theme: &MermaidTheme,
) -> Result<MermaidLayout, MermaidError> {
    let parsed = parse(source)?;
    if parsed.states.is_empty() {
        return Err(MermaidError::new(1, "state diagram has no states"));
    }
    let ids: Vec<String> = parsed.states.iter().map(|(id, _)| id.clone()).collect();
    let index_of: std::collections::HashMap<&str, usize> = parsed
        .states
        .iter()
        .enumerate()
        .map(|(index, (id, _))| (id.as_str(), index))
        .collect();
    let edges: Vec<(usize, usize)> = parsed
        .edges
        .iter()
        .map(|edge| (index_of[edge.from.as_str()], index_of[edge.to.as_str()]))
        .collect();
    // Measure and size: pseudo states are small circles, real states are rounded boxes.
    let line_height = font_size * 1.35;
    let sizes: Vec<(f32, f32)> = parsed
        .states
        .iter()
        .map(|(id, label)| {
            if is_pseudo(id) {
                (26.0, 26.0)
            } else {
                let width = (measurer.measure(label, font_size, None) + 28.0).max(64.0);
                (width, (line_height + 16.0).max(34.0))
            }
        })
        .collect();
    let ranks = layout::compute_ranks(ids.len(), &edges);
    let order = layout::order_by_barycenter(ids.len(), &edges, &ranks);
    let (positions, total_width, total_height) = layout::assign_positions(
        ids.len(),
        &ranks,
        &order,
        &sizes,
        Direction::TopDown,
        56.0,
        40.0,
        12.0,
    );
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
    for edge in &parsed.edges {
        let from = index_of[edge.from.as_str()];
        let to = index_of[edge.to.as_str()];
        let (fx, fy, fw, fh) = {
            let (x, y) = positions[from];
            let (w, h) = sizes[from];
            (x * scale, y * scale, w * scale, h * scale)
        };
        let (tx, ty, tw, th) = {
            let (x, y) = positions[to];
            let (w, h) = sizes[to];
            (x * scale, y * scale, w * scale, h * scale)
        };
        let points = layout::route_edge(
            (fx, fy, fw, fh),
            (tx, ty, tw, th),
            Direction::TopDown,
            ranks[from] == ranks[to],
        );
        result.shapes.push(Shape::Polyline {
            points,
            thickness: 1.4,
            dash: None,
            color: theme.line,
            arrow: ArrowHead::Normal,
        });
        if let Some(label) = &edge.label {
            if !label.is_empty() {
                let (sx, sy, ex, ey) = (fx + fw / 2.0, fy + fh, tx + tw / 2.0, ty);
                result.texts.push(TextLabel {
                    x: (sx + ex) / 2.0,
                    baseline: (sy + ey) / 2.0 - 4.0 + font_size * 0.35,
                    text: label.clone(),
                    font_size: font_size * 0.9,
                    color: theme.text,
                    bold: false,
                });
            }
        }
    }
    for (index, (id, label)) in parsed.states.iter().enumerate() {
        let (x, y) = positions[index];
        let (w, h) = sizes[index];
        let (x, y, w, h) = (x * scale, y * scale, w * scale, h * scale);
        if is_pseudo(id) {
            result.shapes.push(Shape::Ellipse {
                cx: x + w / 2.0,
                cy: y + h / 2.0,
                rx: w / 2.0,
                ry: h / 2.0,
                fill: Some(theme.text),
                stroke: Some(theme.text),
                thickness: 1.4,
            });
        } else {
            result.shapes.push(Shape::Rect {
                x,
                y,
                width: w,
                height: h,
                radius: (h / 2.0).min(14.0),
                fill: Some(theme.node_fill),
                stroke: Some(theme.node_stroke),
                thickness: 1.4,
            });
            result.texts.push(TextLabel {
                x: x + w / 2.0,
                baseline: y + h / 2.0 + font_size * 0.35,
                text: label.clone(),
                font_size,
                color: theme.text,
                bold: false,
            });
        }
    }
    Ok(result)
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
    fn lays_out_start_end_transitions() {
        let source =
            "stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nRunning --> [*] : stop";
        let result = layout_source(source).expect("valid state diagram");
        // 3 states (Idle, Running, one [*] sentinel) + 3 edges.
        let nodes = result
            .shapes
            .iter()
            .filter(|shape| !matches!(shape, Shape::Polyline { .. }))
            .count();
        let edges = result
            .shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Polyline { .. }))
            .count();
        assert_eq!(nodes, 3);
        assert_eq!(edges, 3);
        assert_eq!(
            result.texts.len(),
            2 + 2,
            "two state labels + two transition labels"
        );
    }

    #[test]
    fn alias_declaration_uses_the_label() {
        let source = "stateDiagram-v2\nstate \"Enabled Mode\" as EM\n[*] --> EM";
        let parsed = parse(source).expect("valid state diagram");
        assert_eq!(
            parsed.states,
            vec![
                ("EM".to_owned(), "Enabled Mode".to_owned()),
                ("[*]".to_owned(), "[*]".to_owned()),
            ]
        );
    }

    #[test]
    fn notes_are_unsupported() {
        let error = layout_source("stateDiagram-v2\n[*] --> A\nnote right of A : hi")
            .expect_err("notes unsupported");
        assert_eq!(error.line, 3);
    }

    #[test]
    fn malformed_transition_fails() {
        assert!(layout_source("stateDiagram-v2\nA ~~> B").is_err());
    }
}
