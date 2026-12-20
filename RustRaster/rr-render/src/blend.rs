//! Integer alpha-over blending.

use rr_core::Color;

/// Blend a semi-transparent `src` onto an opaque `dst`, returning an opaque XRGB value.
pub fn over_u32(dst: u32, src: Color) -> u32 {
    let dst = Color::from_xrgb_u32(dst);
    let alpha = src.a as u16;
    let inverse = 255 - alpha;
    Color::rgb(
        ((src.r as u16 * alpha + dst.r as u16 * inverse) / 255) as u8,
        ((src.g as u16 * alpha + dst.g as u16 * inverse) / 255) as u8,
        ((src.b as u16 * alpha + dst.b as u16 * inverse) / 255) as u8,
    )
    .to_xrgb_u32()
}

/// Color-based version of opaque canvas blending.
pub fn over(dst: Color, src: Color) -> Color {
    Color::from_xrgb_u32(over_u32(dst.to_xrgb_u32(), src))
}

#[cfg(test)]
mod tests {
    use super::over_u32;
    use rr_core::Color;

    #[test]
    fn opaque_source_replaces_destination() {
        let result = over_u32(Color::WHITE.to_xrgb_u32(), Color::BLACK);
        assert_eq!(result, Color::BLACK.to_xrgb_u32());
    }

    #[test]
    fn transparent_source_keeps_destination() {
        let result = over_u32(Color::BLACK.to_xrgb_u32(), Color::TRANSPARENT);
        assert_eq!(result, Color::BLACK.to_xrgb_u32());
    }
}
