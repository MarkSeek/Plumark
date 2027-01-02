//! Stable widget Ids: hit regions are registered during drawing and dispatch uses these constants during events.

use rr_core::WidgetId;

const SIDEBAR_BASE: u64 = 100;
const TAB_BASE: u64 = 200;
const TAB_CLOSE_BASE: u64 = 300;

pub const EDITOR: WidgetId = WidgetId::new(400);
pub const CHAT_INPUT: WidgetId = WidgetId::new(401);
pub const CHAT_SEND: WidgetId = WidgetId::new(402);
/// Drag handle on the top edge of the chat input box, used to resize it.
pub const CHAT_INPUT_RESIZER: WidgetId = WidgetId::new(406);
pub const MODE_TOGGLE: WidgetId = WidgetId::new(403);
pub const DOC_SCROLL: WidgetId = WidgetId::new(404);
pub const CHAT_SCROLL: WidgetId = WidgetId::new(405);
pub const SIDEBAR_SPLITTER: WidgetId = WidgetId::new(408);
pub const CHAT_SPLITTER: WidgetId = WidgetId::new(409);
pub const SIDEBAR_TOGGLE: WidgetId = WidgetId::new(410);
pub const CHAT_TOGGLE: WidgetId = WidgetId::new(411);
/// WYSIWYG editing area (shared by single-pane mode and the right pane of Split mode).
pub const WYSIWYG_PANE: WidgetId = WidgetId::new(418);
/// Scrollbar of the WYSIWYG editing area.
pub const WYSIWYG_SCROLL: WidgetId = WidgetId::new(419);
/// Vertical splitter in the center column in Split mode.
pub const SPLIT_DIVIDER: WidgetId = WidgetId::new(420);
/// Scrollbar of the sidebar file tree.
pub const TREE_SCROLL: WidgetId = WidgetId::new(421);
/// Inline naming input box in the file tree.
pub const TREE_EDIT: WidgetId = WidgetId::new(422);
/// Expand/collapse button for the MEMORY group heading.
pub const TREE_GROUP_TOGGLE: WidgetId = WidgetId::new(423);
/// "Open Folder" button in the empty state when no folder is open.
pub const OPEN_FOLDER: WidgetId = WidgetId::new(424);
/// More button on the right of the tab bar.
pub const TAB_MORE: WidgetId = WidgetId::new(425);
/// Id range for the action buttons on the right of the Vault heading row, in the same order as the buttons in `pl_ui::sidebar`.
const VAULT_ACTION_BASE: u64 = 440;
pub const VAULT_NEW_FILE: WidgetId = WidgetId::new(VAULT_ACTION_BASE);
pub const VAULT_NEW_FOLDER: WidgetId = WidgetId::new(VAULT_ACTION_BASE + 1);
pub const VAULT_REFRESH: WidgetId = WidgetId::new(VAULT_ACTION_BASE + 2);
pub const VAULT_COLLAPSE: WidgetId = WidgetId::new(VAULT_ACTION_BASE + 3);
pub const VAULT_CLOSE_FOLDER: WidgetId = WidgetId::new(VAULT_ACTION_BASE + 4);
pub const VAULT_ACTIONS: [WidgetId; 5] = [
    VAULT_NEW_FILE,
    VAULT_NEW_FOLDER,
    VAULT_REFRESH,
    VAULT_COLLAPSE,
    VAULT_CLOSE_FOLDER,
];
/// Journals virtual aggregation page and its scrollbar.
pub const JOURNALS_PANE: WidgetId = WidgetId::new(426);
pub const JOURNALS_SCROLL: WidgetId = WidgetId::new(427);
/// Calendar virtual page and its navigation buttons.
pub const CALENDAR_PANE: WidgetId = WidgetId::new(428);
pub const CALENDAR_PREV_MONTH: WidgetId = WidgetId::new(510);
pub const CALENDAR_NEXT_MONTH: WidgetId = WidgetId::new(511);
pub const CALENDAR_TODAY: WidgetId = WidgetId::new(512);
/// Ctrl+P search dialog: dialog body, input box, case toggle, and close button.
pub const SEARCH_DIALOG: WidgetId = WidgetId::new(1103);
pub const SEARCH_INPUT: WidgetId = WidgetId::new(1100);
pub const SEARCH_CASE_TOGGLE: WidgetId = WidgetId::new(1101);
pub const SEARCH_CLOSE: WidgetId = WidgetId::new(1102);
/// Scrollbar of the Ctrl+P search dialog's results list.
pub const SEARCH_SCROLL: WidgetId = WidgetId::new(1104);
/// Ctrl+, settings panel: search box, close button, and scrollbar.
pub const SETTINGS_SEARCH_INPUT: WidgetId = WidgetId::new(1110);
pub const SETTINGS_CLOSE: WidgetId = WidgetId::new(1111);
pub const SETTINGS_SCROLL: WidgetId = WidgetId::new(1170);
/// Chat page inline history view: search box, list scrollbar, and session entries.
/// Id ranges avoid search results (1200000-1210000), Related documents (1400-1600), and chat messages (2100-3100).
pub const CHAT_HISTORY_SEARCH_INPUT: WidgetId = WidgetId::new(3200);
pub const CHAT_HISTORY_SCROLL: WidgetId = WidgetId::new(3201);
const CHAT_HISTORY_ENTRY_BASE: u64 = 3210;
const CHAT_HISTORY_ENTRY_END: u64 = 3310;
pub fn chat_history_entry(index: usize) -> WidgetId {
    WidgetId::new(CHAT_HISTORY_ENTRY_BASE + index as u64)
}
pub fn chat_history_entry_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CHAT_HISTORY_ENTRY_BASE, CHAT_HISTORY_ENTRY_END)
}
/// Three text input fields in the AI category of the settings panel.
pub const SETTINGS_LLM_BASE_URL: WidgetId = WidgetId::new(1193);
pub const SETTINGS_LLM_API_KEY: WidgetId = WidgetId::new(1194);
pub const SETTINGS_LLM_MODEL: WidgetId = WidgetId::new(1195);

/// Id of the LLM text input field corresponding to a setting.
pub fn settings_llm_input(id: crate::settings::SettingId) -> WidgetId {
    match id {
        crate::settings::SettingId::LlmBaseUrl => SETTINGS_LLM_BASE_URL,
        crate::settings::SettingId::LlmApiKey => SETTINGS_LLM_API_KEY,
        crate::settings::SettingId::LlmModel => SETTINGS_LLM_MODEL,
        _ => SETTINGS_SEARCH_INPUT,
    }
}
pub const SOURCE_TOOL: WidgetId = WidgetId::new(412);
pub const BLOCKS_TOOL: WidgetId = WidgetId::new(413);
pub const SPLIT_TOOL: WidgetId = WidgetId::new(414);
pub const SETTINGS_TOOL: WidgetId = WidgetId::new(415);
pub const CHAT_NEW: WidgetId = WidgetId::new(416);
pub const CHAT_SETTINGS: WidgetId = WidgetId::new(417);
/// Session-history button in the top-right of the Chat page.
pub const CHAT_HISTORY: WidgetId = WidgetId::new(435);
/// Mode-switch button in the lower row of the chat input box: Q&A / Agent.
pub const CHAT_MODE_TOGGLE: WidgetId = WidgetId::new(430);
/// Mode selection menu entries: index 0 is Q&A, index 1 is Agent.
const CHAT_MODE_MENU_BASE: u64 = 432;
const CHAT_MODE_MENU_END: u64 = 434;
pub fn chat_mode_menu(index: usize) -> WidgetId {
    WidgetId::new(CHAT_MODE_MENU_BASE + index as u64)
}
pub fn chat_mode_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CHAT_MODE_MENU_BASE, CHAT_MODE_MENU_END)
}
/// Shared collapse toggle for tool-action lists in chat replies.
pub const CHAT_TOOLS_TOGGLE: WidgetId = WidgetId::new(431);
/// Chat/Related tabs at the top of the right column.
pub const CHAT_TAB: WidgetId = WidgetId::new(1600);
pub const RELATED_TAB: WidgetId = WidgetId::new(1601);
/// Collapse toggle for the BACKLINKS group on the Related page.
pub const RELATED_BACKLINKS_TOGGLE: WidgetId = WidgetId::new(1602);
/// Collapse toggle for the OUTLINKS group on the Related page.
pub const RELATED_OUTLINKS_TOGGLE: WidgetId = WidgetId::new(1603);
/// Collapse toggle for the OUTLINE group on the Related page.
pub const RELATED_OUTLINE_TOGGLE: WidgetId = WidgetId::new(1604);
/// Collapse toggle for the TASKS group on the Related page.
pub const RELATED_TASKS_TOGGLE: WidgetId = WidgetId::new(1605);
pub const WINDOW_MINIMIZE: WidgetId = WidgetId::new(500);
pub const WINDOW_MAXIMIZE: WidgetId = WidgetId::new(501);
pub const WINDOW_CLOSE: WidgetId = WidgetId::new(502);
/// Custom title bar body: pressing it drags the window, double-clicking toggles maximize.
pub const TITLE_BAR: WidgetId = WidgetId::new(570);
/// Eight-direction resize handles for the borderless window.
pub const RESIZE_TOP: WidgetId = WidgetId::new(571);
pub const RESIZE_BOTTOM: WidgetId = WidgetId::new(572);
pub const RESIZE_LEFT: WidgetId = WidgetId::new(573);
pub const RESIZE_RIGHT: WidgetId = WidgetId::new(574);
pub const RESIZE_TOP_LEFT: WidgetId = WidgetId::new(575);
pub const RESIZE_TOP_RIGHT: WidgetId = WidgetId::new(576);
pub const RESIZE_BOTTOM_LEFT: WidgetId = WidgetId::new(577);
pub const RESIZE_BOTTOM_RIGHT: WidgetId = WidgetId::new(578);

/// Id range for Related list items, in the same order as `AppState::related_items()`.
const RELATED_DOC_BASE: u64 = 1400;
const RELATED_DOC_END: u64 = 1600;
/// Id range for OUTLINE/TASKS entries on the Related page, ordered as heading rows followed by task rows.
const RELATED_DETAIL_BASE: u64 = 1650;
const RELATED_DETAIL_END: u64 = 100_000;
/// Id range for context-menu items, in the same order as the entries in `pl_ui::context_menu`.
/// Id range for file-tree rows, in the same order as `AppState::visible_tree_rows`.
const FILE_TREE_BASE: u64 = 700;
const FILE_TREE_END: u64 = 900;
/// Id range for the sticky (pinned) ancestor folder rows at the top of the file-tree viewport,
/// indexed by stacking slot from the top; slots match `AppState::sticky_tree_rows` order.
const TREE_STICKY_BASE: u64 = 445;
const TREE_STICKY_END: u64 = 461;
const CONTEXT_MENU_BASE: u64 = 600;
pub const CONTEXT_MENU_UNDO: WidgetId = WidgetId::new(CONTEXT_MENU_BASE);
pub const CONTEXT_MENU_REDO: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 1);
pub const CONTEXT_MENU_CUT: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 2);
pub const CONTEXT_MENU_COPY: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 3);
pub const CONTEXT_MENU_PASTE: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 4);
pub const CONTEXT_MENU_DELETE: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 5);
pub const CONTEXT_MENU_SELECT_ALL: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 6);
pub const CONTEXT_MENU_ORDERED_LIST: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 7);
pub const CONTEXT_MENU_UNORDERED_LIST: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 8);
pub const CONTEXT_MENU_TASK_LIST: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 9);
/// Ids for the table operations shown in place of the list items when the menu opens over a table.
pub const CONTEXT_MENU_INSERT_ROW_ABOVE: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 10);
pub const CONTEXT_MENU_INSERT_ROW_BELOW: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 11);
pub const CONTEXT_MENU_INSERT_COLUMN_LEFT: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 12);
pub const CONTEXT_MENU_INSERT_COLUMN_RIGHT: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 13);
pub const CONTEXT_MENU_DELETE_ROW: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 14);
pub const CONTEXT_MENU_DELETE_COLUMN: WidgetId = WidgetId::new(CONTEXT_MENU_BASE + 15);
pub const CONTEXT_MENU_TABLE_ITEMS: [WidgetId; 6] = [
    CONTEXT_MENU_INSERT_ROW_ABOVE,
    CONTEXT_MENU_INSERT_ROW_BELOW,
    CONTEXT_MENU_INSERT_COLUMN_LEFT,
    CONTEXT_MENU_INSERT_COLUMN_RIGHT,
    CONTEXT_MENU_DELETE_ROW,
    CONTEXT_MENU_DELETE_COLUMN,
];
/// Id range for floating selection-toolbar buttons, in the same order as the buttons in `pl_ui::selection_toolbar`.
const SELECTION_TOOLBAR_BASE: u64 = 620;
pub const SELECTION_TOOL_BOLD: WidgetId = WidgetId::new(SELECTION_TOOLBAR_BASE);
pub const SELECTION_TOOL_ITALIC: WidgetId = WidgetId::new(SELECTION_TOOLBAR_BASE + 1);
pub const SELECTION_TOOL_STRIKE: WidgetId = WidgetId::new(SELECTION_TOOLBAR_BASE + 2);
pub const SELECTION_TOOL_CODE: WidgetId = WidgetId::new(SELECTION_TOOLBAR_BASE + 3);
pub const SELECTION_TOOL_LINK: WidgetId = WidgetId::new(SELECTION_TOOLBAR_BASE + 4);
/// Id range for floating link-toolbar buttons, in the same order as `pl_ui::link::LABELS`.
const LINK_TOOLBAR_BASE: u64 = 630;
pub const LINK_TOOLBAR_OPEN: WidgetId = WidgetId::new(LINK_TOOLBAR_BASE);
pub const LINK_TOOLBAR_EDIT: WidgetId = WidgetId::new(LINK_TOOLBAR_BASE + 1);
pub const LINK_TOOLBAR_COPY: WidgetId = WidgetId::new(LINK_TOOLBAR_BASE + 2);
pub const LINK_TOOLBAR_REMOVE: WidgetId = WidgetId::new(LINK_TOOLBAR_BASE + 3);
pub const LINK_TOOLBAR_ITEMS: [WidgetId; 4] = [
    LINK_TOOLBAR_OPEN,
    LINK_TOOLBAR_EDIT,
    LINK_TOOLBAR_COPY,
    LINK_TOOLBAR_REMOVE,
];
/// Id range for menu items popped up by a block drag handle, in the same order as `pl_ui::block_handle::LABELS`.
const BLOCK_MENU_BASE: u64 = 640;
pub const BLOCK_MENU_CONVERT: WidgetId = WidgetId::new(BLOCK_MENU_BASE);
pub const BLOCK_MENU_DELETE: WidgetId = WidgetId::new(BLOCK_MENU_BASE + 1);
pub const BLOCK_MENU_DUPLICATE: WidgetId = WidgetId::new(BLOCK_MENU_BASE + 2);
pub const BLOCK_MENU_ADD_BELOW: WidgetId = WidgetId::new(BLOCK_MENU_BASE + 3);
pub const BLOCK_MENU_ITEMS: [WidgetId; 4] = [
    BLOCK_MENU_CONVERT,
    BLOCK_MENU_DELETE,
    BLOCK_MENU_DUPLICATE,
    BLOCK_MENU_ADD_BELOW,
];
/// Id range for "Convert to" submenu items, in the same order as `pl_ui::block_handle::CONVERT_LABELS`.
const BLOCK_CONVERT_BASE: u64 = 650;
pub const BLOCK_CONVERT_PARAGRAPH: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE);
pub const BLOCK_CONVERT_HEADING_1: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 1);
pub const BLOCK_CONVERT_HEADING_2: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 2);
pub const BLOCK_CONVERT_HEADING_3: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 3);
pub const BLOCK_CONVERT_BULLET: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 4);
pub const BLOCK_CONVERT_ORDERED: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 5);
pub const BLOCK_CONVERT_TASK: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 6);
pub const BLOCK_CONVERT_QUOTE: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 7);
pub const BLOCK_CONVERT_CODE: WidgetId = WidgetId::new(BLOCK_CONVERT_BASE + 8);
pub const BLOCK_CONVERT_ITEMS: [WidgetId; 9] = [
    BLOCK_CONVERT_PARAGRAPH,
    BLOCK_CONVERT_HEADING_1,
    BLOCK_CONVERT_HEADING_2,
    BLOCK_CONVERT_HEADING_3,
    BLOCK_CONVERT_BULLET,
    BLOCK_CONVERT_ORDERED,
    BLOCK_CONVERT_TASK,
    BLOCK_CONVERT_QUOTE,
    BLOCK_CONVERT_CODE,
];
/// Link-edit dialog: dialog body, text/address input fields, and save/cancel buttons.
pub const LINK_DIALOG: WidgetId = WidgetId::new(1180);
pub const LINK_DIALOG_LABEL_INPUT: WidgetId = WidgetId::new(1181);
pub const LINK_DIALOG_DESTINATION_INPUT: WidgetId = WidgetId::new(1182);
pub const LINK_DIALOG_SAVE: WidgetId = WidgetId::new(1183);
pub const LINK_DIALOG_CANCEL: WidgetId = WidgetId::new(1184);
/// Id range for file-tree context-menu items, in the same order as `pl_ui::tree_menu::LABELS`.
const TREE_MENU_BASE: u64 = 900;
pub const TREE_MENU_NEW_FILE: WidgetId = WidgetId::new(TREE_MENU_BASE);
pub const TREE_MENU_NEW_FOLDER: WidgetId = WidgetId::new(TREE_MENU_BASE + 1);
pub const TREE_MENU_RENAME: WidgetId = WidgetId::new(TREE_MENU_BASE + 2);
pub const TREE_MENU_DELETE: WidgetId = WidgetId::new(TREE_MENU_BASE + 3);
pub const TREE_MENU_ITEMS: [WidgetId; 4] = [
    TREE_MENU_NEW_FILE,
    TREE_MENU_NEW_FOLDER,
    TREE_MENU_RENAME,
    TREE_MENU_DELETE,
];
pub const CONTEXT_MENU_ITEMS: [WidgetId; 10] = [
    CONTEXT_MENU_UNDO,
    CONTEXT_MENU_REDO,
    CONTEXT_MENU_CUT,
    CONTEXT_MENU_COPY,
    CONTEXT_MENU_PASTE,
    CONTEXT_MENU_DELETE,
    CONTEXT_MENU_SELECT_ALL,
    CONTEXT_MENU_ORDERED_LIST,
    CONTEXT_MENU_UNORDERED_LIST,
    CONTEXT_MENU_TASK_LIST,
];
pub const SELECTION_TOOL_ITEMS: [WidgetId; 5] = [
    SELECTION_TOOL_BOLD,
    SELECTION_TOOL_ITALIC,
    SELECTION_TOOL_STRIKE,
    SELECTION_TOOL_CODE,
    SELECTION_TOOL_LINK,
];
/// Id range for tab-bar "more" menu items, in the same order as `AppState::tabs`.
const TAB_MENU_BASE: u64 = 1000;
const TAB_MENU_END: u64 = 1100;
/// Id range for tab context-menu items, in the same order as `pl_ui::chrome::TAB_CONTEXT_MENU_LABELS`.
const TAB_CONTEXT_MENU_BASE: u64 = 60;
pub const TAB_CONTEXT_MENU_CLOSE: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE);
pub const TAB_CONTEXT_MENU_CLOSE_ALL: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE + 1);
pub const TAB_CONTEXT_MENU_CLOSE_OTHERS: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE + 2);
pub const TAB_CONTEXT_MENU_CLOSE_RIGHT: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE + 3);
pub const TAB_CONTEXT_MENU_CLOSE_LEFT: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE + 4);
pub const TAB_CONTEXT_MENU_COPY_RELATIVE: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE + 5);
pub const TAB_CONTEXT_MENU_COPY_PATH: WidgetId = WidgetId::new(TAB_CONTEXT_MENU_BASE + 6);
pub const TAB_CONTEXT_MENU_ITEMS: [WidgetId; 7] = [
    TAB_CONTEXT_MENU_CLOSE,
    TAB_CONTEXT_MENU_CLOSE_ALL,
    TAB_CONTEXT_MENU_CLOSE_OTHERS,
    TAB_CONTEXT_MENU_CLOSE_RIGHT,
    TAB_CONTEXT_MENU_CLOSE_LEFT,
    TAB_CONTEXT_MENU_COPY_RELATIVE,
    TAB_CONTEXT_MENU_COPY_PATH,
];
/// Id range for settings categories, in the same order as `SettingsCategory::ALL`.
const SETTINGS_CATEGORY_BASE: u64 = 1112;
/// Id range for settings rows, in the same order as `pl_core::settings::visible_rows`.
const SETTINGS_ROW_BASE: u64 = 1120;
/// Id range for numeric stepper buttons: minus and plus correspond to the setting row index.
const SETTINGS_STEP_MINUS_BASE: u64 = 1140;
const SETTINGS_STEP_PLUS_BASE: u64 = 1150;
/// Id range for search-result items, in the same order as `SearchState::hits`.
const SEARCH_RESULT_BASE: u64 = 1_200_000;
const SEARCH_RESULT_END: u64 = 1_210_000;
/// Id range for calendar date cells, in the same order as `CalendarLayout::cells`.
const CALENDAR_DAY_BASE: u64 = 520;
const CALENDAR_DAY_END: u64 = 570;
/// Id range for visible task rows in a calendar cell: `base + cell index * stride + row index`.
/// Kept separate from the Related detail and checkbox Id ranges so drag hits do not leak into other lists.
const CALENDAR_TASK_BASE: u64 = 300_000;
const CALENDAR_TASK_END: u64 = 400_000;
const CALENDAR_TASK_STRIDE: u64 = 32;
/// Emoji picker: dialog body, search box, and close button.
pub const EMOJI_DIALOG: WidgetId = WidgetId::new(1190);
pub const EMOJI_SEARCH_INPUT: WidgetId = WidgetId::new(1191);
pub const EMOJI_CLOSE: WidgetId = WidgetId::new(1192);
/// Id range for emoji grid items, in the same order as the results of `pl_emoji::search`.
const EMOJI_ITEM_BASE: u64 = 2000;
const EMOJI_ITEM_END: u64 = 2100;
/// Id range for chat message bodies, with the offset being the message index in `chat_messages`.
const CHAT_MESSAGE_BASE: u64 = 2100;
const CHAT_MESSAGE_END: u64 = 3100;
/// Id range for task checkboxes, with the offset being the byte position of the corresponding task line in the source.
const TASK_CHECKBOX_BASE: u64 = 100_000;
/// Upper bound of the task-checkbox Id range, adjoining the calendar task range; prevents larger Ids from being mistaken for checkboxes.
const TASK_CHECKBOX_END: u64 = 300_000;
/// Id range for fold toggles on HTML `<details>` summary lines, with the offset being the source position of the `<details>` tag.
const DETAILS_TOGGLE_BASE: u64 = 400_000;
const DETAILS_TOGGLE_END: u64 = 500_000;
/// Id range for drag handles on the left of blocks, with the offset being the block's starting byte position in the source.
const BLOCK_HANDLE_BASE: u64 = 500_000;
const BLOCK_HANDLE_END: u64 = 600_000;
/// Id range for code-block language selectors, with the offset being the block's starting byte position in the source.
const CODE_LANGUAGE_BASE: u64 = 600_000;
const CODE_LANGUAGE_END: u64 = 700_000;
/// Id range for code-block copy buttons, with the offset being the block's starting byte position in the source.
const CODE_COPY_BASE: u64 = 700_000;
const CODE_COPY_END: u64 = 800_000;
/// Id range for code-block language menu items, indexed in the same order as `pl_ui::code_block::LANGUAGES`.
const CODE_LANGUAGE_MENU_BASE: u64 = 800_000;
const CODE_LANGUAGE_MENU_END: u64 = 810_000;
/// Id range for hovering the body of a code block; clicks still edit the WYSIWYG document.
const CODE_BLOCK_HOVER_BASE: u64 = 900_000;
const CODE_BLOCK_HOVER_END: u64 = 1_000_000;
/// Id range for footnote jumps, with the offset being the target byte position in the source.
const FOOTNOTE_JUMP_BASE: u64 = 1_000_000;
const FOOTNOTE_JUMP_END: u64 = 1_100_000;
/// Slash-command menu: popup body, item list scrollbar, and selectable block rows.
pub const SLASH_MENU: WidgetId = WidgetId::new(3400);
pub const SLASH_MENU_SCROLL: WidgetId = WidgetId::new(3401);
const SLASH_ITEM_BASE: u64 = 3410;
const SLASH_ITEM_END: u64 = 3510;
pub fn slash_item(index: usize) -> WidgetId {
    WidgetId::new(SLASH_ITEM_BASE + index as u64)
}
pub fn slash_item_index(id: WidgetId) -> Option<usize> {
    parse_index(id, SLASH_ITEM_BASE, SLASH_ITEM_END)
}

pub fn sidebar_doc(index: usize) -> WidgetId {
    WidgetId::new(SIDEBAR_BASE + index as u64)
}

pub fn tree_node(index: usize) -> WidgetId {
    WidgetId::new(FILE_TREE_BASE + index as u64)
}

/// Sticky Id of the pinned ancestor folder row at the given stacking slot from the top.
pub fn tree_sticky(slot: usize) -> WidgetId {
    WidgetId::new(TREE_STICKY_BASE + slot as u64)
}

pub fn tab(index: usize) -> WidgetId {
    WidgetId::new(TAB_BASE + index as u64)
}

pub fn tab_close(index: usize) -> WidgetId {
    WidgetId::new(TAB_CLOSE_BASE + index as u64)
}

pub fn tab_menu(index: usize) -> WidgetId {
    WidgetId::new(TAB_MENU_BASE + index as u64)
}

pub fn search_result(index: usize) -> WidgetId {
    WidgetId::new(
        SEARCH_RESULT_BASE
            + index.min((SEARCH_RESULT_END - SEARCH_RESULT_BASE - 1) as usize) as u64,
    )
}

pub fn emoji_item(index: usize) -> WidgetId {
    WidgetId::new(
        EMOJI_ITEM_BASE + index.min((EMOJI_ITEM_END - EMOJI_ITEM_BASE - 1) as usize) as u64,
    )
}

pub fn emoji_item_index(id: WidgetId) -> Option<usize> {
    parse_index(id, EMOJI_ITEM_BASE, EMOJI_ITEM_END)
}

/// Stable Id of a settings-category button.
pub fn settings_category(index: usize) -> WidgetId {
    WidgetId::new(SETTINGS_CATEGORY_BASE + index as u64)
}

/// Stable Id of a settings row, indexed by the currently visible settings row.
pub fn settings_row(index: usize) -> WidgetId {
    WidgetId::new(SETTINGS_ROW_BASE + index as u64)
}

pub fn settings_step_minus(index: usize) -> WidgetId {
    WidgetId::new(SETTINGS_STEP_MINUS_BASE + index as u64)
}

pub fn settings_step_plus(index: usize) -> WidgetId {
    WidgetId::new(SETTINGS_STEP_PLUS_BASE + index as u64)
}

pub fn calendar_day(index: usize) -> WidgetId {
    WidgetId::new(CALENDAR_DAY_BASE + index as u64)
}

/// Stable Id of a task row in a calendar cell; row indices start at 0 within each cell.
pub fn calendar_task(cell: usize, row: usize) -> WidgetId {
    let row = row.min((CALENDAR_TASK_STRIDE - 1) as usize) as u64;
    WidgetId::new(CALENDAR_TASK_BASE + cell as u64 * CALENDAR_TASK_STRIDE + row)
}

/// Parse the date-cell index and row index of a task row from a stable Id.
pub fn calendar_task_index(id: WidgetId) -> Option<(usize, usize)> {
    if id.0 >= CALENDAR_TASK_BASE && id.0 < CALENDAR_TASK_END {
        let offset = id.0 - CALENDAR_TASK_BASE;
        Some((
            (offset / CALENDAR_TASK_STRIDE) as usize,
            (offset % CALENDAR_TASK_STRIDE) as usize,
        ))
    } else {
        None
    }
}

/// Stable Id of a Related list item.
pub fn related_doc(index: usize) -> WidgetId {
    WidgetId::new(RELATED_DOC_BASE + index as u64)
}

/// Stable Id of an OUTLINE/TASKS entry on the Related page, indexed with heading rows first and task rows after.
pub fn related_detail_row(index: usize) -> WidgetId {
    WidgetId::new(
        RELATED_DETAIL_BASE
            + index.min((RELATED_DETAIL_END - RELATED_DETAIL_BASE - 1) as usize) as u64,
    )
}

/// Parse the index of a Related page OUTLINE/TASKS entry from a stable Id.
pub fn related_detail_row_index(id: WidgetId) -> Option<usize> {
    parse_index(id, RELATED_DETAIL_BASE, RELATED_DETAIL_END)
}

/// Generate a stable checkbox Id from a task line's source offset.
pub fn task_checkbox(source: usize) -> WidgetId {
    WidgetId::new(TASK_CHECKBOX_BASE + source as u64)
}

/// Generate a fold-toggle Id from the source offset of a `<details>` tag.
pub fn details_toggle(source: usize) -> WidgetId {
    WidgetId::new(DETAILS_TOGGLE_BASE + source as u64)
}

/// Generate a stable drag-handle Id from a block's starting source offset.
pub fn block_handle(source: usize) -> WidgetId {
    WidgetId::new(BLOCK_HANDLE_BASE + source as u64)
}

/// Generate a stable language-selector Id from a code block's starting source offset.
pub fn code_language_toggle(source: usize) -> WidgetId {
    WidgetId::new(CODE_LANGUAGE_BASE + source as u64)
}

/// Generate a stable copy-button Id from a code block's starting source offset.
pub fn code_copy(source: usize) -> WidgetId {
    WidgetId::new(CODE_COPY_BASE + source as u64)
}

/// Generate the Id of a language menu item from its index.
pub fn code_language_menu(index: usize) -> WidgetId {
    WidgetId::new(CODE_LANGUAGE_MENU_BASE + index as u64)
}

/// Generate a stable hover Id from a code block's starting source offset.
pub fn code_block_hover(source: usize) -> WidgetId {
    WidgetId::new(CODE_BLOCK_HOVER_BASE + source as u64)
}

/// Generate a footnote jump Id from the target byte offset in the source.
pub fn footnote_jump(target: usize) -> WidgetId {
    let offset = target as u64;
    WidgetId::new(FOOTNOTE_JUMP_BASE + offset.min(FOOTNOTE_JUMP_END - FOOTNOTE_JUMP_BASE - 1))
}

/// Parse the target byte offset from a footnote jump Id.
pub fn footnote_jump_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= FOOTNOTE_JUMP_BASE && id.0 < FOOTNOTE_JUMP_END)
        .then(|| (id.0 - FOOTNOTE_JUMP_BASE) as usize)
}

fn parse_index(id: WidgetId, base: u64, end: u64) -> Option<usize> {
    if id.0 >= base && id.0 < end {
        Some((id.0 - base) as usize)
    } else {
        None
    }
}

/// Parse a sidebar entry index from a stable Id.
pub fn sidebar_doc_index(id: WidgetId) -> Option<usize> {
    parse_index(id, SIDEBAR_BASE, TAB_BASE)
}

/// Parse a file-tree row index from a stable Id.
pub fn tree_node_index(id: WidgetId) -> Option<usize> {
    parse_index(id, FILE_TREE_BASE, FILE_TREE_END)
}

/// Parse the sticky stacking slot from a stable sticky-row Id.
pub fn tree_sticky_slot(id: WidgetId) -> Option<usize> {
    parse_index(id, TREE_STICKY_BASE, TREE_STICKY_END)
}

/// Parse the index of a Vault row action button from a stable Id.
pub fn vault_action_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        VAULT_ACTION_BASE,
        VAULT_ACTION_BASE + VAULT_ACTIONS.len() as u64,
    )
}

/// Parse a file-tree context-menu item index from a stable Id.
pub fn tree_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        TREE_MENU_BASE,
        TREE_MENU_BASE + TREE_MENU_ITEMS.len() as u64,
    )
}

/// Parse a tab index from a stable Id.
pub fn tab_index(id: WidgetId) -> Option<usize> {
    parse_index(id, TAB_BASE, TAB_CLOSE_BASE)
}

/// Parse the tab index corresponding to a close button from a stable Id.
pub fn tab_close_index(id: WidgetId) -> Option<usize> {
    parse_index(id, TAB_CLOSE_BASE, EDITOR.0)
}

/// Parse a tab-bar "more" menu item index from a stable Id.
pub fn tab_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(id, TAB_MENU_BASE, TAB_MENU_END)
}

/// Parse a tab context-menu item index from a stable Id.
pub fn tab_context_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        TAB_CONTEXT_MENU_BASE,
        TAB_CONTEXT_MENU_BASE + TAB_CONTEXT_MENU_ITEMS.len() as u64,
    )
}

/// Parse a search-result index from a stable Id; with no query it is reused as a recent-file row index.
pub fn search_result_index(id: WidgetId) -> Option<usize> {
    parse_index(id, SEARCH_RESULT_BASE, SEARCH_RESULT_END)
}

/// Stable Id of a chat message body, with the offset being the message index.
pub fn chat_message(index: usize) -> WidgetId {
    WidgetId::new(CHAT_MESSAGE_BASE + index.min(999) as u64)
}

/// Parse a chat message index from a stable Id.
pub fn chat_message_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CHAT_MESSAGE_BASE, CHAT_MESSAGE_END)
}

/// Parse a settings-category index from a stable Id.
pub fn settings_category_index(id: WidgetId) -> Option<usize> {
    parse_index(id, SETTINGS_CATEGORY_BASE, SETTINGS_ROW_BASE)
}

/// Parse a settings-row index from a stable Id.
pub fn settings_row_index(id: WidgetId) -> Option<usize> {
    parse_index(id, SETTINGS_ROW_BASE, SETTINGS_STEP_MINUS_BASE)
}

/// Parse the settings-row index and direction of a stepper button from a stable Id.
pub fn settings_step_index(id: WidgetId) -> Option<(usize, i32)> {
    if let Some(index) = parse_index(id, SETTINGS_STEP_MINUS_BASE, SETTINGS_STEP_PLUS_BASE) {
        return Some((index, -1));
    }
    parse_index(id, SETTINGS_STEP_PLUS_BASE, SETTINGS_SCROLL.0).map(|index| (index, 1))
}

/// Parse a calendar date-cell index from a stable Id.
pub fn calendar_day_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CALENDAR_DAY_BASE, CALENDAR_DAY_END)
}

/// Parse a Related list item index from a stable Id.
pub fn related_doc_index(id: WidgetId) -> Option<usize> {
    parse_index(id, RELATED_DOC_BASE, RELATED_DOC_END)
}

/// Parse a task line's source offset from a stable Id.
pub fn task_checkbox_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= TASK_CHECKBOX_BASE && id.0 < TASK_CHECKBOX_END)
        .then(|| (id.0 - TASK_CHECKBOX_BASE) as usize)
}

/// Parse the source offset corresponding to a `<details>` fold toggle from a stable Id.
pub fn details_toggle_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= DETAILS_TOGGLE_BASE && id.0 < DETAILS_TOGGLE_END)
        .then(|| (id.0 - DETAILS_TOGGLE_BASE) as usize)
}

/// Parse the source offset corresponding to a block handle from a stable Id.
pub fn block_handle_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= BLOCK_HANDLE_BASE && id.0 < BLOCK_HANDLE_END)
        .then(|| (id.0 - BLOCK_HANDLE_BASE) as usize)
}

/// Parse the source offset corresponding to a code-block language selector from a stable Id.
pub fn code_language_toggle_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= CODE_LANGUAGE_BASE && id.0 < CODE_LANGUAGE_END)
        .then(|| (id.0 - CODE_LANGUAGE_BASE) as usize)
}

/// Parse the source offset corresponding to a code-block copy button from a stable Id.
pub fn code_copy_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= CODE_COPY_BASE && id.0 < CODE_COPY_END).then(|| (id.0 - CODE_COPY_BASE) as usize)
}

/// Parse the index of a code-block language menu item from a stable Id.
pub fn code_language_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CODE_LANGUAGE_MENU_BASE, CODE_LANGUAGE_MENU_END)
}

/// Parse the source offset of a hovered code block from a stable Id.
pub fn code_block_hover_offset(id: WidgetId) -> Option<usize> {
    (id.0 >= CODE_BLOCK_HOVER_BASE && id.0 < CODE_BLOCK_HOVER_END)
        .then(|| (id.0 - CODE_BLOCK_HOVER_BASE) as usize)
}

/// Parse a block-menu item index from a stable Id.
pub fn block_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        BLOCK_MENU_BASE,
        BLOCK_MENU_BASE + BLOCK_MENU_ITEMS.len() as u64,
    )
}

/// Parse a "Convert to" submenu item index from a stable Id.
pub fn block_convert_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        BLOCK_CONVERT_BASE,
        BLOCK_CONVERT_BASE + BLOCK_CONVERT_ITEMS.len() as u64,
    )
}

/// Parse a context-menu item index from a stable Id.
pub fn context_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        CONTEXT_MENU_BASE,
        CONTEXT_MENU_BASE + CONTEXT_MENU_ITEMS.len() as u64 + CONTEXT_MENU_TABLE_ITEMS.len() as u64,
    )
}

/// Parse a selection-toolbar button index from a stable Id.
pub fn selection_toolbar_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        SELECTION_TOOLBAR_BASE,
        SELECTION_TOOLBAR_BASE + SELECTION_TOOL_ITEMS.len() as u64,
    )
}

/// Parse a link-toolbar button index from a stable Id.
pub fn link_toolbar_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        LINK_TOOLBAR_BASE,
        LINK_TOOLBAR_BASE + LINK_TOOLBAR_ITEMS.len() as u64,
    )
}

/// Stable Ids for the infinite canvas pane and its self-drawn toolbar (6000..7000).
pub const CANVAS_PANE: WidgetId = WidgetId::new(6000);

/// Index-encoded toolbar tool buttons, in the order of `pl_canvas::Tool::ALL`.
const CANVAS_TOOL_BASE: u64 = 6010;
const CANVAS_TOOL_END: u64 = 6020;
pub fn canvas_tool(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_TOOL_BASE + index as u64)
}
pub fn canvas_tool_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_TOOL_BASE, CANVAS_TOOL_END)
}

/// Index-encoded stroke/fill/width swatches.
const CANVAS_STROKE_BASE: u64 = 6030;
const CANVAS_STROKE_END: u64 = 6036;
const CANVAS_FILL_BASE: u64 = 6040;
const CANVAS_FILL_END: u64 = 6046;
const CANVAS_WIDTH_BASE: u64 = 6050;
const CANVAS_WIDTH_END: u64 = 6053;
pub fn canvas_stroke(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_STROKE_BASE + index as u64)
}
pub fn canvas_stroke_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_STROKE_BASE, CANVAS_STROKE_END)
}
pub fn canvas_fill(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_FILL_BASE + index as u64)
}
pub fn canvas_fill_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_FILL_BASE, CANVAS_FILL_END)
}
pub fn canvas_width(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_WIDTH_BASE + index as u64)
}
pub fn canvas_width_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_WIDTH_BASE, CANVAS_WIDTH_END)
}

/// Canvas toolbar action buttons.
pub const CANVAS_UNDO: WidgetId = WidgetId::new(6100);
pub const CANVAS_REDO: WidgetId = WidgetId::new(6101);
pub const CANVAS_DELETE: WidgetId = WidgetId::new(6102);
pub const CANVAS_DUPLICATE: WidgetId = WidgetId::new(6103);
pub const CANVAS_ZOOM_OUT: WidgetId = WidgetId::new(6104);
pub const CANVAS_ZOOM_IN: WidgetId = WidgetId::new(6105);
pub const CANVAS_FIT: WidgetId = WidgetId::new(6106);
pub const CANVAS_GRID: WidgetId = WidgetId::new(6107);
pub const CANVAS_SAVE_JSON: WidgetId = WidgetId::new(6108);
pub const CANVAS_LOAD_JSON: WidgetId = WidgetId::new(6109);
pub const CANVAS_EMBED: WidgetId = WidgetId::new(6110);

/// "Open in Canvas" button on an embedded `canvas` code block, encoded by block ordinal.
const CANVAS_EMBEDDED_BASE: u64 = 6200;
const CANVAS_EMBEDDED_END: u64 = 6400;
pub fn canvas_embedded(slot: usize) -> WidgetId {
    WidgetId::new(CANVAS_EMBEDDED_BASE + slot as u64)
}
pub fn canvas_embedded_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_EMBEDDED_BASE, CANVAS_EMBEDDED_END)
}

/// Property controls in the Related panel's Canvas settings card (6500..6600).
const CANVAS_PROP_STROKE_BASE: u64 = 6500;
const CANVAS_PROP_STROKE_END: u64 = 6506;
const CANVAS_PROP_FILL_BASE: u64 = 6510;
const CANVAS_PROP_FILL_END: u64 = 6516;
const CANVAS_PROP_WIDTH_BASE: u64 = 6520;
const CANVAS_PROP_WIDTH_END: u64 = 6523;
const CANVAS_PROP_DASH_BASE: u64 = 6530;
const CANVAS_PROP_DASH_END: u64 = 6533;
/// Index-encoded fill-style buttons, in the order of `pl_canvas::FillStyle::ALL`.
const CANVAS_PROP_FILL_STYLE_BASE: u64 = 6540;
const CANVAS_PROP_FILL_STYLE_END: u64 = 6543;
const CANVAS_PROP_CORNER_BASE: u64 = 6550;
const CANVAS_PROP_CORNER_END: u64 = 6552;

pub fn canvas_prop_stroke(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_PROP_STROKE_BASE + index as u64)
}
pub fn canvas_prop_stroke_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_PROP_STROKE_BASE, CANVAS_PROP_STROKE_END)
}
pub fn canvas_prop_fill(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_PROP_FILL_BASE + index as u64)
}
pub fn canvas_prop_fill_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_PROP_FILL_BASE, CANVAS_PROP_FILL_END)
}
pub fn canvas_prop_width(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_PROP_WIDTH_BASE + index as u64)
}
pub fn canvas_prop_width_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_PROP_WIDTH_BASE, CANVAS_PROP_WIDTH_END)
}
pub fn canvas_prop_dash(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_PROP_DASH_BASE + index as u64)
}
pub fn canvas_prop_dash_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_PROP_DASH_BASE, CANVAS_PROP_DASH_END)
}
pub fn canvas_prop_corner(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_PROP_CORNER_BASE + index as u64)
}
pub fn canvas_prop_corner_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_PROP_CORNER_BASE, CANVAS_PROP_CORNER_END)
}
pub fn canvas_prop_fill_style(index: usize) -> WidgetId {
    WidgetId::new(CANVAS_PROP_FILL_STYLE_BASE + index as u64)
}
pub fn canvas_prop_fill_style_index(id: WidgetId) -> Option<usize> {
    parse_index(id, CANVAS_PROP_FILL_STYLE_BASE, CANVAS_PROP_FILL_STYLE_END)
}

pub const CANVAS_PROP_OPACITY: WidgetId = WidgetId::new(6560);
pub const CANVAS_PROP_BACK: WidgetId = WidgetId::new(6570);
pub const CANVAS_PROP_BACKWARD: WidgetId = WidgetId::new(6571);
pub const CANVAS_PROP_FORWARD: WidgetId = WidgetId::new(6572);
pub const CANVAS_PROP_FRONT: WidgetId = WidgetId::new(6573);
pub const CANVAS_PROP_ACTION_DUPLICATE: WidgetId = WidgetId::new(6580);
pub const CANVAS_PROP_ACTION_DELETE: WidgetId = WidgetId::new(6581);
pub const CANVAS_PROP_ACTION_LINK: WidgetId = WidgetId::new(6582);

/// Canvas blank-area context menu items, in the order of `pl_ui::canvas_context_menu::LABELS`.
const CANVAS_MENU_BASE: u64 = 6600;
pub const CANVAS_MENU_PASTE: WidgetId = WidgetId::new(CANVAS_MENU_BASE);
pub const CANVAS_MENU_COPY_PNG: WidgetId = WidgetId::new(CANVAS_MENU_BASE + 1);
pub const CANVAS_MENU_COPY_SVG: WidgetId = WidgetId::new(CANVAS_MENU_BASE + 2);
pub const CANVAS_MENU_SELECT_ALL: WidgetId = WidgetId::new(CANVAS_MENU_BASE + 3);
pub const CANVAS_MENU_SHOW_GRID: WidgetId = WidgetId::new(CANVAS_MENU_BASE + 4);
pub const CANVAS_MENU_SNAP: WidgetId = WidgetId::new(CANVAS_MENU_BASE + 5);
pub const CANVAS_MENU_ITEMS: [WidgetId; 6] = [
    CANVAS_MENU_PASTE,
    CANVAS_MENU_COPY_PNG,
    CANVAS_MENU_COPY_SVG,
    CANVAS_MENU_SELECT_ALL,
    CANVAS_MENU_SHOW_GRID,
    CANVAS_MENU_SNAP,
];

/// Parse a canvas context-menu item index from a stable Id.
pub fn canvas_menu_index(id: WidgetId) -> Option<usize> {
    parse_index(
        id,
        CANVAS_MENU_BASE,
        CANVAS_MENU_BASE + CANVAS_MENU_ITEMS.len() as u64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stable_ids() {
        assert_eq!(sidebar_doc_index(sidebar_doc(7)), Some(7));
        assert_eq!(tab_index(tab(2)), Some(2));
        assert_eq!(tab_close_index(tab_close(3)), Some(3));
        assert_eq!(tree_node_index(tree_node(12)), Some(12));
        assert_eq!(tree_node_index(EDITOR), None);
        assert_eq!(tree_sticky_slot(tree_sticky(3)), Some(3));
        assert_eq!(tree_sticky_slot(EDITOR), None);
        assert_eq!(tree_menu_index(TREE_MENU_DELETE), Some(3));
        assert_eq!(tree_menu_index(EDITOR), None);
        assert_eq!(vault_action_index(VAULT_NEW_FILE), Some(0));
        assert_eq!(vault_action_index(VAULT_CLOSE_FOLDER), Some(4));
        assert_eq!(vault_action_index(EDITOR), None);
        assert_eq!(tab_index(EDITOR), None);
        assert_eq!(context_menu_index(CONTEXT_MENU_ORDERED_LIST), Some(7));
        assert_eq!(context_menu_index(CONTEXT_MENU_UNORDERED_LIST), Some(8));
        assert_eq!(context_menu_index(CONTEXT_MENU_TASK_LIST), Some(9));
        assert_eq!(context_menu_index(EDITOR), None);
        assert_eq!(selection_toolbar_index(SELECTION_TOOL_LINK), Some(4));
        assert_eq!(selection_toolbar_index(EDITOR), None);
        assert_eq!(link_toolbar_index(LINK_TOOLBAR_REMOVE), Some(3));
        assert_eq!(link_toolbar_index(EDITOR), None);
        assert_eq!(tab_menu_index(tab_menu(5)), Some(5));
        assert_eq!(tab_menu_index(EDITOR), None);
        assert_eq!(chat_mode_menu_index(chat_mode_menu(0)), Some(0));
        assert_eq!(chat_mode_menu_index(chat_mode_menu(1)), Some(1));
        assert_eq!(chat_mode_menu_index(EDITOR), None);
        assert_eq!(chat_message_index(chat_message(3)), Some(3));
        assert_eq!(chat_message_index(EDITOR), None);
        assert_eq!(tab_context_menu_index(TAB_CONTEXT_MENU_COPY_PATH), Some(6));
        assert_eq!(tab_context_menu_index(EDITOR), None);
        assert_eq!(related_detail_row_index(TAB_CONTEXT_MENU_COPY_PATH), None);
        assert_eq!(search_result_index(search_result(11)), Some(11));
        assert_eq!(search_result_index(search_result(500)), Some(500));
        assert_eq!(search_result_index(search_result(10_000)), Some(9_999));
        assert_eq!(search_result_index(SEARCH_INPUT), None);
        assert_eq!(calendar_day_index(calendar_day(20)), Some(20));
        assert_eq!(calendar_day_index(CALENDAR_TODAY), None);
        assert_eq!(calendar_task_index(calendar_task(7, 2)), Some((7, 2)));
        assert_eq!(calendar_task_index(task_checkbox(42)), None);
        assert_eq!(calendar_task_index(calendar_day(3)), None);
        assert_eq!(related_doc_index(related_doc(4)), Some(4));
        assert_eq!(related_doc_index(EDITOR), None);
        assert_eq!(related_detail_row_index(related_detail_row(3)), Some(3));
        assert_eq!(related_detail_row_index(related_detail_row(300)), Some(300));
        assert_eq!(related_detail_row_index(task_checkbox(42)), None);
        assert_eq!(related_detail_row_index(EDITOR), None);
        assert_eq!(task_checkbox_offset(task_checkbox(42)), Some(42));
        assert_eq!(task_checkbox_offset(WYSIWYG_PANE), None);
        assert_eq!(task_checkbox_offset(block_handle(42)), None);
        assert_eq!(block_handle_offset(block_handle(120)), Some(120));
        assert_eq!(block_handle_offset(WYSIWYG_PANE), None);
        assert_eq!(block_handle_offset(task_checkbox(42)), None);
        assert_eq!(details_toggle_offset(details_toggle(120)), Some(120));
        assert_eq!(details_toggle_offset(block_handle(120)), None);
        assert_eq!(details_toggle_offset(WYSIWYG_PANE), None);
        assert_eq!(
            code_language_toggle_offset(code_language_toggle(120)),
            Some(120)
        );
        assert_eq!(code_copy_offset(code_copy(120)), Some(120));
        assert_eq!(code_language_menu_index(code_language_menu(4)), Some(4));
        assert_eq!(code_block_hover_offset(code_block_hover(120)), Some(120));
        assert_eq!(code_block_hover_offset(code_language_toggle(120)), None);
        assert_eq!(footnote_jump_offset(footnote_jump(120)), Some(120));
        assert_eq!(footnote_jump_offset(code_block_hover(120)), None);
        assert_eq!(code_language_toggle_offset(block_handle(120)), None);
        assert_eq!(block_handle_offset(code_language_toggle(120)), None);
        assert_eq!(code_copy_offset(code_language_toggle(120)), None);
        assert_eq!(code_language_menu_index(code_copy(120)), None);
        assert_eq!(block_menu_index(BLOCK_MENU_ADD_BELOW), Some(3));
        assert_eq!(block_menu_index(BLOCK_CONVERT_PARAGRAPH), None);
        assert_eq!(block_convert_index(BLOCK_CONVERT_CODE), Some(8));
        assert_eq!(block_convert_index(BLOCK_MENU_CONVERT), None);
        assert_eq!(settings_category_index(settings_category(3)), Some(3));
        assert_eq!(settings_row_index(settings_row(12)), Some(12));
        assert_eq!(settings_row_index(SETTINGS_CLOSE), None);
        assert_eq!(settings_row_index(SETTINGS_LLM_BASE_URL), None);
        assert_eq!(settings_row_index(SETTINGS_LLM_API_KEY), None);
        assert_eq!(settings_row_index(SETTINGS_LLM_MODEL), None);
        assert_eq!(settings_step_index(settings_step_minus(5)), Some((5, -1)));
        assert_eq!(settings_step_index(settings_step_plus(5)), Some((5, 1)));
        assert_eq!(settings_step_index(settings_row(5)), None);
        assert_eq!(slash_item_index(slash_item(4)), Some(4));
        assert_eq!(slash_item_index(SLASH_MENU), None);
        assert_eq!(slash_item_index(EDITOR), None);
        assert_eq!(
            canvas_prop_fill_style_index(canvas_prop_fill_style(2)),
            Some(2)
        );
        assert_eq!(canvas_prop_fill_style_index(CANVAS_PROP_ACTION_LINK), None);
        assert_eq!(canvas_prop_fill_style_index(CANVAS_PROP_BACK), None);
        assert_eq!(canvas_menu_index(CANVAS_MENU_PASTE), Some(0));
        assert_eq!(canvas_menu_index(CANVAS_MENU_SNAP), Some(5));
        assert_eq!(canvas_menu_index(CANVAS_PROP_ACTION_LINK), None);
        assert_eq!(canvas_menu_index(EDITOR), None);
    }
}
