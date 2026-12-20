//! Default themes.

use crate::tokens::ThemeTokens;
use rr_core::Color;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub tokens: ThemeTokens,
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            tokens: ThemeTokens {
                background: Color::rgb(28, 30, 36),
                surface: Color::rgb(44, 48, 58),
                surface_hovered: Color::rgb(58, 64, 76),
                border: Color::rgb(78, 84, 96),
                text: Color::WHITE,
                text_muted: Color::rgb(180, 186, 198),
                accent: Color::rgb(72, 136, 220),
                font_size: 16.0,
                padding: 10.0,
                radius: 8,
            },
        }
    }

    pub fn light() -> Self {
        Self {
            tokens: ThemeTokens {
                background: Color::rgb(246, 247, 250),
                surface: Color::rgb(232, 235, 240),
                surface_hovered: Color::rgb(220, 224, 232),
                border: Color::rgb(190, 196, 206),
                text: Color::rgb(28, 30, 36),
                text_muted: Color::rgb(92, 98, 110),
                accent: Color::rgb(48, 112, 200),
                font_size: 16.0,
                padding: 10.0,
                radius: 8,
            },
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}
