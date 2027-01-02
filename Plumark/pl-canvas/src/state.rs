//! Interactive canvas state machine: pan/zoom, drawing, selection, editing, undo/redo.

use std::cell::{Ref, RefCell};
use std::path::PathBuf;

use rr_core::RectI;
use rr_input::{KeyModifiers, PointerButton};

use crate::geometry::{
    aabb_of_points, apply_resize, hit_resize_handle, kind_aabb, scene_bounds, translate_kind,
};
use crate::model::{
    CanvasCamera, CanvasDrag, CanvasScene, CanvasStyle, ElementKind, FillStyle, Point,
    ResizeHandle, SnapAxis, SnapGuide, StrokeStyle, Tool, FILL_PALETTE, STROKE_PALETTE,
    WIDTH_PALETTE,
};
use crate::serialize::{from_json, to_fenced_block, to_json};
use crate::spatial::ElementIndex;

/// Maximum number of undo snapshots kept in memory.
const UNDO_LIMIT: usize = 100;

/// Active in-canvas text element being edited.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasTextEditor {
    pub element_id: u64,
    pub text: String,
    pub cursor: usize,
}

/// Inline link URL editor for a single selected element.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasLinkEditor {
    pub element_id: u64,
    pub text: String,
}

/// Complete state of the infinite canvas workspace.
#[derive(Debug)]
pub struct CanvasState {
    pub scene: CanvasScene,
    pub camera: CanvasCamera,
    pub tool: Tool,
    pub selection: Vec<u64>,
    pub style: CanvasStyle,
    pub drag: CanvasDrag,
    pub text_editor: Option<CanvasTextEditor>,
    pub link_editor: Option<CanvasLinkEditor>,
    pub preedit: String,
    pub show_grid: bool,
    /// Whether dragging and resizing snap to other elements' edges and centers.
    pub snap_to_objects: bool,
    /// Alignment guides produced by the current snap during a move or resize drag.
    pub snap_guides: Vec<SnapGuide>,
    pub json_path: Option<PathBuf>,
    pub space_held: bool,
    /// True while dragging the opacity slider in the Related properties card.
    pub opacity_drag: bool,
    /// Last known logical-screen pointer position, used to place typed text.
    pub last_screen: Point,
    /// Bumped on committed scene mutations so the `rstar` index rebuilds lazily.
    pub revision: u64,
    undo: Vec<CanvasScene>,
    redo: Vec<CanvasScene>,
    index: RefCell<ElementIndex>,
}

impl Clone for CanvasState {
    fn clone(&self) -> Self {
        Self {
            scene: self.scene.clone(),
            camera: self.camera,
            tool: self.tool,
            selection: self.selection.clone(),
            style: self.style,
            drag: self.drag.clone(),
            text_editor: self.text_editor.clone(),
            link_editor: self.link_editor.clone(),
            preedit: self.preedit.clone(),
            show_grid: self.show_grid,
            snap_to_objects: self.snap_to_objects,
            snap_guides: self.snap_guides.clone(),
            json_path: self.json_path.clone(),
            space_held: self.space_held,
            opacity_drag: self.opacity_drag,
            last_screen: self.last_screen,
            revision: self.revision,
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            index: RefCell::new(ElementIndex::new(&self.scene, self.revision)),
        }
    }
}

impl Default for CanvasState {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasState {
    pub fn new() -> Self {
        let scene = CanvasScene::new();
        let index = RefCell::new(ElementIndex::new(&scene, 0));
        Self {
            scene,
            camera: CanvasCamera::default(),
            tool: Tool::Select,
            selection: Vec::new(),
            style: CanvasStyle::default(),
            drag: CanvasDrag::None,
            text_editor: None,
            link_editor: None,
            preedit: String::new(),
            show_grid: true,
            snap_to_objects: true,
            snap_guides: Vec::new(),
            json_path: None,
            space_held: false,
            opacity_drag: false,
            last_screen: [0.0, 0.0],
            revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            index,
        }
    }

    /// Borrow the spatial index, refreshing it if the scene revision changed.
    pub fn index(&self) -> Ref<'_, ElementIndex> {
        {
            let mut index = self.index.borrow_mut();
            index.ensure(&self.scene, self.revision);
        }
        self.index.borrow()
    }

    fn commit(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.index.borrow_mut().ensure(&self.scene, self.revision);
    }

    fn push_undo(&mut self) {
        self.undo.push(self.scene.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Undo the last committed scene mutation.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.scene.clone());
        self.scene = previous;
        self.selection.retain(|id| self.scene.get(*id).is_some());
        self.finish_text_edit();
        self.commit();
        true
    }

    /// Redo the last undone scene mutation.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.scene.clone());
        self.scene = next;
        self.selection.retain(|id| self.scene.get(*id).is_some());
        self.finish_text_edit();
        self.commit();
        true
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if self.tool == tool {
            return;
        }
        self.finish_text_edit();
        self.drag = CanvasDrag::None;
        self.snap_guides.clear();
        self.tool = tool;
        if tool != Tool::Select {
            self.selection.clear();
        }
    }

    pub fn set_stroke_index(&mut self, index: usize) {
        if let Some(&color) = STROKE_PALETTE.get(index) {
            self.style.stroke = color;
            self.apply_style_to_selection();
        }
    }

    pub fn set_fill_index(&mut self, index: usize) {
        if index < FILL_PALETTE.len() {
            self.style.fill = FILL_PALETTE[index];
            self.apply_style_to_selection();
        }
    }

    pub fn set_fill_style(&mut self, fill_style: FillStyle) {
        self.style.fill_style = fill_style;
        self.apply_style_to_selection();
    }

    pub fn set_width_index(&mut self, index: usize) {
        if let Some(&width) = WIDTH_PALETTE.get(index) {
            self.style.stroke_width = width;
            self.apply_style_to_selection();
        }
    }

    pub fn set_stroke_style(&mut self, stroke_style: StrokeStyle) {
        self.style.stroke_style = stroke_style;
        self.apply_style_to_selection();
    }

    pub fn set_roundness(&mut self, roundness: bool) {
        self.style.roundness = roundness;
        self.apply_style_to_selection();
    }

    pub fn set_opacity(&mut self, opacity: u8) {
        self.style.opacity = opacity.min(100);
        self.apply_style_to_selection();
    }

    /// Move selected elements one step toward the top of the z-order.
    pub fn bring_forward(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let len = self.scene.elements.len();
        let can_move = (0..len.saturating_sub(1)).any(|index| {
            self.selection.contains(&self.scene.elements[index].id)
                && !self.selection.contains(&self.scene.elements[index + 1].id)
        });
        if !can_move {
            return false;
        }
        self.push_undo();
        for index in (0..len.saturating_sub(1)).rev() {
            let current_selected = self.selection.contains(&self.scene.elements[index].id);
            let next_selected = self.selection.contains(&self.scene.elements[index + 1].id);
            if current_selected && !next_selected {
                self.scene.elements.swap(index, index + 1);
            }
        }
        self.commit();
        true
    }

    /// Move selected elements one step toward the bottom of the z-order.
    pub fn send_backward(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let len = self.scene.elements.len();
        let can_move = (0..len.saturating_sub(1)).any(|index| {
            !self.selection.contains(&self.scene.elements[index].id)
                && self.selection.contains(&self.scene.elements[index + 1].id)
        });
        if !can_move {
            return false;
        }
        self.push_undo();
        for index in 0..len.saturating_sub(1) {
            let current_selected = self.selection.contains(&self.scene.elements[index].id);
            let next_selected = self.selection.contains(&self.scene.elements[index + 1].id);
            if !current_selected && next_selected {
                self.scene.elements.swap(index, index + 1);
            }
        }
        self.commit();
        true
    }

    /// Move selected elements to the top of the z-order.
    pub fn bring_to_front(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.push_undo();
        let mut selected = Vec::new();
        let mut rest = Vec::new();
        for element in self.scene.elements.drain(..) {
            if self.selection.contains(&element.id) {
                selected.push(element);
            } else {
                rest.push(element);
            }
        }
        rest.extend(selected);
        self.scene.elements = rest;
        self.commit();
        true
    }

    /// Move selected elements to the bottom of the z-order.
    pub fn send_to_back(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.push_undo();
        let mut selected = Vec::new();
        let mut rest = Vec::new();
        for element in self.scene.elements.drain(..) {
            if self.selection.contains(&element.id) {
                selected.push(element);
            } else {
                rest.push(element);
            }
        }
        selected.extend(rest);
        self.scene.elements = selected;
        self.commit();
        true
    }

    fn apply_style_to_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.push_undo();
        let style = self.style.element_style();
        for element in &mut self.scene.elements {
            if self.selection.contains(&element.id) {
                element.style = style;
            }
        }
        self.commit();
    }

    /// Topmost element id under a logical screen point, using `rstar`.
    pub fn hit_test(&self, screen_point: Point) -> Option<u64> {
        let world = self.camera.screen_to_world(screen_point);
        let tolerance = 6.0 / self.camera.zoom.max(0.1);
        self.index()
            .hit(&self.scene, world, tolerance)
            .and_then(|i| self.scene.elements.get(i))
            .map(|e| e.id)
    }

    /// Resize handle under a logical screen point for the single selected element.
    pub fn resize_handle_at(&self, screen_point: Point) -> Option<(u64, ResizeHandle)> {
        if self.selection.len() != 1 {
            return None;
        }
        let id = self.selection[0];
        let element = self.scene.get(id)?;
        hit_resize_handle(element, &self.camera, screen_point).map(|handle| (id, handle))
    }

    /// Indices of visible elements in z-order, queried from `rstar`.
    pub fn visible_indices(&self, viewport: RectI) -> Vec<usize> {
        self.index()
            .visible(&self.scene, self.camera.world_viewport(viewport))
    }

    /// Begin an interaction at `screen_point`.
    pub fn pointer_down(
        &mut self,
        screen_point: Point,
        button: PointerButton,
        modifiers: KeyModifiers,
    ) -> bool {
        self.last_screen = screen_point;
        self.snap_guides.clear();
        if self.link_editor.is_some() {
            self.finish_link_edit(true);
        }
        if self.text_editor.is_some() {
            self.finish_text_edit();
        }
        if button == PointerButton::Middle || self.tool == Tool::Hand || self.space_held {
            self.drag = CanvasDrag::Pan {
                last_screen: screen_point,
            };
            return true;
        }
        if button != PointerButton::Left {
            return false;
        }
        let world = self.camera.screen_to_world(screen_point);
        match self.tool {
            Tool::Hand => {
                self.drag = CanvasDrag::Pan {
                    last_screen: screen_point,
                };
            }
            Tool::Select => {
                if let Some((id, handle)) = self.resize_handle_at(screen_point) {
                    let original = self.scene.get(id).map(|e| e.kind.clone());
                    if let Some(original) = original {
                        self.push_undo();
                        self.drag = CanvasDrag::Resize {
                            handle,
                            element_id: id,
                            original,
                            start: world,
                        };
                        return true;
                    }
                }
                if let Some(id) = self.hit_test(screen_point) {
                    if modifiers.shift {
                        if let Some(pos) = self.selection.iter().position(|&s| s == id) {
                            self.selection.remove(pos);
                        } else {
                            self.selection.push(id);
                        }
                        return true;
                    }
                    if !self.selection.contains(&id) {
                        self.selection = vec![id];
                    }
                    let originals = self
                        .scene
                        .elements
                        .iter()
                        .filter(|e| self.selection.contains(&e.id))
                        .map(|e| (e.id, e.kind.clone()))
                        .collect();
                    self.push_undo();
                    self.drag = CanvasDrag::Move {
                        start: world,
                        originals,
                    };
                } else {
                    if !modifiers.shift {
                        self.selection.clear();
                    }
                    self.drag = CanvasDrag::Marquee {
                        start: world,
                        current: world,
                        additive: modifiers.shift,
                        base_selection: self.selection.clone(),
                    };
                }
            }
            Tool::Text => {
                let id = self.begin_text_element(world);
                self.tool = Tool::Select;
                self.selection = vec![id];
            }
            tool => {
                self.drag = CanvasDrag::Draw {
                    tool,
                    start: world,
                    current: world,
                    points: vec![world],
                };
            }
        }
        true
    }

    /// Continue an active interaction; return whether the view changed.
    pub fn pointer_move(&mut self, screen_point: Point) -> bool {
        self.last_screen = screen_point;
        match &mut self.drag {
            CanvasDrag::None => false,
            CanvasDrag::Pan { last_screen } => {
                let dx = screen_point[0] - last_screen[0];
                let dy = screen_point[1] - last_screen[1];
                self.camera.pan_by(dx, dy);
                *last_screen = screen_point;
                true
            }
            CanvasDrag::Draw {
                tool,
                current,
                points,
                ..
            } => {
                let world = self.camera.screen_to_world(screen_point);
                *current = world;
                if *tool == Tool::Freedraw {
                    let last = points.last().copied().unwrap_or(world);
                    if (world[0] - last[0]).hypot(world[1] - last[1])
                        >= 1.5 / self.camera.zoom.max(0.1)
                    {
                        points.push(world);
                    }
                }
                true
            }
            CanvasDrag::Move { start, originals } => {
                let world = self.camera.screen_to_world(screen_point);
                let mut dx = world[0] - start[0];
                let mut dy = world[1] - start[1];
                self.snap_guides.clear();
                if self.snap_to_objects {
                    let zoom = self.camera.zoom;
                    let snap = snap_translation(
                        &self.scene,
                        zoom,
                        originals,
                        dx,
                        dy,
                        &mut self.snap_guides,
                    );
                    dx += snap[0];
                    dy += snap[1];
                }
                for (id, original) in originals.iter() {
                    if let Some(element) = self.scene.get_mut(*id) {
                        element.kind = original.clone();
                        translate_kind(&mut element.kind, dx, dy);
                    }
                }
                true
            }
            CanvasDrag::Resize {
                handle,
                element_id,
                original,
                ..
            } => {
                let world = self.camera.screen_to_world(screen_point);
                self.snap_guides.clear();
                let world = if self.snap_to_objects {
                    let zoom = self.camera.zoom;
                    snap_point(&self.scene, zoom, *element_id, world, &mut self.snap_guides)
                } else {
                    world
                };
                if let Some(element) = self.scene.get_mut(*element_id) {
                    element.kind = apply_resize(original, *handle, world);
                }
                true
            }
            CanvasDrag::Marquee {
                start,
                current,
                additive,
                base_selection,
            } => {
                let world = self.camera.screen_to_world(screen_point);
                *current = world;
                let bounds = (
                    [start[0].min(world[0]), start[1].min(world[1])],
                    [start[0].max(world[0]), start[1].max(world[1])],
                );
                let mut selected = if *additive {
                    base_selection.clone()
                } else {
                    Vec::new()
                };
                for index in self.index().in_rect(&self.scene, bounds) {
                    if let Some(id) = self.scene.elements.get(index).map(|e| e.id) {
                        if !selected.contains(&id) {
                            selected.push(id);
                        }
                    }
                }
                self.selection = selected;
                true
            }
        }
    }

    /// Finish an interaction and commit any scene mutation.
    pub fn pointer_up(&mut self, _screen_point: Point) -> bool {
        let drag = std::mem::replace(&mut self.drag, CanvasDrag::None);
        self.snap_guides.clear();
        match drag {
            CanvasDrag::Draw {
                tool,
                start,
                current,
                points,
            } => {
                let kind = build_element_kind(tool, start, current, &points);
                if let Some(kind) = kind {
                    self.push_undo();
                    let id = self.scene.next_id();
                    self.scene.push(crate::model::CanvasElement::new(
                        id,
                        kind,
                        self.style.element_style(),
                    ));
                    self.selection = vec![id];
                    self.commit();
                    self.tool = Tool::Select;
                    if tool == Tool::Text {
                        self.begin_text_edit(id);
                    }
                    return true;
                }
                false
            }
            CanvasDrag::Move { .. } | CanvasDrag::Resize { .. } => {
                self.commit();
                true
            }
            _ => true,
        }
    }

    /// Zoom around the pointer (or pan horizontally with Shift).
    pub fn wheel(&mut self, screen_point: Point, delta: f32, modifiers: KeyModifiers) -> bool {
        if modifiers.shift && !modifiers.control {
            self.camera.pan_by(-delta as f64, 0.0);
        } else {
            let factor = (-delta * 0.0015).clamp(-0.4, 0.4);
            self.camera.zoom_at(screen_point, (1.0 + factor) as f64);
        }
        true
    }

    /// Toggle the dot grid overlay and return its new visibility.
    pub fn toggle_grid(&mut self) -> bool {
        self.show_grid = !self.show_grid;
        self.show_grid
    }

    /// Toggle snapping to other elements and return the new setting.
    pub fn toggle_snap(&mut self) -> bool {
        self.snap_to_objects = !self.snap_to_objects;
        self.snap_to_objects
    }

    /// Scene copied by clipboard export actions: selected elements, or the whole scene when nothing is selected.
    pub fn export_scene(&self) -> CanvasScene {
        if self.selection.is_empty() {
            return self.scene.clone();
        }
        CanvasScene {
            version: self.scene.version,
            elements: self
                .scene
                .elements
                .iter()
                .filter(|element| self.selection.contains(&element.id))
                .cloned()
                .collect(),
        }
    }

    /// Paste clipboard text at a screen point: a canvas JSON scene is merged with new ids,
    /// while any other non-empty text becomes a new text element centered on that point.
    pub fn paste_text(&mut self, text: &str, screen_point: Point) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(scene) = parse_clipboard_scene(trimmed) {
            if !scene.elements.is_empty() {
                return self.paste_scene(scene, screen_point);
            }
        }
        let world = self.camera.screen_to_world(screen_point);
        self.push_undo();
        let id = self.scene.next_id();
        let style = self.style.element_style();
        let (width, height) = text_bounds(trimmed, self.style.font_size);
        self.scene.push(crate::model::CanvasElement::new(
            id,
            ElementKind::Text {
                x: world[0],
                y: world[1],
                width,
                height,
                font_size: self.style.font_size,
                text: trimmed.to_owned(),
            },
            style,
        ));
        self.selection = vec![id];
        self.commit();
        true
    }

    fn paste_scene(&mut self, mut pasted: CanvasScene, screen_point: Point) -> bool {
        let world = self.camera.screen_to_world(screen_point);
        let (lower, upper) = scene_bounds(&pasted).unwrap_or((world, world));
        let center = [(lower[0] + upper[0]) * 0.5, (lower[1] + upper[1]) * 0.5];
        let (dx, dy) = (world[0] - center[0], world[1] - center[1]);
        self.push_undo();
        let mut next_id = self.scene.next_id();
        let mut new_ids = Vec::new();
        for mut element in pasted.elements.drain(..) {
            translate_kind(&mut element.kind, dx, dy);
            element.id = next_id;
            next_id += 1;
            new_ids.push(element.id);
            self.scene.push(element);
        }
        self.selection = new_ids;
        self.commit();
        true
    }

    pub fn zoom_by(&mut self, viewport: RectI, factor: f64) {
        let center = [
            viewport.x as f64 + viewport.width as f64 * 0.5,
            viewport.y as f64 + viewport.height as f64 * 0.5,
        ];
        self.camera.zoom_at(center, factor);
    }

    pub fn fit_to_content(&mut self, viewport: RectI) {
        if let Some(bounds) = crate::geometry::scene_bounds(&self.scene) {
            self.camera.fit(bounds, viewport, 48.0);
        } else {
            self.camera = CanvasCamera::default();
        }
    }

    pub fn delete_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.push_undo();
        self.scene.remove_ids(&self.selection);
        self.selection.clear();
        self.finish_text_edit();
        self.commit();
        true
    }

    pub fn duplicate_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.push_undo();
        let mut new_ids = Vec::new();
        let mut next_id = self.scene.next_id();
        let originals: Vec<_> = self
            .scene
            .elements
            .iter()
            .filter(|e| self.selection.contains(&e.id))
            .cloned()
            .collect();
        for mut element in originals {
            translate_kind(&mut element.kind, 20.0, 20.0);
            element.id = next_id;
            next_id += 1;
            new_ids.push(element.id);
            self.scene.push(element);
        }
        self.selection = new_ids;
        self.commit();
        true
    }

    pub fn select_all(&mut self) -> bool {
        if self.scene.elements.is_empty() {
            return false;
        }
        self.selection = self.scene.elements.iter().map(|e| e.id).collect();
        true
    }

    /// Keyboard shortcuts and text editing; `text` is the printable character from winit.
    pub fn key_down(&mut self, key: &str, modifiers: KeyModifiers, text: Option<&str>) -> bool {
        if self.link_editor.is_some() {
            return self.link_editor_key(key, text);
        }
        if self.text_editor.is_some() {
            return self.text_editor_key(key, text);
        }
        let lower = key.to_ascii_lowercase();
        if modifiers.alt && lower == "s" {
            self.toggle_snap();
            return true;
        }
        if modifiers.control || modifiers.meta {
            match lower.as_str() {
                "z" => {
                    if modifiers.shift {
                        return self.redo();
                    }
                    return self.undo();
                }
                "y" => return self.redo(),
                "d" => return self.duplicate_selection(),
                "a" => return self.select_all(),
                "0" => {
                    self.camera.zoom = 1.0;
                    return true;
                }
                "'" | "quote" => {
                    self.toggle_grid();
                    return true;
                }
                _ => return false,
            }
        }
        match key {
            "Delete" | "Backspace" => self.delete_selection(),
            "Escape" => {
                self.drag = CanvasDrag::None;
                self.snap_guides.clear();
                self.selection.clear();
                self.set_tool(Tool::Select);
                true
            }
            _ => {
                if let Some(tool) = Tool::ALL
                    .iter()
                    .copied()
                    .find(|t| t.shortcut().eq_ignore_ascii_case(&lower))
                {
                    self.set_tool(tool);
                    return true;
                }
                if let Some(ch) = text {
                    if ch.chars().count() == 1 && !ch.chars().next().is_some_and(|c| c.is_control())
                    {
                        let world = self.camera.screen_to_world(self.last_screen);
                        let id = self.begin_text_element_at(world, ch);
                        self.selection = vec![id];
                        return true;
                    }
                }
                false
            }
        }
    }

    pub fn key_up(&mut self, key: &str) {
        if key == " " || key == "Space" {
            self.space_held = false;
            if matches!(self.drag, CanvasDrag::Pan { .. }) && !matches!(self.tool, Tool::Hand) {
                self.drag = CanvasDrag::None;
            }
        }
    }

    pub fn set_space_held(&mut self, held: bool) {
        self.space_held = held;
    }

    /// Insert printable text into the active text element.
    pub fn input_text(&mut self, text: &str) -> bool {
        let Some(editor) = &mut self.text_editor else {
            return false;
        };
        if text.is_empty() {
            return false;
        }
        let byte = editor.cursor.min(editor.text.len());
        editor.text.insert_str(byte, text);
        editor.cursor = byte + text.len();
        self.sync_text_element();
        true
    }

    pub fn ime_preedit(&mut self, text: &str) {
        self.preedit = text.to_owned();
    }

    pub fn ime_commit(&mut self, text: &str) -> bool {
        self.preedit.clear();
        self.input_text(text)
    }

    pub fn set_preedit(&mut self, text: &str) {
        self.preedit = text.to_owned();
    }

    /// Finish editing a text element, removing it if left empty.
    pub fn finish_text_edit(&mut self) {
        self.preedit.clear();
        let Some(editor) = self.text_editor.take() else {
            return;
        };
        if editor.text.trim().is_empty() {
            self.scene.remove_ids(&[editor.element_id]);
            self.selection.retain(|&id| id != editor.element_id);
            self.commit();
        }
    }

    pub fn text_editor(&self) -> Option<&CanvasTextEditor> {
        self.text_editor.as_ref()
    }

    pub fn link_editor(&self) -> Option<&CanvasLinkEditor> {
        self.link_editor.as_ref()
    }

    /// Open the inline link editor for the single selected element.
    pub fn begin_link_edit(&mut self) -> bool {
        if self.selection.len() != 1 {
            return false;
        }
        let id = self.selection[0];
        let Some(text) = self
            .scene
            .get(id)
            .map(|element| element.link.clone().unwrap_or_default())
        else {
            return false;
        };
        self.finish_text_edit();
        self.drag = CanvasDrag::None;
        self.link_editor = Some(CanvasLinkEditor {
            element_id: id,
            text,
        });
        true
    }

    /// Close the link editor, optionally saving its text as the element link.
    pub fn finish_link_edit(&mut self, save: bool) {
        let Some(editor) = self.link_editor.take() else {
            return;
        };
        if !save {
            return;
        }
        let trimmed = editor.text.trim();
        let link = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
        let changed = self
            .scene
            .get(editor.element_id)
            .is_some_and(|element| element.link != link);
        if changed {
            self.push_undo();
            if let Some(element) = self.scene.get_mut(editor.element_id) {
                element.link = link;
            }
            self.commit();
        }
    }

    fn link_editor_key(&mut self, key: &str, text: Option<&str>) -> bool {
        match key {
            "Enter" => {
                self.finish_link_edit(true);
                true
            }
            "Escape" => {
                self.finish_link_edit(false);
                true
            }
            "Backspace" => {
                if let Some(editor) = &mut self.link_editor {
                    editor.text.pop();
                }
                true
            }
            _ => {
                if let Some(ch) = text {
                    if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                        if let Some(editor) = &mut self.link_editor {
                            editor.text.push_str(ch);
                        }
                        return true;
                    }
                }
                false
            }
        }
    }

    /// Replace the scene with one parsed from JSON.
    pub fn load_json(&mut self, input: &str) -> Result<(), String> {
        let scene = from_json(input)?;
        self.finish_text_edit();
        self.push_undo();
        self.scene = scene;
        self.selection.clear();
        self.drag = CanvasDrag::None;
        self.snap_guides.clear();
        self.commit();
        self.fit_to_content(RectI::new(0, 0, 800, 600));
        Ok(())
    }

    pub fn to_json(&self) -> String {
        to_json(&self.scene)
    }

    pub fn to_fenced_block(&self) -> String {
        to_fenced_block(&self.scene)
    }

    /// Bounds of the current selection in world coordinates, if any.
    pub fn selection_bounds(&self) -> Option<(Point, Point)> {
        let mut result: Option<(Point, Point)> = None;
        for element in &self.scene.elements {
            if !self.selection.contains(&element.id) {
                continue;
            }
            let (lower, upper) = kind_aabb(&element.kind);
            result = Some(match result {
                None => (lower, upper),
                Some((old_lower, old_upper)) => (
                    [old_lower[0].min(lower[0]), old_lower[1].min(lower[1])],
                    [old_upper[0].max(upper[0]), old_upper[1].max(upper[1])],
                ),
            });
        }
        result
    }

    fn begin_text_element(&mut self, world: Point) -> u64 {
        self.begin_text_element_at(world, "")
    }

    fn begin_text_element_at(&mut self, world: Point, initial: &str) -> u64 {
        self.push_undo();
        let id = self.scene.next_id();
        let style = self.style.element_style();
        let text = initial.to_owned();
        let width = text_bounds(&text, self.style.font_size).0;
        let height = text_bounds(&text, self.style.font_size).1;
        self.scene.push(crate::model::CanvasElement::new(
            id,
            ElementKind::Text {
                x: world[0],
                y: world[1],
                width,
                height,
                font_size: self.style.font_size,
                text,
            },
            style,
        ));
        self.commit();
        self.begin_text_edit(id);
        id
    }

    fn begin_text_edit(&mut self, id: u64) {
        let text = self
            .scene
            .get(id)
            .and_then(|e| match &e.kind {
                ElementKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default();
        self.text_editor = Some(CanvasTextEditor {
            element_id: id,
            cursor: text.len(),
            text,
        });
    }

    fn text_editor_key(&mut self, key: &str, text: Option<&str>) -> bool {
        match key {
            "Escape" | "Enter" => {
                self.finish_text_edit();
                true
            }
            "Backspace" => {
                if let Some(editor) = &mut self.text_editor {
                    let cursor = editor.cursor.min(editor.text.len());
                    if cursor > 0 {
                        let prev = editor.text[..cursor]
                            .char_indices()
                            .next_back()
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        editor.text.drain(prev..cursor);
                        editor.cursor = prev;
                        self.sync_text_element();
                    }
                }
                true
            }
            "Delete" => {
                if let Some(editor) = &mut self.text_editor {
                    let cursor = editor.cursor.min(editor.text.len());
                    if cursor < editor.text.len() {
                        let next = editor.text[cursor..]
                            .char_indices()
                            .nth(1)
                            .map(|(i, _)| cursor + i)
                            .unwrap_or(editor.text.len());
                        editor.text.drain(cursor..next);
                        self.sync_text_element();
                    }
                }
                true
            }
            "ArrowLeft" => {
                if let Some(editor) = &mut self.text_editor {
                    let cursor = editor.cursor.min(editor.text.len());
                    editor.cursor = editor.text[..cursor]
                        .char_indices()
                        .next_back()
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                }
                true
            }
            "ArrowRight" => {
                if let Some(editor) = &mut self.text_editor {
                    editor.cursor = editor.text[editor.cursor..]
                        .char_indices()
                        .nth(1)
                        .map(|(i, _)| editor.cursor + i)
                        .unwrap_or(editor.text.len());
                }
                true
            }
            _ => {
                if let Some(ch) = text {
                    self.input_text(ch)
                } else {
                    false
                }
            }
        }
    }

    fn sync_text_element(&mut self) {
        let Some(editor) = &self.text_editor else {
            return;
        };
        let font_size = self.style.font_size;
        let (width, height) = text_bounds(&editor.text, font_size);
        if let Some(element) = self.scene.get_mut(editor.element_id) {
            if let ElementKind::Text {
                width: w,
                height: h,
                text: t,
                ..
            } = &mut element.kind
            {
                *w = width;
                *h = height;
                *t = editor.text.clone();
            }
        }
        self.commit();
    }
}

/// Closest snap alignment found for one axis: delta to apply, world coordinate of the guide, and the reference bounds.
#[derive(Debug, Clone, Copy)]
struct SnapCandidate {
    delta: f64,
    position: f64,
    reference: (Point, Point),
}

/// Adjust a drag translation so the moving selection's edges or centers align with other elements,
/// recording the active alignment guides in `guides`.
fn snap_translation(
    scene: &CanvasScene,
    zoom: f64,
    originals: &[(u64, ElementKind)],
    dx: f64,
    dy: f64,
    guides: &mut Vec<SnapGuide>,
) -> Point {
    let threshold = 6.0 / zoom.max(0.1);
    let mut moving: Option<(Point, Point)> = None;
    for (_, original) in originals {
        let mut kind = original.clone();
        translate_kind(&mut kind, dx, dy);
        let (lower, upper) = kind_aabb(&kind);
        moving = Some(match moving {
            None => (lower, upper),
            Some((old_lower, old_upper)) => (
                [old_lower[0].min(lower[0]), old_lower[1].min(lower[1])],
                [old_upper[0].max(upper[0]), old_upper[1].max(upper[1])],
            ),
        });
    }
    let Some((lower, upper)) = moving else {
        return [0.0, 0.0];
    };
    let sources_x = [lower[0], (lower[0] + upper[0]) * 0.5, upper[0]];
    let sources_y = [lower[1], (lower[1] + upper[1]) * 0.5, upper[1]];
    let mut best_x: Option<SnapCandidate> = None;
    let mut best_y: Option<SnapCandidate> = None;
    for element in &scene.elements {
        if originals.iter().any(|(id, _)| *id == element.id) {
            continue;
        }
        let (other_lower, other_upper) = kind_aabb(&element.kind);
        for source in sources_x {
            for target in [
                other_lower[0],
                (other_lower[0] + other_upper[0]) * 0.5,
                other_upper[0],
            ] {
                let delta = target - source;
                if delta.abs() <= threshold
                    && best_x.is_none_or(|best| delta.abs() < best.delta.abs())
                {
                    best_x = Some(SnapCandidate {
                        delta,
                        position: target,
                        reference: (other_lower, other_upper),
                    });
                }
            }
        }
        for source in sources_y {
            for target in [
                other_lower[1],
                (other_lower[1] + other_upper[1]) * 0.5,
                other_upper[1],
            ] {
                let delta = target - source;
                if delta.abs() <= threshold
                    && best_y.is_none_or(|best| delta.abs() < best.delta.abs())
                {
                    best_y = Some(SnapCandidate {
                        delta,
                        position: target,
                        reference: (other_lower, other_upper),
                    });
                }
            }
        }
    }
    if let Some(best) = best_x {
        guides.push(SnapGuide {
            axis: SnapAxis::Vertical,
            position: best.position,
            reference: best.reference,
        });
    }
    if let Some(best) = best_y {
        guides.push(SnapGuide {
            axis: SnapAxis::Horizontal,
            position: best.position,
            reference: best.reference,
        });
    }
    [
        best_x.map_or(0.0, |best| best.delta),
        best_y.map_or(0.0, |best| best.delta),
    ]
}

/// Snap a resize handle world point to other elements' edges or centers,
/// recording the active alignment guides in `guides`.
fn snap_point(
    scene: &CanvasScene,
    zoom: f64,
    element_id: u64,
    point: Point,
    guides: &mut Vec<SnapGuide>,
) -> Point {
    let threshold = 6.0 / zoom.max(0.1);
    let mut result = point;
    let mut best_x = threshold + 1.0;
    let mut best_y = threshold + 1.0;
    let mut match_x: Option<(f64, (Point, Point))> = None;
    let mut match_y: Option<(f64, (Point, Point))> = None;
    for element in &scene.elements {
        if element.id == element_id {
            continue;
        }
        let (lower, upper) = kind_aabb(&element.kind);
        for target in [lower[0], (lower[0] + upper[0]) * 0.5, upper[0]] {
            let delta = target - point[0];
            if delta.abs() <= threshold && delta.abs() < best_x {
                best_x = delta.abs();
                result[0] = target;
                match_x = Some((target, (lower, upper)));
            }
        }
        for target in [lower[1], (lower[1] + upper[1]) * 0.5, upper[1]] {
            let delta = target - point[1];
            if delta.abs() <= threshold && delta.abs() < best_y {
                best_y = delta.abs();
                result[1] = target;
                match_y = Some((target, (lower, upper)));
            }
        }
    }
    if let Some((position, reference)) = match_x {
        guides.push(SnapGuide {
            axis: SnapAxis::Vertical,
            position,
            reference,
        });
    }
    if let Some((position, reference)) = match_y {
        guides.push(SnapGuide {
            axis: SnapAxis::Horizontal,
            position,
            reference,
        });
    }
    result
}

/// Parse a shared scene from either a fenced `canvas` block or raw scene JSON.
fn parse_clipboard_scene(text: &str) -> Option<CanvasScene> {
    if let Some(rest) = text.strip_prefix("```canvas") {
        let body = rest.strip_suffix("```").unwrap_or(rest).trim();
        return from_json(body).ok();
    }
    if text.starts_with('{') {
        return from_json(text).ok();
    }
    None
}

fn text_bounds(text: &str, font_size: f32) -> (f64, f64) {
    let lines = text.lines().count().max(1) as f64;
    let longest = text
        .lines()
        .map(str::chars)
        .map(Iterator::count)
        .max()
        .unwrap_or(0) as f64;
    (
        (longest * font_size as f64 * 0.62).max(16.0),
        lines * font_size as f64 * 1.35,
    )
}

pub(crate) fn build_element_kind(
    tool: Tool,
    start: Point,
    current: Point,
    points: &[Point],
) -> Option<ElementKind> {
    match tool {
        Tool::Rect | Tool::Ellipse | Tool::Diamond => {
            let x = start[0].min(current[0]);
            let y = start[1].min(current[1]);
            let w = (current[0] - start[0]).abs();
            let h = (current[1] - start[1]).abs();
            if w < 3.0 && h < 3.0 {
                return None;
            }
            let w = w.max(4.0);
            let h = h.max(4.0);
            Some(match tool {
                Tool::Rect => ElementKind::Rect { x, y, w, h },
                Tool::Ellipse => ElementKind::Ellipse { x, y, w, h },
                _ => ElementKind::Diamond { x, y, w, h },
            })
        }
        Tool::Line | Tool::Arrow => {
            if (current[0] - start[0]).hypot(current[1] - start[1]) < 3.0 {
                return None;
            }
            Some(if tool == Tool::Line {
                ElementKind::Line {
                    start,
                    end: current,
                }
            } else {
                ElementKind::Arrow {
                    start,
                    end: current,
                }
            })
        }
        Tool::Freedraw => {
            let pts = if points.is_empty() {
                vec![start, current]
            } else {
                points.to_vec()
            };
            let (lower, upper) = aabb_of_points(&pts);
            if (upper[0] - lower[0]).hypot(upper[1] - lower[1]) < 1.0 && pts.len() < 2 {
                return None;
            }
            Some(ElementKind::Freedraw { points: pts })
        }
        Tool::Text => Some(ElementKind::Text {
            x: start[0],
            y: start[1],
            width: 16.0,
            height: 27.0,
            font_size: 20.0,
            text: String::new(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_input::KeyModifiers;

    fn mods() -> KeyModifiers {
        KeyModifiers {
            shift: false,
            control: false,
            alt: false,
            meta: false,
        }
    }

    #[test]
    fn draw_select_move_undo_redo() {
        let mut canvas = CanvasState::new();
        canvas.set_tool(Tool::Rect);
        assert!(canvas.pointer_down([10.0, 10.0], PointerButton::Left, mods()));
        assert!(canvas.pointer_move([110.0, 60.0]));
        assert!(canvas.pointer_up([110.0, 60.0]));
        assert_eq!(canvas.scene.elements.len(), 1);
        assert_eq!(canvas.selection.len(), 1);
        let id = canvas.selection[0];
        assert_eq!(canvas.hit_test([10.0, 30.0]), Some(id));

        canvas.set_tool(Tool::Select);
        assert!(canvas.pointer_down([10.0, 30.0], PointerButton::Left, mods()));
        assert!(canvas.pointer_move([40.0, 40.0]));
        assert!(canvas.pointer_up([80.0, 40.0]));
        let (lower, _) = kind_aabb(&canvas.scene.get(id).unwrap().kind);
        assert!((lower[0] - 40.0).abs() < 1e-6);

        assert!(canvas.undo());
        let (lower, _) = kind_aabb(&canvas.scene.get(id).unwrap().kind);
        assert!((lower[0] - 10.0).abs() < 1e-6);
        assert!(canvas.redo());
        let (lower, _) = kind_aabb(&canvas.scene.get(id).unwrap().kind);
        assert!((lower[0] - 40.0).abs() < 1e-6);
    }

    #[test]
    fn resize_via_handle() {
        let mut canvas = CanvasState::new();
        canvas.set_tool(Tool::Rect);
        canvas.pointer_down([0.0, 0.0], PointerButton::Left, mods());
        canvas.pointer_move([50.0, 50.0]);
        canvas.pointer_up([50.0, 50.0]);
        let id = canvas.scene.elements[0].id;
        canvas.set_tool(Tool::Select);
        assert_eq!(
            canvas.resize_handle_at([50.0, 50.0]),
            Some((id, ResizeHandle::Se))
        );
        canvas.pointer_down([50.0, 50.0], PointerButton::Left, mods());
        canvas.pointer_move([100.0, 80.0]);
        canvas.pointer_up([100.0, 80.0]);
        let (_, upper) = kind_aabb(&canvas.scene.elements[0].kind);
        assert_eq!(upper, [100.0, 80.0]);
    }

    #[test]
    fn pan_and_zoom_at_cursor() {
        let mut canvas = CanvasState::new();
        canvas.pointer_down([100.0, 100.0], PointerButton::Middle, mods());
        canvas.pointer_move([150.0, 130.0]);
        canvas.pointer_up([150.0, 130.0]);
        assert_eq!(
            (canvas.camera.offset_x, canvas.camera.offset_y),
            (50.0, 30.0)
        );
        let world_before = canvas.camera.screen_to_world([300.0, 200.0]);
        canvas.wheel([300.0, 200.0], -100.0, mods());
        let world_after = canvas.camera.screen_to_world([300.0, 200.0]);
        assert!((world_before[0] - world_after[0]).abs() < 1e-6);
        assert!((world_before[1] - world_after[1]).abs() < 1e-6);
        assert!(canvas.camera.zoom > 1.0);
    }

    #[test]
    fn marquee_and_delete() {
        let mut canvas = CanvasState::new();
        for i in 0..3 {
            canvas.set_tool(Tool::Rect);
            canvas.pointer_down([i as f64 * 100.0, 0.0], PointerButton::Left, mods());
            canvas.pointer_move([i as f64 * 100.0 + 20.0, 20.0]);
            canvas.pointer_up([i as f64 * 100.0 + 20.0, 20.0]);
        }
        canvas.set_tool(Tool::Select);
        canvas.pointer_down([-10.0, -10.0], PointerButton::Left, mods());
        canvas.pointer_move([150.0, 50.0]);
        canvas.pointer_up([150.0, 50.0]);
        assert_eq!(canvas.selection.len(), 2);
        assert!(canvas.delete_selection());
        assert_eq!(canvas.scene.elements.len(), 1);
    }

    #[test]
    fn drawing_a_shape_returns_to_select_tool() {
        let mut canvas = CanvasState::new();
        for tool in [
            Tool::Rect,
            Tool::Ellipse,
            Tool::Diamond,
            Tool::Line,
            Tool::Arrow,
            Tool::Freedraw,
        ] {
            canvas.set_tool(tool);
            canvas.pointer_down([10.0, 10.0], PointerButton::Left, mods());
            canvas.pointer_move([60.0, 40.0]);
            canvas.pointer_up([60.0, 40.0]);
            assert_eq!(
                canvas.tool,
                Tool::Select,
                "{tool:?} should return to Select"
            );
            assert_eq!(canvas.selection.len(), 1);
        }
    }

    #[test]
    fn fill_style_layer_steps_and_link_editor() {
        let mut canvas = CanvasState::new();
        for i in 0..3 {
            canvas.set_tool(Tool::Rect);
            let x = i as f64 * 100.0;
            canvas.pointer_down([x, 0.0], PointerButton::Left, mods());
            canvas.pointer_move([x + 30.0, 30.0]);
            canvas.pointer_up([x + 30.0, 30.0]);
        }
        let ids: Vec<u64> = canvas.scene.elements.iter().map(|e| e.id).collect();
        canvas.selection = vec![ids[0]];
        canvas.set_fill_style(FillStyle::Hachure);
        assert_eq!(canvas.style.fill_style, FillStyle::Hachure);
        assert_eq!(
            canvas.scene.get(ids[0]).unwrap().style.fill_style,
            FillStyle::Hachure
        );

        assert!(canvas.bring_forward());
        assert_eq!(canvas.scene.elements[1].id, ids[0]);
        assert!(canvas.send_backward());
        assert_eq!(canvas.scene.elements[0].id, ids[0]);

        assert!(canvas.begin_link_edit());
        assert!(canvas.key_down("h", mods(), Some("https://example.com")));
        assert!(canvas.key_down("Enter", mods(), None));
        assert_eq!(
            canvas.scene.get(ids[0]).unwrap().link.as_deref(),
            Some("https://example.com")
        );
        assert!(canvas.link_editor().is_none());

        assert!(canvas.begin_link_edit());
        assert!(canvas.key_down("Backspace", mods(), None));
        assert!(canvas.key_down("Escape", mods(), None));
        assert_eq!(
            canvas.scene.get(ids[0]).unwrap().link.as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn text_element_and_json_roundtrip() {
        let mut canvas = CanvasState::new();
        canvas.set_tool(Tool::Text);
        canvas.pointer_down([40.0, 40.0], PointerButton::Left, mods());
        canvas.pointer_up([40.0, 40.0]);
        assert!(canvas.text_editor().is_some());
        canvas.input_text("Hi");
        canvas.finish_text_edit();
        assert_eq!(canvas.scene.elements.len(), 1);
        assert!(canvas.to_json().contains("Hi"));
        let json = canvas.to_json();
        assert!(canvas.load_json(&json).is_ok());
        assert_eq!(canvas.scene.elements.len(), 1);
    }

    #[test]
    fn paste_text_and_scene_json_with_new_ids() {
        let mut canvas = CanvasState::new();
        assert!(canvas.paste_text("plain <text>", [50.0, 60.0]));
        assert_eq!(canvas.scene.elements.len(), 1);
        assert_eq!(canvas.selection.len(), 1);
        let json = canvas.to_json();
        assert!(canvas.paste_text(&json, [200.0, 200.0]));
        assert_eq!(canvas.scene.elements.len(), 2);
        let ids: Vec<u64> = canvas.scene.elements.iter().map(|e| e.id).collect();
        assert_ne!(ids[0], ids[1]);
        assert_eq!(canvas.selection, vec![ids[1]]);
        let fenced = crate::serialize::to_fenced_block(&canvas.scene);
        assert!(canvas.paste_text(&fenced, [300.0, 300.0]));
        assert_eq!(canvas.scene.elements.len(), 4);
        assert!(!canvas.paste_text("  ", [0.0, 0.0]));
    }

    #[test]
    fn grid_and_snap_toggles_react_to_shortcuts() {
        let mut canvas = CanvasState::new();
        let grid = canvas.show_grid;
        let control = KeyModifiers {
            control: true,
            ..mods()
        };
        assert!(canvas.key_down("'", control, None));
        assert_eq!(canvas.show_grid, !grid);
        let snap = canvas.snap_to_objects;
        let alt = KeyModifiers {
            alt: true,
            ..mods()
        };
        assert!(canvas.key_down("s", alt, None));
        assert_eq!(canvas.snap_to_objects, !snap);
        assert_eq!(canvas.toggle_grid(), grid);
        assert_eq!(canvas.toggle_snap(), snap);
    }

    #[test]
    fn dragging_snaps_to_other_elements_and_can_be_disabled() {
        let mut canvas = CanvasState::new();
        for (id, x, y) in [(1, 0.0, 0.0), (2, 100.0, 30.0)] {
            canvas.scene.push(crate::model::CanvasElement::new(
                id,
                ElementKind::Rect {
                    x,
                    y,
                    w: 80.0,
                    h: 40.0,
                },
                crate::model::ElementStyle::default(),
            ));
        }
        canvas.selection = vec![1];
        canvas.revision += 1;
        canvas.pointer_down([20.0, 0.0], PointerButton::Left, mods());
        canvas.pointer_move([122.0, 31.5]);
        assert_eq!(
            canvas.scene.get(1).unwrap().kind,
            ElementKind::Rect {
                x: 100.0,
                y: 30.0,
                w: 80.0,
                h: 40.0
            }
        );
        assert_eq!(canvas.snap_guides.len(), 2);
        assert!(canvas.snap_guides.iter().any(|guide| {
            guide.axis == SnapAxis::Vertical && (guide.position - 100.0).abs() < 1e-6
        }));
        assert!(canvas.snap_guides.iter().any(|guide| {
            guide.axis == SnapAxis::Horizontal && (guide.position - 30.0).abs() < 1e-6
        }));
        canvas.pointer_up([122.0, 31.5]);
        assert!(canvas.snap_guides.is_empty());

        canvas.toggle_snap();
        canvas.scene.get_mut(1).unwrap().kind = ElementKind::Rect {
            x: 0.0,
            y: 0.0,
            w: 80.0,
            h: 40.0,
        };
        canvas.revision += 1;
        canvas.selection = vec![1];
        canvas.pointer_down([20.0, 0.0], PointerButton::Left, mods());
        canvas.pointer_move([42.0, 12.0]);
        assert_eq!(
            canvas.scene.get(1).unwrap().kind,
            ElementKind::Rect {
                x: 22.0,
                y: 12.0,
                w: 80.0,
                h: 40.0
            }
        );
        assert!(canvas.snap_guides.is_empty());
        canvas.pointer_up([42.0, 12.0]);
    }

    #[test]
    fn resize_snapping_records_guides_and_draws_them() {
        struct FixedMeasurer;
        impl rr_text::TextMeasurer for FixedMeasurer {
            fn measure(
                &mut self,
                text: &str,
                font_size: f32,
                _font_id: Option<rr_core::FontId>,
            ) -> f32 {
                text.chars().count() as f32 * font_size * 0.6
            }
        }

        let mut canvas = CanvasState::new();
        for (id, x, y, w, h) in [(1, 0.0, 0.0, 40.0, 40.0), (2, 100.0, 0.0, 80.0, 40.0)] {
            canvas.scene.push(crate::model::CanvasElement::new(
                id,
                ElementKind::Rect { x, y, w, h },
                crate::model::ElementStyle::default(),
            ));
        }
        canvas.selection = vec![1];
        canvas.revision += 1;
        canvas.set_tool(Tool::Select);
        assert!(canvas.pointer_down([40.0, 40.0], PointerButton::Left, mods()));
        assert!(canvas.pointer_move([97.0, 40.0]));

        let element = canvas.scene.get(1).unwrap();
        assert_eq!(
            element.kind,
            ElementKind::Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 40.0
            }
        );
        assert!(canvas.snap_guides.iter().any(|guide| {
            guide.axis == SnapAxis::Vertical && (guide.position - 100.0).abs() < 1e-6
        }));

        let mut frame = rr_frame::Frame::new();
        let mut measurer = FixedMeasurer;
        crate::draw::draw_scene(
            &mut frame,
            &canvas,
            RectI::new(0, 0, 800, 600),
            &mut measurer,
            false,
        );
        let guide_lines = frame
            .commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    rr_frame::DrawCommand::SmoothLine { color, .. }
                        if *color == crate::theme::SNAP_GUIDE
                )
            })
            .count();
        assert!(guide_lines >= 2, "expected guide line and snap crosses");

        assert!(canvas.pointer_up([97.0, 40.0]));
        assert!(canvas.snap_guides.is_empty());
    }

    #[test]
    fn export_scene_prefers_selection() {
        let mut canvas = CanvasState::new();
        for id in [1, 2] {
            canvas.scene.push(crate::model::CanvasElement::new(
                id,
                ElementKind::Rect {
                    x: id as f64 * 10.0,
                    y: 0.0,
                    w: 20.0,
                    h: 20.0,
                },
                crate::model::ElementStyle::default(),
            ));
        }
        assert_eq!(canvas.export_scene().elements.len(), 2);
        canvas.selection = vec![2];
        let exported = canvas.export_scene();
        assert_eq!(exported.elements.len(), 1);
        assert_eq!(exported.elements[0].id, 2);
    }
}
