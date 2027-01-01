//! Pie chart (`pie`) parsing and layout.
//!
//! Supported subset: a `pie` header (with optional `showData`), an optional `title`
//! line, and `"Label" : value` data lines. Values are non-negative numbers and the
//! total must be greater than zero. Anything else fails with a `MermaidError`.

use crate::error::MermaidError;
use crate::model::{MermaidLayout, Shape, TextLabel};
use crate::theme::{MermaidTheme, PIE_PALETTE};
use rr_text::TextMeasurer;

struct Parsed {
    title: Option<String>,
    slices: Vec<(String, f32)>,
}

fn parse(source: &str) -> Result<Parsed, MermaidError> {
    let mut title: Option<String> = None;
    let mut slices: Vec<(String, f32)> = Vec::new();
    for (offset, raw) in source.lines().enumerate() {
        let line_number = offset + 1;
        let line = raw.trim();
        if offset == 0 {
            // `pie`, `pie showData` or `pie title Some Title` all start the same way.
            if line
                .get(..3)
                .map_or(false, |prefix| prefix.eq_ignore_ascii_case("pie"))
            {
                let rest = line[3..].trim();
                if rest
                    .get(..5)
                    .map_or(false, |prefix| prefix.eq_ignore_ascii_case("title"))
                {
                    title = Some(rest[5..].trim().trim_matches('"').to_owned());
                }
                continue;
            }
            return Err(MermaidError::new(
                line_number,
                format!("expected `pie` header, got `{line}`"),
            ));
        }
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("title") {
            title = Some(line[5..].trim().trim_matches('"').to_owned());
            continue;
        }
        if lower.starts_with("showdata") {
            continue;
        }
        // Data line: `"Label" : value` (quotes optional).
        let Some((label_part, value_part)) = line.split_once(':') else {
            return Err(MermaidError::new(
                line_number,
                format!("data line needs `\"label\" : value` in `{line}`"),
            ));
        };
        let label = label_part.trim().trim_matches('"').to_owned();
        let value: f32 = value_part.trim().parse().map_err(|_| {
            MermaidError::new(
                line_number,
                format!("invalid value `{}`", value_part.trim()),
            )
        })?;
        if !value.is_finite() || value < 0.0 {
            return Err(MermaidError::new(line_number, "value must be non-negative"));
        }
        if label.is_empty() {
            return Err(MermaidError::new(line_number, "empty slice label"));
        }
        slices.push((label, value));
    }
    Ok(Parsed { title, slices })
}

/// Parse and lay out a pie chart source.
pub fn layout(
    source: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
    theme: &MermaidTheme,
) -> Result<MermaidLayout, MermaidError> {
    let parsed = parse(source)?;
    if parsed.slices.is_empty() {
        return Err(MermaidError::new(1, "pie chart has no data"));
    }
    let total: f32 = parsed.slices.iter().map(|(_, value)| value).sum();
    if total <= 0.0 {
        return Err(MermaidError::new(1, "pie chart total is zero"));
    }
    let label_font = font_size * 0.95;
    let label_line = label_font * 1.35;
    let margin = 12.0;
    let legend_width = parsed
        .slices
        .iter()
        .map(|(label, value)| {
            let text = format!("{label} ({value:.0})");
            (measurer.measure(&text, label_font, None) + 46.0).max(110.0)
        })
        .fold(0.0f32, f32::max);
    let available = (max_width - margin * 2.0 - legend_width).max(120.0);
    let radius = (available / 2.0).min(180.0);
    let title_height = if parsed.title.is_some() {
        font_size * 1.9
    } else {
        8.0
    };
    let center_x = margin + radius;
    let center_y = title_height + 16.0 + radius;
    let pie_bottom = center_y + radius + 24.0;
    let legend_height = parsed.slices.len() as f32 * (label_line + 8.0) + 16.0;
    let total_height = pie_bottom.max(title_height + 16.0 + legend_height) + margin;
    let total_width = margin * 2.0 + radius * 2.0 + 32.0 + legend_width;
    let mut result = MermaidLayout {
        width: total_width,
        height: total_height,
        shapes: Vec::new(),
        texts: Vec::new(),
    };
    if let Some(title) = &parsed.title {
        result.texts.push(TextLabel {
            x: total_width / 2.0,
            baseline: title_height * 0.85,
            text: title.clone(),
            font_size,
            color: theme.text,
            bold: true,
        });
    }
    // One filled polygon per slice, stroked with the band color to separate wedges.
    let mut start_angle = -std::f32::consts::FRAC_PI_2;
    for (index, (label, value)) in parsed.slices.iter().enumerate() {
        let sweep = (value / total) * std::f32::consts::TAU;
        let segments = ((sweep / std::f32::consts::TAU) * 48.0).ceil().max(2.0) as usize;
        let mut points = vec![(center_x, center_y)];
        for step in 0..=segments {
            let angle = start_angle + sweep * step as f32 / segments as f32;
            points.push((
                center_x + radius * angle.cos(),
                center_y + radius * angle.sin(),
            ));
        }
        let middle = start_angle + sweep / 2.0;
        result.shapes.push(Shape::Polygon {
            points,
            fill: Some(PIE_PALETTE[index % PIE_PALETTE.len()]),
            stroke: Some(theme.band),
            thickness: 1.2,
            closed: true,
        });
        if sweep > 0.35 {
            result.texts.push(TextLabel {
                x: center_x + radius * 0.62 * middle.cos(),
                baseline: center_y + radius * 0.62 * middle.sin() + label_font * 0.85 * 0.35,
                text: format!("{}%", (value / total * 100.0).round() as i32),
                font_size: label_font * 0.85,
                color: theme.text,
                bold: false,
            });
        }
        // Legend entry: color swatch (thick short stroke) plus `label (value)` text.
        let legend_x = center_x + radius + 32.0;
        let legend_y = title_height + 16.0 + index as f32 * (label_line + 8.0);
        result.shapes.push(Shape::Polyline {
            points: vec![
                (legend_x, legend_y + label_line / 2.0),
                (legend_x + 16.0, legend_y + label_line / 2.0),
            ],
            thickness: 10.0,
            dash: None,
            color: PIE_PALETTE[index % PIE_PALETTE.len()],
            arrow: crate::model::ArrowHead::None,
        });
        let legend_text = format!("{label} ({value:.0})");
        let text_width = measurer.measure(&legend_text, label_font, None);
        result.texts.push(TextLabel {
            x: legend_x + 24.0 + text_width / 2.0,
            baseline: legend_y + label_line / 2.0 + label_font * 0.35,
            text: legend_text,
            font_size: label_font,
            color: theme.text,
            bold: false,
        });
        start_angle += sweep;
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
    fn parses_title_and_slices() {
        let parsed = parse("pie title Demo\n\"a\" : 3\nb : 7").expect("valid pie");
        assert_eq!(parsed.title.as_deref(), Some("Demo"));
        assert_eq!(
            parsed.slices,
            vec![("a".to_owned(), 3.0), ("b".to_owned(), 7.0)]
        );
    }

    #[test]
    fn renders_one_polygon_per_slice_and_legend_entries() {
        let result = layout_source("pie\n\"a\" : 3\nb : 7").expect("valid pie");
        let polygons = result
            .shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Polygon { .. }))
            .count();
        assert_eq!(polygons, 2, "one filled slice per data line");
        // title(0 here) + 2 percentages + 2 legend texts.
        assert_eq!(result.texts.len(), 4);
        assert!(result.width > 0.0 && result.height > 0.0);
    }

    #[test]
    fn percentage_labels_are_complementary() {
        let result = layout_source("pie\n\"a\" : 3\nb : 7").expect("valid pie");
        let percents: Vec<String> = result
            .texts
            .iter()
            .filter(|label| label.text.ends_with('%'))
            .map(|label| label.text.clone())
            .collect();
        assert_eq!(percents, ["30%", "70%"]);
    }

    #[test]
    fn empty_data_fails() {
        assert!(layout_source("pie title Empty").is_err());
    }

    #[test]
    fn invalid_value_fails_with_line_number() {
        let error = layout_source("pie\n\"a\" : abc").expect_err("invalid value");
        assert_eq!(error.line, 2);
    }
}
