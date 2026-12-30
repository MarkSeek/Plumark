//! Windows event loop, event dispatch, and dirty-flag redraw scheduling.

use rr_core::{Result, RrError, WidgetId};
use rr_font::FontManager;
use rr_frame::{render_commands, Frame};
use rr_image::decode;
use rr_input::{hit_test, CursorKind, Event, FocusState, KeyModifiers, PointerButton};
use rr_platform::{DpiScale, WindowsSurface};
use rr_render::Rasterizer;
pub use rr_text::{ApproxMeasurer, TextMeasurer};
use rr_text::{GlyphAtlas, ShaperCache, ShaperMeasurer};
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::Key,
    keyboard::ModifiersState,
    window::{CursorIcon, Icon, ResizeDirection, Window, WindowId},
};

/// Window configuration; width and height are in logical pixels. At runtime they are converted to physical dimensions based on the screen DPI and constrained to the screen.
#[derive(Debug, Clone)]
pub struct WindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// Whether to use the system title bar and borders. Apps with a custom-drawn title bar should set this to `false`.
    pub decorations: bool,
    /// Last window frame position (in physical pixels); `None` lets the system decide.
    pub position: Option<(i32, i32)>,
    /// Whether to restore the maximized state on startup.
    pub maximized: bool,
    /// PNG-encoded RGBA icon for the window title bar and taskbar; `None` keeps the system default.
    pub icon: Option<Vec<u8>>,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "RustRaster".to_owned(),
            width: 960,
            height: 640,
            decorations: true,
            position: None,
            maximized: false,
            icon: None,
        }
    }
}

/// Current window geometry: size is in logical pixels, position is in physical pixels of the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
}

/// Native window operation requested by the app for the shell to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    /// Drag the window while the left button is held, usually requested immediately on a title-bar press.
    Drag,
    Minimize,
    ToggleMaximize,
    Close,
    /// Resize the window by dragging its edge while the left button is held.
    Resize(ResizeEdge),
}

/// Window edge that can be dragged to resize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeEdge {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl From<ResizeEdge> for ResizeDirection {
    fn from(edge: ResizeEdge) -> Self {
        match edge {
            ResizeEdge::Top => Self::North,
            ResizeEdge::Bottom => Self::South,
            ResizeEdge::Left => Self::West,
            ResizeEdge::Right => Self::East,
            ResizeEdge::TopLeft => Self::NorthWest,
            ResizeEdge::TopRight => Self::NorthEast,
            ResizeEdge::BottomLeft => Self::SouthWest,
            ResizeEdge::BottomRight => Self::SouthEast,
        }
    }
}

/// User event used by background tasks to request a redraw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserEvent {
    Redraw,
}

/// Allows background tasks to safely request the next redraw without holding a direct window reference.
#[derive(Clone)]
pub struct RedrawHandle {
    proxy: EventLoopProxy<UserEvent>,
}

impl RedrawHandle {
    fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self { proxy }
    }

    /// Wake the event loop and request a redraw; silently ignored if the event loop has already exited.
    pub fn request_redraw(&self) {
        let _ = self.proxy.send_event(UserEvent::Redraw);
    }
}

/// App contract: read-only state during drawing, mutable state during events.
pub trait App {
    /// Read-only state during drawing; `scratch` is a scratch buffer reused across frames, and `dpi_scale` is the ratio from logical to physical pixels.
    fn draw(
        &self,
        frame: &mut Frame,
        scratch: &mut Frame,
        focus: &FocusState,
        measurer: &mut dyn TextMeasurer,
        dpi_scale: f32,
    );
    /// Mutable state during events; `hit` comes from the hit regions registered in the previous frame.
    ///
    /// Return whether this event changed visual state requiring a redraw; hover changes that only alter the cursor shape may return false,
    /// but apps that draw a hover background should return true when the hit item changes.
    fn event(
        &mut self,
        _event: Event,
        _focus: &mut FocusState,
        _hit: Option<WidgetId>,
        _measurer: &mut dyn TextMeasurer,
    ) -> bool {
        false
    }
    /// The mouse cursor shape desired by the app; the shell syncs it to the window after each event.
    fn cursor(&self) -> CursorKind {
        CursorKind::Default
    }

    /// Take the window operation produced by one event; returns `None` if there is none.
    fn take_window_action(&mut self) -> Option<WindowAction> {
        None
    }

    /// Notify the app when the window's maximized state changes, so a custom title bar can toggle the restore icon.
    fn set_window_maximized(&mut self, _maximized: bool) {}

    /// Notify the app when the window size or position changes, so it can persist them and restore them on the next startup.
    fn set_window_geometry(&mut self, _geometry: WindowGeometry) {}

    /// The next wake-up time for the app's internal tasks; `None` means no timed wake-up is currently needed.
    fn next_deadline(&self) -> Option<Instant> {
        None
    }

    /// Run internal tasks when `next_deadline` is reached; returns whether a redraw is needed.
    fn tick(&mut self, _now: Instant) -> bool {
        false
    }

    /// Last chance to flush to disk before the event loop exits, used to flush delayed tasks that are not yet due.
    fn flush(&mut self) {}
}

/// Runtime that holds the window, engine resources, and app state.
pub struct Runner<A> {
    config: WindowConfig,
    app: A,
    window: Option<Arc<Window>>,
    surface: Option<WindowsSurface>,
    scale: DpiScale,
    frame: Frame,
    scratch: Frame,
    fonts: FontManager,
    shaper: ShaperCache,
    atlas: GlyphAtlas,
    atlas_scale: f32,
    focus: FocusState,
    pointer: (i32, i32),
    modifiers: KeyModifiers,
    cursor: CursorKind,
    fitted: bool,
}

impl<A> Runner<A>
where
    A: App,
{
    pub fn new(config: WindowConfig, app: A) -> Result<Self> {
        Ok(Self {
            config,
            app,
            window: None,
            surface: None,
            scale: DpiScale::default(),
            frame: Frame::new(),
            scratch: Frame::new(),
            fonts: FontManager::new()?,
            shaper: ShaperCache::new(),
            atlas: GlyphAtlas::new(),
            atlas_scale: 0.0,
            focus: FocusState::default(),
            pointer: (0, 0),
            modifiers: KeyModifiers::default(),
            cursor: CursorKind::Default,
            fitted: false,
        })
    }

    pub fn run(self) -> Result<()> {
        self.run_with_setup(|_| {})
    }

    /// Hand the redraw handle to the app before the event loop starts, for background tasks to use when they finish.
    pub fn run_with_setup<F>(self, setup: F) -> Result<()>
    where
        F: FnOnce(RedrawHandle),
    {
        let event_loop = EventLoop::<UserEvent>::with_user_event()
            .build()
            .map_err(|error| RrError::Platform(format!("Failed to create event loop: {error}")))?;
        setup(RedrawHandle::new(event_loop.create_proxy()));
        let mut handler = RunnerApp { runner: self };
        event_loop
            .run_app(&mut handler)
            .map_err(|error| RrError::Platform(format!("Event loop exited abnormally: {error}")))
    }

    pub fn scale(&self) -> DpiScale {
        self.scale
    }

    /// Position the IME candidate box at the currently focused widget.
    fn update_ime_area(&self) {
        // Prefer the precise anchor written by the app when drawing the cursor; if there is no cursor (e.g. focus is on a button), fall back to the focused widget.
        let rect = self.frame.ime_cursor.or_else(|| {
            let id = self.focus.focused()?;
            self.frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == id)
                .map(|region| region.rect)
        });
        let Some(rect) = rect else {
            return;
        };
        let Some(window) = &self.window else {
            return;
        };
        window.set_ime_cursor_area(
            PhysicalPosition::new(
                self.scale.to_physical(rect.x.max(0) as f32).max(0) as u32,
                self.scale.to_physical(rect.bottom().max(0) as f32).max(0) as u32,
            ),
            PhysicalSize::new(1, 1),
        );
    }

    fn redraw(&mut self) {
        let scale = self.scale.scale();
        if (self.atlas_scale - scale).abs() > f32::EPSILON {
            self.atlas.set_dpi_scale(scale);
            self.atlas_scale = scale;
        }
        self.frame.begin();
        let mut measurer = ShaperMeasurer::new(&self.fonts, &mut self.shaper);
        self.app.draw(
            &mut self.frame,
            &mut self.scratch,
            &self.focus,
            &mut measurer,
            scale,
        );
        self.update_ime_area();
        let commands = &self.frame.commands;
        let fonts = &self.fonts;
        let shaper = &mut self.shaper;
        let atlas = &mut self.atlas;
        if let Some(surface) = self.surface.as_mut() {
            if let Err(error) = surface.draw(|pixels| {
                let target = pixels.as_target();
                let mut rasterizer = Rasterizer::new(target);
                if let Err(error) = render_commands(&mut rasterizer, commands, fonts, shaper, atlas)
                {
                    eprintln!("Failed to render commands: {error}");
                }
            }) {
                eprintln!("Failed to present frame buffer: {error}");
            }
        }
    }

    /// Dispatch an event and return the visual state change reported by the app; the shell uses this to decide whether to request a redraw.
    fn dispatch(&mut self, event: Event) -> bool {
        let hit = match &event {
            Event::PointerDown { x, y, .. }
            | Event::PointerMove { x, y }
            | Event::PointerUp { x, y, .. } => hit_test(&self.frame.hits, *x, *y),
            _ => None,
        };
        if matches!(event, Event::PointerDown { .. }) {
            if let Some(id) = hit {
                self.focus.focus(id);
                self.update_ime_area();
            }
        }
        let mut measurer = ShaperMeasurer::new(&self.fonts, &mut self.shaper);
        let changed = self.app.event(event, &mut self.focus, hit, &mut measurer);
        self.sync_cursor();
        changed
    }

    fn sync_cursor(&mut self) {
        let kind = self.app.cursor();
        self.set_cursor_kind(kind);
    }

    fn set_cursor_kind(&mut self, kind: CursorKind) {
        if kind == self.cursor {
            return;
        }
        self.cursor = kind;
        let icon = match kind {
            CursorKind::Default => CursorIcon::Default,
            CursorKind::EwResize => CursorIcon::EwResize,
            CursorKind::NsResize => CursorIcon::NsResize,
            CursorKind::NwseResize => CursorIcon::NwseResize,
            CursorKind::NeswResize => CursorIcon::NeswResize,
            CursorKind::Text => CursorIcon::Text,
            CursorKind::Grabbing => CursorIcon::Grabbing,
        };
        if let Some(window) = &self.window {
            window.set_cursor(icon);
        }
    }

    /// Perform the window operation requested by the app after event dispatch; dragging must be initiated synchronously within the press event.
    fn perform_window_action(&self, action: WindowAction, event_loop: &ActiveEventLoop) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        match action {
            WindowAction::Drag => {
                let _ = window.drag_window();
            }
            WindowAction::Minimize => window.set_minimized(true),
            WindowAction::ToggleMaximize => window.set_maximized(!window.is_maximized()),
            WindowAction::Close => event_loop.exit(),
            WindowAction::Resize(edge) => {
                let _ = window.drag_resize_window(edge.into());
            }
        }
    }

    /// Sync the current window geometry to the app; a zero-sized window while minimized is not persisted.
    fn report_window_geometry(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        // When minimized, Windows may report a frame position like -32000, which must not be written to the config.
        if window.is_minimized().unwrap_or(false) {
            return;
        }
        let inner = window.inner_size();
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let scale = self.scale.scale();
        let geometry = WindowGeometry {
            width: ((inner.width as f32 / scale).round() as u32).max(1),
            height: ((inner.height as f32 / scale).round() as u32).max(1),
            position: window.outer_position().ok().map(|point| (point.x, point.y)),
            maximized: window.is_maximized(),
        };
        self.app.set_window_geometry(geometry);
    }
}

/// Scale the window down proportionally to the current monitor's logical size to avoid exceeding the screen at high DPI.
fn fit_window_to_monitor(window: &Window, config: &WindowConfig) {
    // A hidden window has not finished maximizing, so is_maximized() is unreliable here; use the config instead.
    if config.maximized {
        return;
    }
    let Some(monitor) = window.current_monitor() else {
        return;
    };
    let scale = monitor.scale_factor().max(0.25);
    let monitor_width = monitor.size().width as f64 / scale;
    let monitor_height = monitor.size().height as f64 / scale;
    let max_width = (monitor_width - 48.0).max(320.0);
    let max_height = (monitor_height - 96.0).max(240.0);
    let target_width = config.width as f64;
    let target_height = config.height as f64;
    let fit = (max_width / target_width)
        .min(max_height / target_height)
        .min(1.0);
    if fit < 1.0 {
        let _ =
            window.request_inner_size(LogicalSize::new(target_width * fit, target_height * fit));
    }
}

struct RunnerApp<A> {
    runner: Runner<A>,
}

impl<A> ApplicationHandler<UserEvent> for RunnerApp<A>
where
    A: App,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.runner.window.is_some() {
            return;
        }
        let config = &self.runner.config;
        // Create the window hidden: do not show it until the first frame is ready, to avoid a white flash on startup.
        let mut attributes = Window::default_attributes()
            .with_title(config.title.clone())
            .with_inner_size(LogicalSize::new(config.width as f64, config.height as f64))
            .with_decorations(config.decorations)
            .with_visible(false);
        if let Some((x, y)) = config.position {
            attributes = attributes.with_position(PhysicalPosition::new(x, y));
        }
        let maximized = config.maximized;
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                eprintln!("Failed to create window: {error}");
                event_loop.exit();
                return;
            }
        };
        if let Some(bytes) = &config.icon {
            if let Ok(image) = decode(bytes) {
                if let Ok(icon) = Icon::from_rgba(image.to_rgba(), image.width, image.height) {
                    window.set_window_icon(Some(icon));
                }
            }
        }
        // Complete the size adjustment first so later Resized events do not shrink it again.
        fit_window_to_monitor(&window, config);
        self.runner.fitted = true;
        let scale = DpiScale::new(window.scale_factor() as f32);
        window.set_ime_allowed(true);
        match WindowsSurface::new(window.clone()) {
            Ok(mut surface) => {
                let (width, height) = surface.size();
                if let Err(error) = surface.resize(width, height) {
                    eprintln!("Failed to initialize surface size: {error}");
                    event_loop.exit();
                    return;
                }
                self.runner.scale = scale;
                self.runner.window = Some(window.clone());
                self.runner.surface = Some(surface);
                // Draw the first frame synchronously before returning to the event loop, then show the window; what the user sees is the app window itself.
                self.runner.redraw();
                window.set_visible(true);
                // Maximize after showing: winit's set_maximized calls ShowWindow then SW_HIDE, so calling it earlier causes a flash.
                if maximized {
                    window.set_maximized(true);
                }
                window.request_redraw();
            }
            Err(error) => {
                eprintln!("Failed to initialize surface: {error}");
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Redraw => {
                // Background workers only post a wake-up; drain completed tasks into app
                // state before the resulting RedrawRequested draws the next frame.
                self.runner.app.tick(Instant::now());
                if let Some(window) = &self.runner.window {
                    window.request_redraw();
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if self
            .runner
            .app
            .next_deadline()
            .is_some_and(|deadline| now >= deadline)
            && self.runner.app.tick(now)
        {
            if let Some(window) = &self.runner.window {
                window.request_redraw();
            }
        }
        match self.runner.app.next_deadline() {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.runner.app.flush();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::Resized(size) => {
                // When minimized, winit reports a zero size; do not reflow layout or overwrite window geometry in that case.
                if size.width == 0 || size.height == 0 {
                    return;
                }
                if !self.runner.fitted {
                    self.runner.fitted = true;
                    if let Some(window) = &self.runner.window {
                        fit_window_to_monitor(window, &self.runner.config);
                    }
                }
                let physical_width = size.width.max(1);
                let physical_height = size.height.max(1);
                if let Some(surface) = self.runner.surface.as_mut() {
                    if let Err(error) = surface.resize(physical_width, physical_height) {
                        eprintln!("Failed to resize surface: {error}");
                    }
                }
                self.runner.atlas.clear();
                let scale = self.runner.scale.scale();
                let width = ((physical_width as f32 / scale).round() as u32).max(1);
                let height = ((physical_height as f32 / scale).round() as u32).max(1);
                self.runner.dispatch(Event::Resized { width, height });
                self.runner.report_window_geometry();
                if let Some(window) = &self.runner.window {
                    self.runner.app.set_window_maximized(window.is_maximized());
                    window.request_redraw();
                }
            }
            WindowEvent::Moved(_) => self.runner.report_window_geometry(),
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::CursorMoved { position, .. } => {
                // winit returns physical pixels; the app and hit regions use logical pixels throughout.
                let scale = self.runner.scale;
                let (x, y) = (
                    scale.to_logical(position.x as i32) as i32,
                    scale.to_logical(position.y as i32) as i32,
                );
                self.runner.pointer = (x, y);
                // The app decides whether the move produced a pixel change: return true when a redraw is needed, e.g. dragging or a hover background;
                // do not request a full-frame redraw when only the hit item and cursor shape change.
                let changed = self.runner.dispatch(Event::PointerMove { x, y });
                if changed {
                    if let Some(window) = &self.runner.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.runner.set_cursor_kind(CursorKind::Default);
                let changed = self.runner.dispatch(Event::PointerMove { x: 0, y: 0 });
                if changed {
                    if let Some(window) = &self.runner.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (x, y) = self.runner.pointer;
                let button = match button {
                    MouseButton::Left => PointerButton::Left,
                    MouseButton::Right => PointerButton::Right,
                    MouseButton::Middle => PointerButton::Middle,
                    _ => PointerButton::Left,
                };
                let event = match state {
                    ElementState::Pressed => Event::PointerDown { x, y, button },
                    ElementState::Released => Event::PointerUp { x, y, button },
                };
                self.runner.dispatch(event);
                if let Some(action) = self.runner.app.take_window_action() {
                    self.runner.perform_window_action(action, event_loop);
                }
                if let Some(window) = &self.runner.window {
                    window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let delta = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(position) => position.y as f32,
                };
                self.runner.dispatch(Event::Wheel { x: 0, y: 0, delta });
                if let Some(window) = &self.runner.window {
                    window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(state) => {
                self.runner.modifiers = key_modifiers(state.state());
                self.runner.dispatch(Event::ModifiersChanged {
                    modifiers: self.runner.modifiers,
                });
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let key = match &event.logical_key {
                    Key::Character(text) => text.to_string(),
                    Key::Named(named) => format!("{named:?}"),
                    Key::Unidentified(_) | Key::Dead(_) => String::new(),
                };
                let text = event.text.as_deref().map(str::to_owned);
                let event = match event.state {
                    ElementState::Pressed => Event::KeyDown { key, text },
                    ElementState::Released => Event::KeyUp { key, text },
                };
                self.runner.dispatch(event);
                if let Some(window) = &self.runner.window {
                    window.request_redraw();
                }
            }
            WindowEvent::Ime(ime) => {
                let event = match ime {
                    Ime::Enabled => Event::ImeEnabled,
                    Ime::Disabled => Event::ImeDisabled,
                    Ime::Preedit(text, cursor) => Event::ImePreedit { text, cursor },
                    Ime::Commit(text) => Event::ImeCommit { text },
                };
                self.runner.dispatch(event);
                if let Some(window) = &self.runner.window {
                    window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.runner.redraw(),
            _ => {}
        }
    }
}

fn key_modifiers(state: ModifiersState) -> KeyModifiers {
    KeyModifiers {
        shift: state.contains(ModifiersState::SHIFT),
        control: state.contains(ModifiersState::CONTROL),
        alt: state.contains(ModifiersState::ALT),
        meta: state.contains(ModifiersState::SUPER),
    }
}

/// Convenience entry point: create the runtime and enter the event loop.
pub fn run<A>(config: WindowConfig, app: A) -> Result<()>
where
    A: App,
{
    Runner::new(config, app)?.run()
}

/// Same as `run`, but provides a redraw handle usable across threads before the event loop starts.
pub fn run_with_setup<A, F>(config: WindowConfig, app: A, setup: F) -> Result<()>
where
    A: App,
    F: FnOnce(RedrawHandle),
{
    Runner::new(config, app)?.run_with_setup(setup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_core::{Color, RectI};
    use rr_frame::{scale_commands, DrawCommand, HitRegion};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    struct CounterApp {
        id: WidgetId,
        count: Arc<AtomicU32>,
    }

    impl App for CounterApp {
        fn draw(
            &self,
            _frame: &mut Frame,
            _scratch: &mut Frame,
            _focus: &FocusState,
            _measurer: &mut dyn TextMeasurer,
            _dpi_scale: f32,
        ) {
        }

        fn event(
            &mut self,
            event: Event,
            _focus: &mut FocusState,
            hit: Option<WidgetId>,
            _measurer: &mut dyn TextMeasurer,
        ) -> bool {
            if matches!(event, Event::PointerDown { .. }) && hit == Some(self.id) {
                self.count.fetch_add(1, Ordering::SeqCst);
                return true;
            }
            false
        }
    }

    #[test]
    fn pointer_down_routes_hit_to_app() {
        let id = WidgetId::new(9);
        let count = Arc::new(AtomicU32::new(0));
        let Ok(mut runner) = Runner::new(
            WindowConfig::default(),
            CounterApp {
                id,
                count: count.clone(),
            },
        ) else {
            return;
        };
        runner.frame.hits.push(HitRegion {
            id,
            rect: RectI::new(48, 96, 260, 48),
            layer: 0,
        });
        runner.dispatch(Event::PointerDown {
            x: 178,
            y: 120,
            button: PointerButton::Left,
        });
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn pointer_move_without_visual_change_reports_no_redraw() {
        let id = WidgetId::new(11);
        let count = Arc::new(AtomicU32::new(0));
        let Ok(mut runner) = Runner::new(
            WindowConfig::default(),
            CounterApp {
                id,
                count: count.clone(),
            },
        ) else {
            return;
        };
        runner.frame.hits.push(HitRegion {
            id,
            rect: RectI::new(10, 30, 20, 20),
            layer: 0,
        });
        assert!(!runner.dispatch(Event::PointerMove { x: 20, y: 40 }));
        assert!(runner.dispatch(Event::PointerDown {
            x: 20,
            y: 40,
            button: PointerButton::Left,
        }));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn scales_commands_to_physical_pixels() {
        let commands = vec![
            DrawCommand::FillRect {
                rect: RectI::new(10, 20, 30, 40),
                color: Color::WHITE,
            },
            DrawCommand::Text {
                x: 8,
                baseline_y: 16,
                text: "hi".to_owned(),
                font_size: 13.0,
                color: Color::WHITE,
                font_id: None,
                weight: 0,
                italic: false,
                math: false,
            },
        ];
        let scaled = scale_commands(&commands, 2.0);
        match &scaled[0] {
            DrawCommand::FillRect { rect, .. } => {
                assert_eq!(*rect, RectI::new(20, 40, 60, 80));
            }
            _ => panic!("expected fill rect"),
        }
        match &scaled[1] {
            DrawCommand::Text {
                x,
                baseline_y,
                font_size,
                ..
            } => {
                assert_eq!(*x, 16);
                assert_eq!(*baseline_y, 32);
                assert_eq!(*font_size, 26.0);
            }
            _ => panic!("expected text"),
        }
    }
}
