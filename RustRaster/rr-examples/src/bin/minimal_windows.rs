//! Minimal Windows example: runs the full pipeline winit → Frame → rasterization → softbuffer,
//! and demonstrates text, button, and text-input widgets.

use rr_core::{Color, RectI, WidgetId};
use rr_frame::{scale_commands, Frame};
use rr_input::{Event, FocusState};
use rr_shell::{run, App, TextMeasurer, WindowConfig};
use rr_style::Theme;
use rr_widget::{button, label, text_input, WidgetCtx};

struct DemoApp {
    button_id: WidgetId,
    input_id: WidgetId,
    pointer: (i32, i32),
    clicked: Option<WidgetId>,
    clicks: u32,
    value: String,
    preedit: String,
}

impl App for DemoApp {
    fn draw(
        &self,
        frame: &mut Frame,
        scratch: &mut Frame,
        focus: &FocusState,
        _measurer: &mut dyn TextMeasurer,
        dpi_scale: f32,
    ) {
        scratch.begin();
        let theme = Theme::dark();
        scratch.rect(RectI::new(0, 0, 4000, 4000), theme.tokens.background);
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
        let display = format!("{}{}", self.value, self.preedit);
        text_input(
            &mut ctx,
            self.input_id,
            RectI::new(48, 168, 320, 44),
            &display,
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
            "Click the input field to see the focus caret",
            16.0,
            Color::rgb(150, 190, 235),
        );
        frame
            .commands
            .extend(scale_commands(&scratch.commands, dpi_scale));
        for region in scratch.hits.regions() {
            frame.hits.push(region.clone());
        }
    }

    fn event(
        &mut self,
        event: Event,
        focus: &mut FocusState,
        hit: Option<WidgetId>,
        _measurer: &mut dyn TextMeasurer,
    ) -> bool {
        match event {
            Event::PointerMove { x, y } => self.pointer = (x, y),
            Event::PointerDown { .. } => {
                self.clicked = hit;
                if hit == Some(self.button_id) {
                    self.clicks += 1;
                }
            }
            Event::PointerUp { .. } => self.clicked = None,
            Event::KeyDown { key, text } => {
                if focus.is_focused(self.input_id) {
                    if key == "Backspace" {
                        self.value.pop();
                    } else if let Some(text) = text {
                        self.value.push_str(&text);
                    }
                }
            }
            Event::ImePreedit { text, .. } => {
                if focus.is_focused(self.input_id) {
                    self.preedit = text;
                }
            }
            Event::ImeCommit { text } => {
                if focus.is_focused(self.input_id) {
                    self.value.push_str(&text);
                    self.preedit.clear();
                }
            }
            Event::ImeDisabled => self.preedit.clear(),
            Event::Resized { .. }
            | Event::Wheel { .. }
            | Event::ModifiersChanged { .. }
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
            value: String::new(),
            preedit: String::new(),
        },
    )
}
