//! Box-model layout: turns the syntax tree into glyphs and rules with relative coordinates.

use rr_text::TextMeasurer;

use crate::ast::Node;
use crate::model::{MathGlyph, MathLayout, MathRule, MathStroke};

/// Inline formula layout: limits of large operators are placed to the upper-right/lower-right.
pub fn layout(tex: &str, font_size: f32, measurer: &mut dyn TextMeasurer) -> MathLayout {
    layout_with(tex, font_size, false, measurer)
}

/// Display formula layout: limits of large operators are placed above/below the symbol.
pub fn layout_display(tex: &str, font_size: f32, measurer: &mut dyn TextMeasurer) -> MathLayout {
    layout_with(tex, font_size, true, measurer)
}

fn layout_with(
    tex: &str,
    font_size: f32,
    display: bool,
    measurer: &mut dyn TextMeasurer,
) -> MathLayout {
    let tokens = crate::lexer::tokenize(tex);
    let ast = crate::parser::parse(&tokens);
    let mut context = Context {
        font_size,
        display,
        measurer,
    };
    let parts = context.layout_node(&ast);
    MathLayout {
        glyphs: parts.glyphs,
        rules: parts.rules,
        strokes: parts.strokes,
        width: parts.width,
        ascent: parts.ascent,
        descent: parts.descent,
    }
}

/// The layout result relative to the formula box baseline.
#[derive(Debug, Clone, Default)]
struct Parts {
    width: f32,
    ascent: f32,
    descent: f32,
    glyphs: Vec<MathGlyph>,
    rules: Vec<MathRule>,
    strokes: Vec<MathStroke>,
}

impl Parts {
    /// Places `other` at `(dx, dy)` relative to the current box and merges the bounding boxes.
    fn merge(&mut self, mut other: Parts, dx: f32, dy: f32) {
        for glyph in &mut other.glyphs {
            glyph.x += dx;
            glyph.baseline += dy;
        }
        for rule in &mut other.rules {
            rule.x += dx;
            rule.y += dy;
        }
        for stroke in &mut other.strokes {
            stroke.x0 += dx;
            stroke.x1 += dx;
            stroke.y0 += dy;
            stroke.y1 += dy;
        }
        self.width = self.width.max(dx + other.width);
        self.ascent = self.ascent.max(other.ascent - dy);
        self.descent = self.descent.max(other.descent + dy);
        self.glyphs.append(&mut other.glyphs);
        self.rules.append(&mut other.rules);
        self.strokes.append(&mut other.strokes);
    }

    /// Records the space above and below the baseline occupied by a manually added rule.
    fn note_rule(&mut self, y: f32, h: f32) {
        if y < 0.0 {
            self.ascent = self.ascent.max(-y);
        }
        let bottom = y + h;
        if bottom > 0.0 {
            self.descent = self.descent.max(bottom);
        }
    }
}

struct Context<'a> {
    font_size: f32,
    display: bool,
    measurer: &'a mut dyn TextMeasurer,
}

impl Context<'_> {
    fn layout_node(&mut self, node: &Node) -> Parts {
        match node {
            Node::Atom { text, italic, big } => self.layout_atom(text, *italic, *big),
            Node::Group(nodes) => {
                let mut out = Parts::default();
                for node in nodes {
                    let part = self.layout_node(node);
                    let x = out.width;
                    out.merge(part, x, 0.0);
                }
                out
            }
            Node::Frac { num, den } => self.layout_frac(num, den),
            Node::Sqrt(radicand) => self.layout_sqrt(radicand),
            Node::Script { base, sub, sup } => {
                self.layout_script(base, sub.as_deref(), sup.as_deref())
            }
            Node::Matrix { rows } => self.layout_matrix(rows),
        }
    }

    fn layout_atom(&mut self, text: &str, italic: bool, big: bool) -> Parts {
        let scale = if big {
            if self.display {
                1.5
            } else {
                1.25
            }
        } else {
            1.0
        };
        let font_size = self.font_size * scale;
        let width = self.measurer.measure_math(text, font_size, italic);
        Parts {
            width,
            ascent: font_size * 0.78,
            descent: font_size * 0.22,
            glyphs: vec![MathGlyph {
                x: 0.0,
                baseline: 0.0,
                text: text.to_owned(),
                font_size,
                italic,
            }],
            rules: Vec::new(),
            strokes: Vec::new(),
        }
    }

    fn layout_frac(&mut self, num: &Node, den: &Node) -> Parts {
        let numerator = self.layout_node(num);
        let denominator = self.layout_node(den);
        let rule_h = 1.0f32.max((self.font_size * 0.06).round());
        let gap = self.font_size * 0.14;
        let width = numerator.width.max(denominator.width);
        let num_x = (width - numerator.width) * 0.5;
        let num_dy = -(gap + numerator.descent);
        let den_x = (width - denominator.width) * 0.5;
        let den_dy = rule_h + gap + denominator.ascent;
        let mut out = Parts::default();
        out.merge(numerator, num_x, num_dy);
        out.merge(denominator, den_x, den_dy);
        out.rules.push(MathRule {
            x: 0.0,
            y: 0.0,
            w: width,
            h: rule_h,
        });
        out.note_rule(0.0, rule_h);
        out
    }

    fn layout_sqrt(&mut self, radicand: &Node) -> Parts {
        let radicand_part = self.layout_node(radicand);
        let sign = "√";
        let sign_size = self.font_size * 1.25;
        // The radical is hand-drawn to the proportions of the glyph outline: the hook and
        // the rule use strokes of the same thickness, rather than combining the font's
        // short bar with a separately drawn rectangle.
        let ink = self
            .measurer
            .measure_math_ink(sign, sign_size, false)
            .filter(|ink| {
                ink.advance > 0.0
                    && ink.left.is_finite()
                    && ink.left_y.is_finite()
                    && ink.bottom.is_finite()
                    && ink.bottom_x.is_finite()
                    && ink.top.is_finite()
                    && ink.bar_left.is_finite()
                    && ink.stroke_thickness > 0.0
            });
        let sign_width = ink
            .map(|ink| ink.advance)
            .unwrap_or_else(|| self.measurer.measure_math(sign, sign_size, false));
        let (left, left_y, bottom, bottom_x, bar_left, top, thickness) = match ink {
            Some(ink) => (
                ink.left,
                ink.left_y,
                ink.bottom,
                ink.bottom_x,
                ink.bar_left,
                ink.top,
                ink.stroke_thickness.max(1.0),
            ),
            None => (
                sign_size * 0.02,
                sign_size * 0.39,
                -sign_size * 0.04,
                sign_size * 0.34,
                sign_size * 0.59,
                sign_size * 0.92,
                1.0f32.max(self.font_size * 0.07),
            ),
        };
        // The "\" stroke joining the short hook at the left end uses a more vertical
        // angle so the hook does not look too flat.
        let bottom_x = left + (bottom_x - left) * 0.32;
        // The far-left end bends down-left a short distance to form the hook in the
        // reference style; the whole shape shifts right to avoid overflowing the formula box.
        let hook = sign_size * 0.13;
        let left = left + hook;
        let bottom_x = bottom_x + hook;
        let bar_left = bar_left + hook;
        let rad_x0 = sign_width + 2.0;
        let rad_ascent = radicand_part.ascent;
        let rad_width = radicand_part.width;
        let gap = self.font_size * 0.12;
        // Even when the radicand is especially tall, the rule must clear the content;
        // avoiding overlap with the glyphs takes priority.
        let bar_y = (-top).min(-(rad_ascent + gap));
        let join_y = bar_y + thickness * 0.5;
        // The rule starts at the end of the diagonal; the two round caps meet at the same
        // point to avoid a leftward spur at the corner.
        let rule_x = bar_left.max(0.0);
        let mut out = Parts::default();
        out.merge(radicand_part, rad_x0, 0.0);
        out.width = out.width.max(sign_width + hook);
        out.descent = out.descent.max(-bottom);
        out.strokes.push(MathStroke {
            x0: left,
            y0: -left_y,
            x1: bottom_x,
            y1: -bottom,
            thickness,
        });
        out.strokes.push(MathStroke {
            x0: bottom_x,
            y0: -bottom,
            x1: bar_left,
            y1: join_y,
            thickness,
        });
        out.strokes.push(MathStroke {
            x0: left - hook,
            y0: -left_y + hook,
            x1: left,
            y1: -left_y,
            thickness,
        });
        out.strokes.push(MathStroke {
            x0: rule_x,
            y0: join_y,
            x1: rad_x0 + rad_width,
            y1: join_y,
            thickness,
        });
        out.note_rule(bar_y, thickness);
        out
    }

    fn layout_script(&mut self, base: &Node, sub: Option<&Node>, sup: Option<&Node>) -> Parts {
        let base_part = self.layout_node(base);
        let big = matches!(base, Node::Atom { big: true, .. });
        let stack_limits = self.display && big;
        let base_width = base_part.width;
        let base_ascent = base_part.ascent;
        let base_descent = base_part.descent;

        let saved_size = self.font_size;
        self.font_size = saved_size * 0.72;
        let sub_part = sub.map(|node| self.layout_node(node));
        let sup_part = sup.map(|node| self.layout_node(node));
        self.font_size = saved_size;

        let mut out = Parts::default();
        out.merge(base_part, 0.0, 0.0);
        if let Some(superscript) = sup_part {
            let (dx, dy) = if stack_limits {
                let gap = self.font_size * 0.10;
                (
                    (base_width - superscript.width) * 0.5,
                    -(base_ascent + gap + superscript.descent),
                )
            } else {
                (base_width, -self.font_size * 0.30)
            };
            out.merge(superscript, dx, dy);
        }
        if let Some(subscript) = sub_part {
            let (dx, dy) = if stack_limits {
                let gap = self.font_size * 0.10;
                (
                    (base_width - subscript.width) * 0.5,
                    base_descent + gap + subscript.ascent,
                )
            } else {
                (base_width, self.font_size * 0.22)
            };
            out.merge(subscript, dx, dy);
        }
        out
    }

    fn layout_matrix(&mut self, rows: &[Vec<Node>]) -> Parts {
        if rows.is_empty() {
            return Parts::default();
        }
        let mut cells: Vec<Vec<Parts>> = Vec::new();
        let mut row_ascent = Vec::new();
        let mut row_descent = Vec::new();
        for row in rows {
            let mut line = Vec::new();
            let mut ascent = 0.0f32;
            let mut descent = 0.0f32;
            for node in row {
                let part = self.layout_node(node);
                ascent = ascent.max(part.ascent);
                descent = descent.max(part.descent);
                line.push(part);
            }
            cells.push(line);
            row_ascent.push(ascent);
            row_descent.push(descent);
        }
        let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
        let mut column_width = vec![0.0f32; columns];
        for row in &cells {
            for (index, part) in row.iter().enumerate() {
                column_width[index] = column_width[index].max(part.width);
            }
        }
        let column_gap = self.font_size * 0.5;
        let row_gap = self.font_size * 0.16;
        let grid_width: f32 =
            column_width.iter().sum::<f32>() + column_gap * columns.saturating_sub(1) as f32;
        let mut row_baseline = vec![0.0f32; rows.len()];
        for index in 1..rows.len() {
            row_baseline[index] =
                row_baseline[index - 1] + row_descent[index - 1] + row_gap + row_ascent[index];
        }
        let bottom = row_baseline[rows.len() - 1] + row_descent[rows.len() - 1];
        let center_y = (-row_ascent[0] + bottom) * 0.5;

        let bracket_size = self.font_size * 2.2;
        let left_width = self.measurer.measure_math("[", bracket_size, false);
        let right_width = self.measurer.measure_math("]", bracket_size, false);
        let pad = 2.0f32;
        let grid_x = left_width + pad;
        let bracket_baseline = center_y + bracket_size * 0.35;

        let mut out = Parts::default();
        for (row_index, row) in cells.iter().enumerate() {
            let mut x = grid_x;
            for (column_index, part) in row.iter().enumerate() {
                out.merge(
                    part.clone(),
                    x + (column_width[column_index] - part.width) * 0.5,
                    row_baseline[row_index],
                );
                x += column_width[column_index] + column_gap;
            }
        }
        for (text, width, x) in [
            ("[", left_width, 0.0f32),
            ("]", right_width, grid_x + grid_width + pad),
        ] {
            out.merge(
                Parts {
                    width,
                    ascent: bracket_size * 0.78,
                    descent: bracket_size * 0.22,
                    glyphs: vec![MathGlyph {
                        x: 0.0,
                        baseline: 0.0,
                        text: text.to_owned(),
                        font_size: bracket_size,
                        italic: false,
                    }],
                    rules: Vec::new(),
                    strokes: Vec::new(),
                },
                x,
                bracket_baseline,
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_text::{ApproxMeasurer, MathGlyphInk};

    #[derive(Default)]
    struct InkMeasurer;

    impl TextMeasurer for InkMeasurer {
        fn measure(&mut self, text: &str, font_size: f32, font_id: Option<rr_core::FontId>) -> f32 {
            ApproxMeasurer.measure(text, font_size, font_id)
        }

        fn measure_math(&mut self, text: &str, font_size: f32, italic: bool) -> f32 {
            ApproxMeasurer.measure_math(text, font_size, italic)
        }

        fn measure_math_ink(
            &mut self,
            text: &str,
            _font_size: f32,
            _italic: bool,
        ) -> Option<MathGlyphInk> {
            (text == "√").then_some(MathGlyphInk {
                advance: 12.0,
                right: 14.0,
                top: 18.0,
                left: 1.0,
                left_y: 7.0,
                bottom: -1.0,
                bottom_x: 7.0,
                bar_left: 11.0,
                top_thickness: 1.2,
                stroke_thickness: 1.8,
            })
        }
    }

    fn measure(tex: &str, size: f32, display: bool) -> MathLayout {
        let mut measurer = ApproxMeasurer;
        if display {
            layout_display(tex, size, &mut measurer)
        } else {
            layout(tex, size, &mut measurer)
        }
    }

    #[test]
    fn inline_power_uses_smaller_raised_glyph() {
        let result = measure("E = mc^2", 16.0, false);
        assert!(result.width > 0.0);
        let superscript = result
            .glyphs
            .iter()
            .find(|glyph| glyph.text == "2")
            .expect("superscript glyph");
        assert!(superscript.font_size < 16.0);
        assert!(superscript.baseline < 0.0);
    }

    #[test]
    fn fraction_emits_rule_and_two_rows() {
        let result = measure("\\frac{a+b}{c+d}", 16.0, true);
        assert_eq!(result.rules.len(), 1);
        let numerator = result.glyphs.iter().position(|g| g.text == "a").unwrap();
        let denominator = result.glyphs.iter().position(|g| g.text == "c").unwrap();
        assert!(result.glyphs[numerator].baseline < result.glyphs[denominator].baseline);
        assert!(result.ascent > 0.0 && result.descent > 0.0);
    }

    #[test]
    fn sqrt_emits_overbar() {
        let result = measure("\\sqrt{x^2+y^2}", 16.0, true);
        assert_eq!(result.strokes.len(), 4);
        assert!(result.rules.is_empty());
        assert!(result.glyphs.iter().all(|glyph| glyph.text != "√"));
    }

    #[test]
    fn sqrt_is_drawn_with_uniform_strokes() {
        let result = layout("\\sqrt{x^2+y^2}", 16.0, &mut InkMeasurer);
        let bar = &result.strokes[3];
        assert!(
            result
                .strokes
                .iter()
                .all(|stroke| (stroke.thickness - bar.thickness).abs() < 0.01),
            "Hook and bar should have exactly the same thickness: {:?}",
            result.strokes
        );
        let ascending = &result.strokes[1];
        assert!(
            (ascending.x1 - bar.x0).abs() < 0.01 && (ascending.y1 - bar.y0).abs() < 0.01,
            "The end of the ascending stroke should meet the center of the bar: {ascending:?} / {bar:?}"
        );
        let hook = &result.strokes[2];
        let left_tip = &result.strokes[0];
        assert!(
            (hook.x1 - left_tip.x0).abs() < 0.01
                && (hook.y1 - left_tip.y0).abs() < 0.01
                && hook.x0 < hook.x1
                && hook.y0 > hook.y1,
            "The leftmost tip should bend slightly down and to the left: {hook:?} / {left_tip:?}"
        );
        assert!(
            bar.x0 <= ascending.x1 && bar.x1 >= result.width - 0.01,
            "The bar should start at the junction and cover the radicand: {bar:?}"
        );
        let slope = (left_tip.x1 - left_tip.x0) / (left_tip.y1 - left_tip.y0);
        assert!(
            slope.abs() < 0.35,
            "The diagonal joined to the short hook should be nearly vertical: {left_tip:?}"
        );
    }

    #[test]
    fn display_sum_limits_are_stacked() {
        let inline = measure("\\sum_{i=1}^{n}", 16.0, false);
        let display = measure("\\sum_{i=1}^{n}", 16.0, true);
        let inline_n = inline.glyphs.iter().find(|g| g.text == "n").unwrap();
        let display_n = display.glyphs.iter().find(|g| g.text == "n").unwrap();
        assert!(inline_n.x > 0.0);
        assert!(display_n.x < inline_n.x);
        assert!(display.descent > inline.descent);
    }

    #[test]
    fn matrix_has_brackets_and_four_cells() {
        let result = measure("\\begin{bmatrix}1 & 2 \\\\ 3 & 4\\end{bmatrix}", 16.0, true);
        assert!(result.glyphs.iter().any(|g| g.text == "["));
        assert!(result.glyphs.iter().any(|g| g.text == "]"));
        for digit in ["1", "2", "3", "4"] {
            assert!(result.glyphs.iter().any(|g| g.text == digit));
        }
    }

    #[test]
    fn greek_letters_are_mapped() {
        let result = measure("\\alpha + \\beta = \\gamma", 16.0, true);
        for glyph in ["α", "β", "γ"] {
            assert!(result.glyphs.iter().any(|g| g.text == glyph));
        }
    }
}
