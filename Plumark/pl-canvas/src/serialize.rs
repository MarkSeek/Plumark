//! JSON scene serialization and Markdown fenced-code-block conversion.
//!
//! Uses `serde_json::Value` directly so no `serde` derive dependency is introduced.

use serde_json::{json, Value};

use crate::model::{
    CanvasElement, CanvasScene, ElementKind, ElementStyle, FillStyle, Point, StrokeStyle,
};

/// Fenced code block language tag used for embedded canvas scenes.
pub const FENCE_LANG: &str = "canvas";

/// Convert a scene into pretty-printed JSON.
pub fn to_json(scene: &CanvasScene) -> String {
    let elements: Vec<Value> = scene.elements.iter().map(element_to_value).collect();
    let value = json!({
        "version": scene.version.max(1),
        "elements": elements,
    });
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{\n  \"elements\": []\n}".to_owned())
}

/// Parse a scene from JSON, returning a human-readable error on malformed input.
pub fn from_json(input: &str) -> Result<CanvasScene, String> {
    let value: Value =
        serde_json::from_str(input).map_err(|e| format!("invalid canvas JSON: {e}"))?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .min(u32::MAX as u64) as u32;
    if version == 0 || version > 1 {
        return Err(format!("unsupported canvas scene version: {version}"));
    }
    let elements = value
        .get("elements")
        .and_then(Value::as_array)
        .ok_or_else(|| "canvas JSON missing elements array".to_owned())?;
    let mut scene = CanvasScene::new();
    scene.version = version;
    for item in elements {
        scene.push(element_from_value(item)?);
    }
    Ok(scene)
}

/// Wrap a scene in a fenced `canvas` code block for Markdown embedding.
pub fn to_fenced_block(scene: &CanvasScene) -> String {
    format!("```{FENCE_LANG}\n{}\n```", to_json(scene))
}

/// Parse a scene from the body lines of a fenced `canvas` code block.
pub fn from_block_lines(lines: &[String]) -> Result<CanvasScene, String> {
    from_json(&lines.join("\n"))
}

fn number(value: Option<&Value>, name: &str) -> Result<f64, String> {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("canvas element missing numeric field '{name}'"))
}

fn point(value: Option<&Value>, name: &str) -> Result<Point, String> {
    let arr = value
        .and_then(Value::as_array)
        .ok_or_else(|| format!("canvas element missing point field '{name}'"))?;
    if arr.len() < 2 {
        return Err(format!("canvas point '{name}' needs two coordinates"));
    }
    Ok([number(arr.first(), name)?, number(arr.get(1), name)?])
}

fn points(value: Option<&Value>, name: &str) -> Result<Vec<Point>, String> {
    let arr = value
        .and_then(Value::as_array)
        .ok_or_else(|| format!("canvas element missing array field '{name}'"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let p = item
            .as_array()
            .ok_or_else(|| format!("canvas array '{name}' contains a non-point"))?;
        if p.len() < 2 {
            return Err(format!("canvas array '{name}' contains a short point"));
        }
        out.push([number(p.first(), name)?, number(p.get(1), name)?]);
    }
    Ok(out)
}

fn color(value: Option<&Value>, name: &str) -> Result<u32, String> {
    let raw = value
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("canvas element missing color field '{name}'"))?;
    Ok(raw as u32)
}

fn element_to_value(element: &CanvasElement) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("id".to_owned(), json!(element.id));
    obj.insert("kind".to_owned(), json!(element.kind_tag()));
    obj.insert("stroke".to_owned(), json!(element.style.stroke));
    match element.style.fill {
        Some(fill) => {
            obj.insert("fill".to_owned(), json!(fill));
        }
        None => {
            obj.insert("fill".to_owned(), Value::Null);
        }
    }
    obj.insert("stroke_width".to_owned(), json!(element.style.stroke_width));
    obj.insert(
        "stroke_style".to_owned(),
        json!(match element.style.stroke_style {
            StrokeStyle::Solid => "solid",
            StrokeStyle::Dashed => "dashed",
            StrokeStyle::Dotted => "dotted",
        }),
    );
    obj.insert(
        "fill_style".to_owned(),
        json!(element.style.fill_style.tag()),
    );
    obj.insert("roundness".to_owned(), json!(element.style.roundness));
    obj.insert("opacity".to_owned(), json!(element.style.opacity));
    if let Some(link) = &element.link {
        obj.insert("link".to_owned(), json!(link));
    }
    match &element.kind {
        ElementKind::Rect { x, y, w, h }
        | ElementKind::Ellipse { x, y, w, h }
        | ElementKind::Diamond { x, y, w, h } => {
            obj.insert("x".to_owned(), json!(x));
            obj.insert("y".to_owned(), json!(y));
            obj.insert("w".to_owned(), json!(w));
            obj.insert("h".to_owned(), json!(h));
        }
        ElementKind::Line { start, end } | ElementKind::Arrow { start, end } => {
            obj.insert("start".to_owned(), json!(start));
            obj.insert("end".to_owned(), json!(end));
        }
        ElementKind::Freedraw { points } => {
            obj.insert("points".to_owned(), json!(points));
        }
        ElementKind::Text {
            x,
            y,
            width,
            height,
            font_size,
            text,
        } => {
            obj.insert("x".to_owned(), json!(x));
            obj.insert("y".to_owned(), json!(y));
            obj.insert("width".to_owned(), json!(width));
            obj.insert("height".to_owned(), json!(height));
            obj.insert("font_size".to_owned(), json!(font_size));
            obj.insert("text".to_owned(), json!(text));
        }
    }
    Value::Object(obj)
}

fn element_from_value(value: &Value) -> Result<CanvasElement, String> {
    let id = value
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| "canvas element missing id".to_owned())?;
    let kind_name = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "canvas element missing kind".to_owned())?;
    let style = ElementStyle {
        stroke: color(value.get("stroke"), "stroke")?,
        fill: match value.get("fill") {
            Some(Value::Null) | None => None,
            Some(other) => Some(color(Some(other), "fill")?),
        },
        stroke_width: number(value.get("stroke_width"), "stroke_width")? as f32,
        stroke_style: match value.get("stroke_style").and_then(Value::as_str) {
            Some("dashed") => StrokeStyle::Dashed,
            Some("dotted") => StrokeStyle::Dotted,
            _ => StrokeStyle::Solid,
        },
        fill_style: value
            .get("fill_style")
            .and_then(Value::as_str)
            .map(FillStyle::from_tag)
            .unwrap_or_default(),
        roundness: value
            .get("roundness")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        opacity: value
            .get("opacity")
            .and_then(Value::as_u64)
            .unwrap_or(100)
            .min(100) as u8,
    };
    let kind = match kind_name {
        "rect" | "ellipse" | "diamond" => {
            let x = number(value.get("x"), "x")?;
            let y = number(value.get("y"), "y")?;
            let w = number(value.get("w"), "w")?;
            let h = number(value.get("h"), "h")?;
            match kind_name {
                "rect" => ElementKind::Rect { x, y, w, h },
                "ellipse" => ElementKind::Ellipse { x, y, w, h },
                _ => ElementKind::Diamond { x, y, w, h },
            }
        }
        "line" | "arrow" => {
            let start = point(value.get("start"), "start")?;
            let end = point(value.get("end"), "end")?;
            if kind_name == "line" {
                ElementKind::Line { start, end }
            } else {
                ElementKind::Arrow { start, end }
            }
        }
        "freedraw" => ElementKind::Freedraw {
            points: points(value.get("points"), "points")?,
        },
        "text" => ElementKind::Text {
            x: number(value.get("x"), "x")?,
            y: number(value.get("y"), "y")?,
            width: number(value.get("width"), "width")?,
            height: number(value.get("height"), "height")?,
            font_size: number(value.get("font_size"), "font_size")? as f32,
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        },
        other => return Err(format!("unknown canvas element kind: {other}")),
    };
    let mut element = CanvasElement::new(id, kind, style);
    element.link = value
        .get("link")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|link| !link.is_empty())
        .map(str::to_owned);
    Ok(element)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_scene() -> CanvasScene {
        let mut scene = CanvasScene::new();
        let style = ElementStyle {
            stroke: 0xff1971c2,
            fill: Some(0xffffec99),
            stroke_width: 2.5,
            stroke_style: StrokeStyle::Dashed,
            fill_style: FillStyle::CrossHatch,
            roundness: false,
            opacity: 75,
        };
        let mut first = CanvasElement::new(
            1,
            ElementKind::Rect {
                x: 10.0,
                y: 20.0,
                w: 100.0,
                h: 50.0,
            },
            style,
        );
        first.link = Some("https://example.com".to_owned());
        scene.push(first);
        scene.push(CanvasElement::new(
            2,
            ElementKind::Arrow {
                start: [0.0, 0.0],
                end: [40.0, -30.0],
            },
            style,
        ));
        scene.push(CanvasElement::new(
            3,
            ElementKind::Freedraw {
                points: vec![[1.0, 2.0], [3.0, 4.0]],
            },
            style,
        ));
        scene.push(CanvasElement::new(
            4,
            ElementKind::Text {
                x: 5.0,
                y: 6.0,
                width: 80.0,
                height: 24.0,
                font_size: 18.0,
                text: "Hello canvas".to_owned(),
            },
            style,
        ));
        scene
    }

    #[test]
    fn json_roundtrip() {
        let scene = sample_scene();
        let json = to_json(&scene);
        let parsed = from_json(&json).expect("parse serialized scene");
        assert_eq!(parsed.elements.len(), scene.elements.len());
        assert_eq!(parsed.elements[0].kind, scene.elements[0].kind);
        assert_eq!(parsed.elements[0].style.fill_style, FillStyle::CrossHatch);
        assert_eq!(
            parsed.elements[0].link.as_deref(),
            Some("https://example.com")
        );
        assert_eq!(parsed.elements[3].style.fill, scene.elements[3].style.fill);
    }

    #[test]
    fn fenced_block_roundtrip() {
        let block = to_fenced_block(&sample_scene());
        assert!(block.starts_with("```canvas\n"));
        assert!(block.ends_with("\n```"));
        let lines: Vec<String> = block
            .trim_start_matches("```canvas\n")
            .trim_end_matches("\n```")
            .lines()
            .map(str::to_owned)
            .collect();
        let parsed = from_block_lines(&lines).expect("parse fenced scene");
        assert_eq!(parsed.elements.len(), 4);
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(from_json("not json").is_err());
        assert!(from_json("{}").is_err());
        assert!(from_json("{\"version\": 9, \"elements\": []}").is_err());
        assert!(from_block_lines(&["{ bad".to_owned()]).is_err());
    }
}
