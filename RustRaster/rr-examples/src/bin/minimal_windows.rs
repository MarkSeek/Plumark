//! Minimal Windows example: runs the full pipeline winit → Frame → rasterization → softbuffer,
//! and demonstrates text, button, and the shared text-input widget.

use rr_core::{RectI, WidgetId};
use rr_frame::{scale_commands, Frame};
use rr_input::{Event, FocusState, KeyModifiers};
use rr_shell::{run, App, TextMeasurer, WindowConfig};
use rr_style::Theme;
use rr_widget::{
    button, draw_text_input, handle_text_key, hit_text_input, label, TextInput, TextInputMode,
    TextInputStyle, WidgetCtx,
};

const INPUT_RECT: RectI = RectI::new(48, 168, 320, 44);

struct DemoApp {
    button_id: WidgetId,
    input_id: WidgetId,
    pointer: (i32, i32),
    clicked: Option<WidgetId>,
    clicks: u32,
    input: TextInput,
    modifiers: KeyModifiers,
}

impl App for DemoApp {
    fn draw(
        &self,
        frame: &mut Frame,
        scratch: &mut Frame,
        focus: &FocusState,
        measurer: &mut dyn TextMeasurer,
        dpi_scale: f32,
    ) {
        scratch.begin();
        let theme = Theme::dark();
        scratch.rect(RectI::new(0, 0, 4000, 4000), theme.tokens.background);
        let mut style = TextInputStyle::from_theme(
            &theme,
            theme.tokens.font_size,
            44,
            TextInputMode::SingleLine,
        );
        style.placeholder = Some("Type here…".to_owned());
        draw_text_input(
            scratch,
            &self.input,
            self.input_id,
            INPUT_RECT,
            &style,
            focus.is_focused(self.input_id),
            measurer,
        );
        let mut ctx = WidgetCtx {
            frame: scratch,
            pointer: self.pointer,
            focus,
            clicked: self.clicked,
        };
        label(
            &mut ctx,
            RectI::new(48, 36, 400, 34),
            "RustRaster — Windows",
            24.0,
            theme.tokens.text,
        );
        button(
            &mut ctx,
            self.button_id,
            RectI::new(48, 96, 260, 48),
            "Click me",
            &theme,
        );
        label(
            &mut ctx,
            RectI::new(48, 232, 400, 30),
            &format!("clicks: {}", self.clicks),
            16.0,
            theme.tokens.text_muted,
        );
        label(
            &mut ctx,
            RectI::new(48, 266, 520, 30),
            "Click the input field to place the caret, drag to select",
            16.0,
            rr_core::Color::rgb(150, 190, 235),
        );
        frame
            .commands
            .extend(scale_commands(&scratch.commands, dpi_scale));
        for region in scratch.hits.regions() {
            frame.hits.push(region.clone());
        }
        frame.ime_cursor = scratch.ime_cursor;
    }

    fn event(
        &mut self,
        event: Event,
        focus: &mut FocusState,
        hit: Option<WidgetId>,
        _measurer: &mut dyn TextMeasurer,
    ) -> bool {
        let style = TextInputStyle::from_theme(&Theme::dark(), 16.0, 44, TextInputMode::SingleLine);
        match event {
            Event::PointerMove { x, y } => self.pointer = (x, y),
            Event::PointerDown { x, y, .. } => {
                self.clicked = hit;
                if hit == Some(self.button_id) {
                    self.clicks += 1;
                } else if hit == Some(self.input_id) {
                    let offset = hit_text_input(&self.input, &style, INPUT_RECT, (x, y));
                    self.input.set_cursor(offset, self.modifiers.shift);
                }
            }
            Event::PointerUp { .. } => self.clicked = None,
            Event::ModifiersChanged { modifiers } => self.modifiers = modifiers,
            Event::KeyDown { key, text } => {
                if focus.is_focused(self.input_id) {
                    handle_text_key(
                        &mut self.input,
                        &key,
                        text.as_deref(),
                        self.modifiers,
                        false,
                    );
                }
            }
            Event::ImePreedit { text, .. } => {
                if focus.is_focused(self.input_id) {
                    self.input.set_preedit(text);
                }
            }
            Event::ImeCommit { text } => {
                if focus.is_focused(self.input_id) {
                    self.input.commit_preedit(&text);
                }
            }
            Event::ImeDisabled => self.input.clear_preedit(),
            Event::Resized { .. }
            | Event::Wheel { .. }
            | Event::KeyUp { .. }
            | Event::ImeEnabled => {}
        }
        true
    }
}

fn main() -> rr_core::Result<()> {
    let config = WindowConfig {
        title: "RustRaster — minimal windows".to_owned(),
        width: 800,
        height: 520,
        decorations: true,
        ..WindowConfig::default()
    };
    run(
        config,
        DemoApp {
            button_id: WidgetId::new(1),
            input_id: WidgetId::new(2),
            pointer: (0, 0),
            clicked: None,
            clicks: 0,
            input: TextInput::default(),
            modifiers: KeyModifiers::default(),
        },
    )
}
