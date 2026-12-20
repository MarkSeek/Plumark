# Plumark

[English version](README.md)

Plumark 是一个跨平台的桌面 Markdown 编辑器与笔记应用，完全使用 Rust 编写，目标平台包括 **Windows、macOS 和 Linux**。它由自研的 CPU 光栅化 UI 引擎 **RustRaster** 和应用层 **Plumark** 组成——不使用 Electron、Tauri、Wails 或任何前端框架，没有 `package.json`，也没有传统数据库或 ORM。

> **项目状态：** 目前处于交互演示阶段。引擎层和主要应用功能已实现，但[设计文档](plumark.md)中描述的少数 crate 仍是骨架。项目规划为三平台全支持：Windows 后端已实现并可运行，macOS 和 Linux 后端正按路线图推进。

## 功能特性

- **三种编辑模式**——源码、分屏和所见即所得（WYSIWYG），支持拖动分隔条，共用光标与输入法处理。
- **Markdown 渲染**——通过 `pulldown-cmark` 解析 CommonMark 块，支持源码偏移映射和基于版本号的增量重解析。
- **块级 WYSIWYG**——默认展示渲染后的块，进入块后切换为源码编辑，提交时仅重解析该块。
- **语法高亮**——通过 `limn-hl` 为代码块和行内 Markdown 提供高亮。
- **LaTeX 数学预览**——由 `pl-math` 支持常用子集（分式、根式、求和/积分、矩阵、希腊字母）。
- **本地笔记库**——基于目录的笔记本，包含文件树、新建/重命名/移动/回收站、标签页、最近文件和自动保存。
- **搜索**——按笔记名和正文全文检索，并支持文档内查找替换和结果高亮。
- **日历与日志（Journals）**页面，支持任务和每日笔记。
- **表情选择器、链接编辑、右键菜单、选区工具栏、图片粘贴与远程图片。**
- **AI 聊天面板**——提供只读 **Q&A** 和可通过函数调用修改笔记库文件的 **Agent** 两种模式。使用 OpenAI 兼容的 HTTP API（可在「设置 → AI」中配置 `base_url`、`api_key`、`model`）。
- **设置**——包含通用、外观、编辑器、Markdown、文件、快捷键、AI 和关于八个分类。
- **本地化**——以英文为源语言，提供中文翻译表，可在设置中运行时切换。
- **撤销/重做**——带内存预算，避免长文档占用过多内存。

## 界面预览

**AI 聊天——Q&A 模式下的跨笔记任务检索**

![Plumark AI 聊天面板回答哪些笔记提到了任务](Screenshots/plumark-ai-agent-qa-task-search.png)

**日历——带每日任务的月度视图**

![Plumark 日历月视图，日期格中显示任务复选框](Screenshots/plumark-calendar-tasks-overview.png)

**日志——每日笔记、任务、双链与聊天面板**

![Plumark 日志页面，展示每日笔记和聊天面板](Screenshots/plumark-journals-daily-notes-chat.png)

**关联面板——汇总每日笔记的大纲与任务**

![Plumark 日志页面的关联面板，显示大纲与任务](Screenshots/plumark-journals-related-outline-tasks.png)

**所见即所得——阅读清单笔记中的 Markdown 表格渲染**

![Plumark WYSIWYG 视图渲染 Markdown 表格](Screenshots/plumark-reading-list-table.png)

## 架构

Cargo 工作区包含 37 个成员，分为两层。依赖方向是单向的：`pl-*` 可以依赖 `rr-*`，反之不行。

### 引擎层——`RustRaster/rr-*`

自研的、纯 CPU 的即时模式（immediate-mode）UI 引擎。没有 GPU、持久控件树或场景图。平台抽象按三大桌面平台设计：Windows 使用 `softbuffer`，macOS 计划通过 `objc2-*` 使用 `IOSurface`，Linux 计划使用 Wayland/X11。

| 层级 | Crate | 职责 |
| --- | --- | --- |
| 基础层 | `rr-core`、`rr-util` | 几何类型、`Color`、`WidgetId`、错误类型、版本化缓存、ID 分配器 |
| 平台层 | `rr-platform`、`rr-shell` | `winit` 事件循环、跨平台 surface 抽象、DPI 缩放、脏标记重绘、`App` 契约 |
| 渲染层 | `rr-render`、`rr-image`、`rr-font`、`rr-text` | XRGB8 像素缓冲、alpha 混合、裁剪、矩形/线/图片/字形原语、字体发现与回退、`swash` 字形整形、字形图集 |
| UI 框架层 | `rr-frame`、`rr-layout`、`rr-style`、`rr-input`、`rr-widget` | 绘制命令缓冲、命中区域、约束/Stack/Flex、主题、统一事件与焦点、Label/Button/Panel/Scroll/TextInput |
| 示例 | `rr-examples` | `minimal_windows` 演示程序 |
| 骨架 | `rr-macros`、`rr-debug`、`rr-anim` | 占位 crate |

### 应用层——`Plumark/pl-*`

| 层级 | Crate | 职责 |
| --- | --- | --- |
| 基础层 | `pl-core`、`pl-config`、`pl-i18n` | `AppState`、ID、模拟数据、日历/日志/聊天/搜索/设置类型；JSON 配置持久化；英文→中文翻译 |
| 文档层 | `pl-doc`、`pl-vault`、`pl-markdown` | （骨架）文档模型；目录扫描与文件增删改；块 AST 与增量解析 |
| 编辑层 | `pl-edit`、`pl-highlight`、`pl-search`、`pl-clipboard` | 编辑事务与撤销/重做；语法高亮；文本搜索；剪贴板读写 |
| 视图层 | `pl-view`、`pl-ui`、`pl-theme` | 主视图（源码/分屏/WYSIWYG、日历、日志）、侧边栏/标签页/聊天/对话框、主题令牌 |
| 入口 | `pl-app` | 二进制程序 `Plumark`、事件分发、自动保存、后台 Agent 轮询 |
| 扩展 | `pl-emoji`、`pl-math`、`pl-agent`、`pl-command`、`pl-keymap`、`pl-plugin`、`pl-sync` | 表情数据；LaTeX 数学排版；本地 Agent 运行时与工具；命令/快捷键/插件/同步的骨架 |

其中 `pl-doc`、`pl-command`、`pl-keymap`、`pl-plugin` 和 `pl-sync` 目前只是包含 TODO 占位符的骨架 crate。

### 运行循环

`rr-shell` 持有 `winit` 事件循环。应用只需实现 `App` trait 的两个方法：

- `draw(&self, frame, focus)`——只读，向 `Frame` 输出绘制命令并注册命中区域。
- `event(&mut self, event, focus, hit)`——唯一可以修改状态的地方。

事件（指针、滚轮、键盘、IME、窗口尺寸变化）更新 `AppState` 并设置脏标记，随后 `RedrawRequested` 触发整帧重绘。绘制命令经过字形整形后光栅化到 CPU 像素缓冲，再由平台 surface 呈现。命中区域、布局、字形和语法高亮通过版本键跨帧缓存。脏矩形会被记录，但尚未启用局部呈现。

## 平台支持

Plumark 定位为跨平台应用，计划完整支持三大桌面平台：

| 平台 | Surface 后端 | 系统集成 | 状态 |
| --- | --- | --- | --- |
| Windows | `softbuffer` | `windows` / `windows-sys` | 已实现，可运行 |
| macOS | `IOSurface` | `objc2-*` | 计划中 |
| Linux | Wayland / X11 | `zbus` / `wayland-*` / `x11-dl` | 计划中 |

## 快速开始

环境要求：较新的稳定版 Rust 工具链。Plumark 的目标平台是 Windows、macOS 和 Linux；当前可运行的是 Windows 后端，macOS 和 Linux 支持在路线图中。

```bash
# 构建工作区中的所有 crate
cargo build --workspace

# 启动 Plumark（Windows 下二进制文件为 Plumark.exe）
cargo run -p pl-app --release

# 启动引擎演示程序（文本、按钮、输入框、点击计数器）
cargo run -p rr-examples --bin minimal_windows
```

验证命令：

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
```

所有测试都是 `src/` 下的内联 `#[cfg(test)]` 模块；没有 `tests/` 目录，也没有 CI 工作流。

## 存储位置

- 笔记默认存放在可执行文件旁的 `notes` 目录；笔记库根目录可在设置中修改。
- 统一的全局设置写入可执行文件旁的 `config/settings.json`。
- 每个笔记库的会话状态、工作区校验信息和聊天历史存放在 `config/sessions/<vault-key>/` 下。
- 不使用数据库——所有持久化都是直接文件 I/O 加 JSON。

## 当前限制

- 跨平台（Windows、macOS、Linux）是项目目标；当前仅 Windows 后端可运行。macOS（`IOSurface`/`objc2-*`）和 Linux（Wayland/X11）后端按计划实现。
- 整帧重绘；脏矩形虽被记录，但未用于局部呈现。
- 复杂的双向文本和富文本 span 尚未实现。
- `pl-doc`、`pl-command`、`pl-keymap`、`pl-plugin`、`pl-sync`、`rr-macros`、`rr-debug` 和 `rr-anim` 仍是骨架。
- `AppState` 中的文档模型是内存态的；设计文档中的 `Rope` 文档模型尚未接入。

## 路线图

1. 搭建工作区骨架和最小的 `winit` + `softbuffer` 窗口，Windows 优先。*（已完成）*
2. 完善 RustRaster 光栅化管线和跨帧缓存。*（已完成）*
3. Plumark 文档模型、块级 Markdown 解析、编辑事务和 WYSIWYG 视图。*（进行中）*
4. 搜索、表情、国际化和笔记本文件管理。*（基本完成）*
5. 完整支持 Windows、macOS、Linux 三大桌面平台。*（计划中）*

## 许可证

MIT
