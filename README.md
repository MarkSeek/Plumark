# Plumark

[中文版本](README.zh-CN.md)

Plumark is a cross-platform desktop Markdown editor and note-taking application written entirely in Rust, designed to run on **Windows, macOS, and Linux**. It pairs a custom CPU rasterization UI engine (**RustRaster**) with the application layer (**Plumark**) — no Electron, Tauri, Wails, frontend framework, `package.json`, database, or ORM.

> **Project status:** an interaction-demo stage. The engine layer and the main application features are implemented; a few crates described in the [design document](plumark.md) are still skeletons. The project targets all three desktop platforms: the Windows backend is implemented and runnable today, while the macOS and Linux backends are being built out according to the roadmap.

## Features

- **Three editing modes** — source, split, and WYSIWYG — with a draggable splitter and shared cursor/IME handling.
- **Markdown rendering** — CommonMark block parsing via `pulldown-cmark`, source-offset mapping, and version-based incremental re-parsing.
- **Block-level WYSIWYG** — rendered blocks by default, with source editing on entering a block and re-parsing on commit.
- **Syntax highlighting** for code blocks and inline Markdown via `limn-hl`.
- **LaTeX math preview** for a common subset (fractions, roots, sums/integrals, matrices, Greek letters) through `pl-math`.
- **Local vault** — a directory-based notebook with a file tree, create/rename/move/trash, tabs, recent files, and autosave.
- **Search** — full-text search across note names and bodies, plus in-document find/replace and result highlighting.
- **Calendar and Journals** pages with tasks and daily notes.
- **Emoji picker, link editing, context menu, selection toolbar, image paste and remote images.**
- **AI chat panel** with two modes: read-only **Q&A** and **Agent** mode that can modify vault files through function calling. Uses an OpenAI-compatible HTTP API (`base_url`, `api_key`, `model` configurable in Settings → AI).
- **Settings** — General, Appearance, Editor, Markdown, Files, Shortcuts, AI, and About categories.
- **Localization** — English source strings with a Chinese translation table, switchable at runtime in Settings.
- **Undo/redo** with a memory budget for long documents.

## Screenshots

**AI chat — Q&A mode answering a cross-note task search**

![Plumark AI chat panel answering which notes mention tasks](Screenshots/plumark-ai-agent-qa-task-search.png)

**Calendar — monthly overview with per-day tasks**

![Plumark calendar month view with per-day task checkboxes](Screenshots/plumark-calendar-tasks-overview.png)

**Journals — daily notes with tasks, wiki links, and the chat panel**

![Plumark journals page showing daily notes and the chat panel](Screenshots/plumark-journals-daily-notes-chat.png)

**Related panel — outline and tasks aggregated across daily notes**

![Plumark journals page with the Related panel showing outline and tasks](Screenshots/plumark-journals-related-outline-tasks.png)

**WYSIWYG — Markdown table rendering in the Reading List note**

![Plumark WYSIWYG view rendering a Markdown table](Screenshots/plumark-reading-list-table.png)

## Architecture

The Cargo workspace has 37 members in two layers. Dependencies flow one way: `pl-*` crates may depend on `rr-*` crates, never the reverse.

### Engine layer — `RustRaster/rr-*`

A self-built, CPU-only immediate-mode UI engine. No GPU, retained widget tree, or scene graph. The platform abstraction is designed for all three desktop platforms: `softbuffer` on Windows, `IOSurface` via `objc2-*` on macOS, and Wayland/X11 on Linux.

| Layer | Crates | Responsibility |
| --- | --- | --- |
| Foundation | `rr-core`, `rr-util` | Geometry, `Color`, `WidgetId`, errors, versioned caches, ID allocators |
| Platform | `rr-platform`, `rr-shell` | `winit` event loop, cross-platform surface abstraction, DPI scaling, dirty-flag redraws, `App` contract |
| Rendering | `rr-render`, `rr-image`, `rr-font`, `rr-text` | XRGB8 framebuffer, alpha blending, clipping, rect/line/image/glyph primitives, font discovery/fallback, `swash` shaping, glyph atlas |
| UI framework | `rr-frame`, `rr-layout`, `rr-style`, `rr-input`, `rr-widget` | Draw-command buffer, hit regions, constraints/Stack/Flex, themes, unified events and focus, Label/Button/Panel/Scroll/TextInput |
| Examples | `rr-examples` | `minimal_windows` demo |
| Skeletons | `rr-macros`, `rr-debug`, `rr-anim` | Placeholder crates |

### Application layer — `Plumark/pl-*`

| Layer | Crates | Responsibility |
| --- | --- | --- |
| Foundation | `pl-core`, `pl-config`, `pl-i18n` | `AppState`, IDs, mock data, calendar/journal/chat/search settings types; JSON config persistence; English→Chinese translation |
| Documents | `pl-doc`, `pl-vault`, `pl-markdown` | (skeleton) document model; directory scanning and file CRUD; block AST and incremental parsing |
| Editing | `pl-edit`, `pl-highlight`, `pl-search`, `pl-clipboard` | Edit transactions and undo/redo; syntax highlighting; text search; clipboard read/write |
| Views | `pl-view`, `pl-ui`, `pl-theme` | Main view (source/split/WYSIWYG, calendar, journals), sidebar/tabs/chat/dialogs, theme tokens |
| Entry | `pl-app` | Binary `Plumark`, event dispatch, autosave, background Agent polling |
| Extensions | `pl-emoji`, `pl-math`, `pl-agent`, `pl-command`, `pl-keymap`, `pl-plugin`, `pl-sync` | Emoji data; LaTeX math layout; local Agent runtime and tools; skeletons for command/keymap/plugin/sync |

`pl-doc`, `pl-command`, `pl-keymap`, `pl-plugin`, and `pl-sync` are currently skeleton crates containing only TODO placeholders.

### Runtime loop

`rr-shell` owns the `winit` event loop. An application implements two methods of the `App` trait:

- `draw(&self, frame, focus)` — read-only; emits draw commands into `Frame` and registers hit regions.
- `event(&mut self, event, focus, hit)` — the only place state is mutated.

Events (pointer, wheel, keyboard, IME, resize) update `AppState` and set dirty flags, after which `RedrawRequested` triggers a full-frame redraw. Draw commands are shaped and rasterized into a CPU pixel buffer presented by the platform surface. Hit regions, layouts, glyphs, and syntax highlighting are cached across frames by version keys. Dirty rectangles are recorded but partial presentation is not enabled yet.

## Platform support

Plumark is designed as a cross-platform application with full support for all three major desktop platforms:

| Platform | Surface backend | System integration | Status |
| --- | --- | --- | --- |
| Windows | `softbuffer` | `windows` / `windows-sys` | Implemented and runnable |
| macOS | `IOSurface` | `objc2-*` | Planned |
| Linux | Wayland / X11 | `zbus` / `wayland-*` / `x11-dl` | Planned |

## Getting started

Prerequisites: a recent stable Rust toolchain. Plumark targets Windows, macOS, and Linux; the Windows backend is currently the runnable one, with macOS and Linux support on the roadmap.

```bash
# Build every workspace member
cargo build --workspace

# Launch Plumark (binary: Plumark.exe on Windows)
cargo run -p pl-app --release

# Launch the engine demo (text, button, input, click counter)
cargo run -p rr-examples --bin minimal_windows
```

Verification commands:

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
```

All tests are inline `#[cfg(test)]` modules under `src/`; there are no `tests/` directories or CI workflow.

## Storage layout

- Notes live in a `notes` folder next to the executable; the vault root can be changed in Settings.
- Unified global settings are written to `config/settings.json` next to the executable.
- Per-vault session state, workspace validation, and chat history are stored under `config/sessions/<vault-key>/`.
- No database is used — all persistence is direct file I/O with JSON.

## Current limitations

- Cross-platform support for Windows, macOS, and Linux is the goal; currently only the Windows backend is runnable. The macOS (`IOSurface`/`objc2-*`) and Linux (Wayland/X11) backends are planned.
- Full-frame redraws; dirty rectangles are recorded but not used for partial presentation.
- Complex bidirectional text and rich-text spans are not implemented.
- `pl-doc`, `pl-command`, `pl-keymap`, `pl-plugin`, `pl-sync`, `rr-macros`, `rr-debug`, and `rr-anim` remain skeletons.
- The `AppState` document model is in-memory; the `Rope`-based document model from the design doc is not yet wired in.

## Roadmap

1. Workspace skeleton and a minimal `winit` + `softbuffer` window, Windows first. *(done)*
2. Complete the RustRaster rasterization pipeline and cross-frame caching. *(done)*
3. Plumark document model, block-level Markdown parsing, editing transactions, WYSIWYG view. *(in progress)*
4. Search, emoji, i18n, and notebook file management. *(largely implemented)*
5. Full support for all three desktop platforms — Windows, macOS, and Linux. *(planned)*

## License

MIT
