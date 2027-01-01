//! Sequence diagram (`sequenceDiagram`) parsing and layout.
//!
//! Supported subset: explicit `participant Name` (with `as` aliases) and implicit
//! participants from message order, messages `->>`, `-->>`, `-x`, `--)`, `->`, `--`,
//! self messages, and `%%` comments. `autonumber`, `activate`/`deactivate`, `note`
//! and `loop` blocks are not supported and fail with a `MermaidError`.

use crate::error::MermaidError;
use crate::model::{ArrowHead, MermaidLayout, Shape, TextLabel};
use crate::theme::MermaidTheme;
use rr_text::TextMeasurer;

const HEADER_HEIGHT: f32 = 40.0;
const MESSAGE_GAP: f32 = 40.0;
const MIN_PARTICIPANT_GAP: f32 = 56.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum MessageKind {
    /// `->>` solid arrow with filled head.
    SolidArrow,
    /// `-->>` dashed arrow with filled head.
    DashedArrow,
    /// `-x` solid line with a cross head.
    Cross,
    /// `--)` dashed line with an open circle head.
    OpenCircle,
    /// `->` solid line without a head.
    SolidLine,
    /// `--` dashed line without a head.
    DashedLine,
}

impl MessageKind {
    fn dash(self) -> Option<(f32, f32)> {
        match self {
            MessageKind::DashedArrow | MessageKind::OpenCircle | MessageKind::DashedLine => {
                Some((4.0, 4.0))
            }
            _ => None,
        }
    }

    fn arrow(self) -> ArrowHead {
        match self {
            MessageKind::SolidArrow | MessageKind::DashedArrow => ArrowHead::Normal,
            MessageKind::Cross => ArrowHead::Cross,
            MessageKind::OpenCircle => ArrowHead::Circle,
            _ => ArrowHead::None,
        }
    }
}

#[derive(Debug, Clone)]
struct Message {
    from: usize,
    to: usize,
    kind: MessageKind,
    text: String,
}

struct Parsed {
    participants: Vec<String>,
    messages: Vec<Message>,
}

/// Parse a sequence diagram source.
fn parse(source: &str) -> Result<Parsed, MermaidError> {
    let mut participants: Vec<String> = Vec::new();
    let mut index_of: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut messages: Vec<Message> = Vec::new();
    let participant = |name: &str,
                       participants: &mut Vec<String>,
                       index_of: &mut std::collections::HashMap<String, usize>|
     -> usize {
        if let Some(&index) = index_of.get(name) {
            return index;
        }
        let index = participants.len();
        index_of.insert(name.to_owned(), index);
        participants.push(name.to_owned());
        index
    };
    for (offset, raw) in source.lines().enumerate() {
        let line_number = offset + 1;
        let line = raw.trim();
        if offset == 0 || line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("autonumber")
            || lower.starts_with("activate")
            || lower.starts_with("deactivate")
            || lower.starts_with("note")
            || lower.starts_with("loop")
            || lower.starts_with("alt")
            || lower.starts_with("else")
            || lower.starts_with("opt")
            || lower == "end"
        {
            return Err(MermaidError::new(
                line_number,
                format!("unsupported sequence directive `{line}`"),
            ));
        }
        if let Some(rest) = strip_keyword(line, "participant") {
            // `participant A` or `participant A as Alias`.
            let (id, _alias) = match rest.split_once(" as ") {
                Some((id, alias)) => (id.trim(), Some(alias.trim())),
                None => (rest.trim(), None),
            };
            if id.is_empty() {
                return Err(MermaidError::new(line_number, "empty participant name"));
            }
            participant(id, &mut participants, &mut index_of);
            continue;
        }
        // Message line: `From Kind To: text`.
        let Some((endpoints, text)) = line.split_once(':') else {
            return Err(MermaidError::new(
                line_number,
                format!("message needs `: text` in `{line}`"),
            ));
        };
        let (kind, from_name, to_name) = parse_message_endpoints(endpoints, line_number)?;
        let from = participant(from_name, &mut participants, &mut index_of);
        let to = participant(to_name, &mut participants, &mut index_of);
        messages.push(Message {
            from,
            to,
            kind,
            text: text.trim().to_owned(),
        });
    }
    Ok(Parsed {
        participants,
        messages,
    })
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

/// Split `From Kind To` into the kind and the two participant names.
fn parse_message_endpoints(
    endpoints: &str,
    line_number: usize,
) -> Result<(MessageKind, &str, &str), MermaidError> {
    for (token, kind) in [
        ("-->>", MessageKind::DashedArrow),
        ("->>", MessageKind::SolidArrow),
        ("--)", MessageKind::OpenCircle),
        ("-)", MessageKind::OpenCircle),
        ("-x", MessageKind::Cross),
        ("--", MessageKind::DashedLine),
        ("->", MessageKind::SolidLine),
    ] {
        if let Some((from, to)) = endpoints.split_once(token) {
            let from = from.trim();
            let to = to.trim();
            if from.is_empty() || to.is_empty() {
                return Err(MermaidError::new(
                    line_number,
                    format!("empty participant in `{endpoints}`"),
                ));
            }
            return Ok((kind, from, to));
        }
    }
    Err(MermaidError::new(
        line_number,
        format!("cannot parse message arrow in `{endpoints}`"),
    ))
}

/// Parse and lay out a sequence diagram source.
pub fn layout(
    source: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
    theme: &MermaidTheme,
) -> Result<MermaidLayout, MermaidError> {
    let parsed = parse(source)?;
    if parsed.participants.is_empty() {
        return Err(MermaidError::new(1, "sequence diagram has no participants"));
    }
    let label_font = font_size * 0.95;
    let line_height = font_size * 1.35;
    // Participant boxes sized by their names, then spaced with a minimum gap.
    let box_widths: Vec<f32> = parsed
        .participants
        .iter()
        .map(|name| (measurer.measure(name, label_font, None) + 24.0).max(64.0))
        .collect();
    let box_height = line_height + 14.0;
    let natural_total: f32 = box_widths.iter().sum::<f32>()
        + MIN_PARTICIPANT_GAP * (parsed.participants.len().saturating_sub(1)) as f32;
    let scale = if natural_total + 24.0 > max_width && natural_total > 0.0 {
        max_width / (natural_total + 24.0)
    } else {
        1.0
    };
    let margin = 12.0;
    let positions: Vec<f32> = {
        let mut offsets = Vec::with_capacity(parsed.participants.len());
        let mut cursor = margin;
        for width in &box_widths {
            offsets.push(cursor);
            cursor += width + MIN_PARTICIPANT_GAP;
        }
        offsets
    };
    let total_width = (natural_total + margin * 2.0) * scale;
    // Vertical extent: header plus one slot per message plus the closing lifeline space.
    let content_bottom =
        HEADER_HEIGHT + box_height + MESSAGE_GAP * parsed.messages.len() as f32 + 24.0;
    let total_height = (content_bottom + box_height) * scale;
    let lifeline_bottom = content_bottom;
    let mut result = MermaidLayout {
        width: total_width,
        height: total_height,
        shapes: Vec::new(),
        texts: Vec::new(),
    };
    let x_at = |index: usize| -> f32 {
        let center = positions[index] + box_widths[index] / 2.0;
        center * scale
    };
    // Lifelines.
    for index in 0..parsed.participants.len() {
        let x = x_at(index);
        result.shapes.push(Shape::Polyline {
            points: vec![
                (x, (HEADER_HEIGHT + box_height) * scale),
                (x, lifeline_bottom * scale),
            ],
            thickness: 1.2,
            dash: Some((4.0, 5.0)),
            color: theme.line,
            arrow: ArrowHead::None,
        });
    }
    // Participant boxes (drawn after lifelines so they cover the line start) and labels.
    for (index, name) in parsed.participants.iter().enumerate() {
        let x = positions[index] * scale;
        result.shapes.push(Shape::Rect {
            x,
            y: HEADER_HEIGHT * scale,
            width: box_widths[index] * scale,
            height: box_height * scale,
            radius: 4.0,
            fill: Some(theme.node_fill),
            stroke: Some(theme.node_stroke),
            thickness: 1.4,
        });
        result.texts.push(TextLabel {
            x: x + box_widths[index] * scale / 2.0,
            baseline: HEADER_HEIGHT * scale + box_height / 2.0 + label_font * 0.35,
            text: name.clone(),
            font_size: label_font * scale.max(0.8),
            color: theme.text,
            bold: true,
        });
    }
    // Messages.
    for (row, message) in parsed.messages.iter().enumerate() {
        let y = (HEADER_HEIGHT + box_height + MESSAGE_GAP * (row as f32 + 0.7)) * scale;
        let from_x = x_at(message.from);
        let to_x = x_at(message.to);
        if message.from == message.to {
            // Self message: a small rectangular detour to the right of the lifeline.
            let loop_width = 44.0 * scale;
            result.shapes.push(Shape::Polyline {
                points: vec![
                    (from_x, y),
                    (from_x + loop_width, y),
                    (from_x + loop_width, y + 16.0 * scale),
                    (from_x, y + 16.0 * scale),
                ],
                thickness: 1.4,
                dash: message.kind.dash(),
                color: theme.line,
                arrow: message.kind.arrow(),
            });
            result.texts.push(TextLabel {
                x: from_x
                    + loop_width
                    + 8.0
                    + measurer.measure(&message.text, label_font * 0.9, None) / 2.0,
                baseline: y + 16.0 * scale + 4.0 + label_font * 0.8 * 0.35,
                text: message.text.clone(),
                font_size: label_font * 0.9,
                color: theme.text,
                bold: false,
            });
        } else {
            result.shapes.push(Shape::Polyline {
                points: vec![(from_x, y), (to_x, y)],
                thickness: 1.4,
                dash: message.kind.dash(),
                color: theme.line,
                arrow: message.kind.arrow(),
            });
            result.texts.push(TextLabel {
                x: (from_x + to_x) / 2.0,
                baseline: y - 6.0 + label_font * 0.9 * 0.35,
                text: message.text.clone(),
                font_size: label_font * 0.9,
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
    fn lays_out_markdown_all_sequence_diagram() {
        let source = "sequenceDiagram\n    participant User\n    participant App\n    participant AI\n\n    User->>App: 输入问题\n    App->>AI: 发送请求\n    AI-->>App: 返回结果\n    App-->>User: 显示回答";
        let result = layout_source(source).expect("valid sequence diagram");
        assert_eq!(
            result.shapes.len(),
            10,
            "3 lifelines + 3 boxes + 4 messages"
        );
        assert_eq!(
            result.texts.len(),
            3 + 4,
            "3 participant names + 4 message texts"
        );
        assert!(result.width > 0.0 && result.height > 0.0);
    }

    #[test]
    fn implicit_participants_are_created_in_message_order() {
        let source = "sequenceDiagram\nA->>B: hi\nB->>C: hello";
        let parsed = parse(source).expect("valid sequence diagram");
        assert_eq!(parsed.participants, ["A", "B", "C"]);
    }

    #[test]
    fn all_arrow_kinds_are_recognized() {
        let source = "sequenceDiagram\nA->>B: solid\nA-->>B: dashed\nA-xB: cross\nA--)B: open\nA->B: line\nA--B: plain";
        let parsed = parse(source).expect("valid sequence diagram");
        let kinds: Vec<MessageKind> = parsed.messages.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [
                MessageKind::SolidArrow,
                MessageKind::DashedArrow,
                MessageKind::Cross,
                MessageKind::OpenCircle,
                MessageKind::SolidLine,
                MessageKind::DashedLine,
            ]
        );
    }

    #[test]
    fn self_messages_render_a_detour() {
        let source = "sequenceDiagram\nA->>A: think";
        let result = layout_source(source).expect("valid sequence diagram");
        let polyline = result
            .shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Polyline { points, .. } if points.len() == 4 => Some(points),
                _ => None,
            })
            .next()
            .expect("self message detour");
        assert!(polyline[1].0 > polyline[0].0, "detour goes right");
    }

    #[test]
    fn unsupported_directives_fail_with_line_number() {
        let error = layout_source("sequenceDiagram\nA->>B: hi\nnote over A: hi")
            .expect_err("notes are unsupported");
        assert_eq!(error.line, 3);
    }

    #[test]
    fn missing_message_text_fails() {
        assert!(layout_source("sequenceDiagram\nA->>B").is_err());
    }
}
