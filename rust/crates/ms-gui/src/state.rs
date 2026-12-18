//! Retained widget tree + event queue backing the native `gui` module.

use ms_core::value::Value;
use std::cell::RefCell;
use std::rc::Rc;

pub const EXPAND: i64 = 1;
pub const ALL: i64 = 2;
// Sizer proportions, so scripts write add(w, gui.STRETCH, gui.EXPAND,
// gui.PAD_S) instead of raw numbers (0 / 1).
pub const NONE: i64 = 0;
pub const STRETCH: i64 = 1;
pub const LEFT: i64 = 4;
pub const RIGHT: i64 = 8;
pub const TOP: i64 = 16;
pub const BOTTOM: i64 = 32;
pub const ALIGN_CENTER: i64 = 64;
pub const ALIGN_CENTER_VERTICAL: i64 = 128;
pub const ALIGN_CENTER_HORIZONTAL: i64 = 256;
// Python parity: gui.py's no-wx fallback values, so sizer-flag arithmetic
// is identical across engines.
pub const CENTER: i64 = 0x0200;
pub const ALIGN_LEFT: i64 = 0x0400;
pub const ALIGN_RIGHT: i64 = 0x0800;
pub const ALIGN_TOP: i64 = 0x1000;
pub const ALIGN_BOTTOM: i64 = 0x2000;
pub const GROW: i64 = 0x1000 | 0x2000;
pub const SHAPED: i64 = 0x4000;
pub const FIXED: i64 = 0x8000;
pub const BORDER_DEFAULT: i64 = 0x0000;
pub const BORDER_NONE: i64 = 0x0040;
pub const PAD_S: i64 = 4;
pub const PAD_M: i64 = 8;
pub const PAD_L: i64 = 16;
pub const GAP: i64 = 12;
pub const SCALE: f64 = 1.0;

/// Built-in dialog payloads rendered directly by the app (a "Custom" dialog
/// is an ordinary panel whose children the script built).
#[derive(Clone)]
pub enum DialogKind {
    Custom,
    Colour {
        rgb: [u8; 3],
        cb: Option<Value>,
        target: Option<usize>,
    },
    Font {
        faces: Vec<String>,
        sel: usize,
        size: f32,
        bold: bool,
        italic: bool,
        cb: Option<Value>,
        target: Option<usize>,
    },
    Prompt {
        prompt: String,
        text: String,
        cb: Option<Value>,
    },
}

pub struct DialogInfo {
    pub title: String,
    pub size: (f32, f32),
    pub open: bool,
    pub kind: DialogKind,
}

#[derive(Clone)]
pub struct ToolDef {
    pub label: String,
    pub cb: Option<Value>,
    pub enabled: bool,
    pub tip: String,
    pub sep: bool,
    /// Checkable (toggle) tool; `checked` is its current state.
    pub checkable: bool,
    pub checked: bool,
}

#[derive(Clone)]
pub struct MenuItemDef {
    pub label: String,
    pub cb: Option<Value>,
    pub sep: bool,
    /// Accelerator parsed from a trailing "\tCtrl+X" in the label.
    pub accel: Option<String>,
    /// Some = checkable item with this checked state.
    pub checked: Option<bool>,
    pub enabled: bool,
    /// Submenu items (addSubMenu); rendered as a nested egui menu.
    pub sub: Option<std::rc::Rc<std::cell::RefCell<Vec<MenuItemDef>>>>,
}

#[derive(Clone)]
pub struct MenuDef {
    pub title: String,
    /// Shared so a MenuObj (script handle) writes through to the bar.
    pub items: std::rc::Rc<std::cell::RefCell<Vec<MenuItemDef>>>,
}

pub enum Kind {
    Panel {
        sizer: Option<usize>,
        dialog: Option<DialogInfo>,
    },
    BoxSizer {
        vertical: bool,
        items: Vec<SizerItem>,
    },
    GridSizer {
        cols: usize,
        items: Vec<SizerItem>,
    },
    Label {
        text: String,
    },
    StaticLine {
        vertical: bool,
    },
    Button {
        text: String,
        on_click: Option<Value>,
        close_dialog: Option<usize>,
    },
    Toggle {
        text: String,
        on: bool,
    },
    TextField {
        text: String,
        password: bool,
        hint: String,
        on_change: Option<Value>,
        on_enter: Option<Value>,
        pending_focus: bool,
        /// searchCtrl: max input length; 0 = unlimited. Python parity:
        /// wx.TextCtrl.SetMaxLength.
        max_len: i64,
        /// searchCtrl: search/cancel button callbacks + visibility.
        on_search: Option<Value>,
        on_cancel: Option<Value>,
        show_cancel: bool,
        show_search: bool,
    },
    MultiText {
        text: String,
        read_only: bool,
        line_nums: bool,
        tab_width: i64,
        syntax: String,
        hint: String,
        on_change: Option<Value>,
        binds: Vec<(String, Value)>,
        sel_start: i64,
        sel_end: i64,
        pending_range: Option<(i64, i64)>,
        pending_scroll: bool,
        pending_focus: bool,
        wrap: bool,
        undo_stack: Vec<String>,
        redo_stack: Vec<String>,
        last_edit: f64,
        /// Rich-text style state applied to the selection/new text
        /// (Python parity: richText applyBold/Italic/Underline,
        /// setFontSize, setTextColor, getStyle).
        style_bold: bool,
        style_italic: bool,
        style_underline: bool,
        style_size: f32,
        text_colour: Option<[u8; 3]>,
    },
    ToolBar {
        tools: Vec<ToolDef>,
    },
    CheckBox {
        text: String,
        checked: bool,
        on_change: Option<Value>,
    },
    Radio {
        text: String,
        checked: bool,
    },
    Slider {
        min: f64,
        max: f64,
        val: f64,
        on_change: Option<Value>,
    },
    Gauge {
        max: f64,
        val: f64,
    },
    ListBox {
        items: Vec<String>,
        sel: Option<i64>,
        on_select: Option<Value>,
        on_activate: Option<Value>,
    },
    ListCtrl {
        cols: Vec<String>,
        rows: Vec<Vec<String>>,
        sel: Option<i64>,
        on_select: Option<Value>,
        on_activate: Option<Value>,
        on_col_click: Option<Value>,
    },
    Choice {
        items: Vec<String>,
        sel: usize,
        on_select: Option<Value>,
    },
    Tabs {
        titles: Vec<String>,
        pages: Vec<usize>,
        cur: usize,
        on_change: Option<Value>,
    },
    Splitter {
        vertical: bool,
        sash: f32,
        first: Option<usize>,
        second: Option<usize>,
        pending_sash: Option<f64>,
    },
    Tree {
        children: Vec<(String, Vec<String>)>,
        sel: Option<String>,
        expanded: Vec<String>,
        on_select: Option<Value>,
        on_activate: Option<Value>,
    },
    Spin {
        min: i64,
        max: i64,
        val: i64,
        on_change: Option<Value>,
    },
    ImageWidget {
        path: String,
        /// "normal" | "stretch" | "aspect_fit" | "aspect_fill"
        scale_mode: String,
    },
    Hyperlink {
        text: String,
        url: String,
    },
    DatePicker {
        y: i64,
        m: i64,
        d: i64,
        on_change: Option<Value>,
    },
    TimePicker {
        h: i64,
        m: i64,
        s: i64,
        on_change: Option<Value>,
    },
    Calendar {
        y: i64,
        m: i64,
        day: i64,
    },
    ColourPicker {
        rgb: [u8; 3],
    },
    FontPicker {
        face: String,
        size: f32,
        bold: bool,
        italic: bool,
    },
    DirPicker {
        path: String,
    },
    FilePicker {
        path: String,
        save: bool,
    },
    HtmlView {
        content: String,
        markdown: bool,
    },
    Spacer {
        size: f32,
    },
    WebView {
        url: String,
        title: String,
        history: Vec<String>,
        idx: usize,
        on_loaded: Option<Value>,
        on_navigate: Option<Value>,
    },
    GridView {
        rows: usize,
        cols: usize,
        cells: Vec<Vec<String>>,
        col_labels: Vec<String>,
        row_labels: Vec<String>,
        col_widths: Vec<f32>,
        row_heights: Vec<f32>,
        editable: bool,
        on_cell_change: Option<Value>,
        on_cell_select: Option<Value>,
    },
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 31,
    }
}

#[derive(Clone)]
pub struct SizerItem {
    pub widget: usize,
    pub proportion: i64,
    pub flags: i64,
    pub border: i64,
}

/// Per-widget script-visible attributes that don't belong in the egui
/// layout model: name, parent, enable/show state, colours, geometry
/// overrides. Written by the parity API (getName/setName/getSize/...).
#[derive(Clone)]
pub struct WidgetMeta {
    pub name: Option<String>,
    pub parent: Option<usize>,
    pub enabled: bool,
    pub shown: bool,
    pub fg: Option<[u8; 3]>,
    pub bg: Option<[u8; 3]>,
    pub max_size: Option<(f64, f64)>,
    pub height_lock: bool,
    pub pos: Option<(f64, f64)>,
    pub size: Option<(f64, f64)>,
    /// gui.scrolledWindow: content scrolls when it exceeds the pane.
    pub scrolled: bool,
    /// wx SetScrollRate(x, y), stored for API parity.
    pub scroll_rate: (f32, f32),
}

impl Default for WidgetMeta {
    fn default() -> Self {
        WidgetMeta {
            name: None,
            parent: None,
            enabled: true,
            shown: true,
            fg: None,
            bg: None,
            max_size: None,
            height_lock: false,
            pos: None,
            size: None,
            scrolled: false,
            scroll_rate: (0.0, 0.0),
        }
    }
}

/// Deferred toplevel window action, sent from the first frame that sees it.
#[derive(Clone, Copy, PartialEq)]
pub enum ViewportAction {
    Minimize,
    Maximize,
    Restore,
}

pub struct GuiState {
    pub widgets: Vec<Option<Kind>>,
    /// Parallel metadata; entries created lazily by meta_of().
    pub meta: std::collections::HashMap<usize, WidgetMeta>,
    /// Window action requested by iconize()/maximize()/restore().
    pub pending_action: Option<ViewportAction>,
    /// Last seen client size (logical points) -- for frame.onResize(fn).
    pub window_size: (f32, f32),
    /// Last seen scale factor -- for frame.onDpiChanged(fn).
    pub scale: f64,
    /// frame.onResize(fn) -- fires when the window's logical size changes.
    pub on_resize: Option<Value>,
    /// frame.onDpiChanged(fn) -- fires when the scale factor changes.
    pub on_dpi_changed: Option<Value>,
    pub queue: Vec<(Value, Vec<Value>, bool)>,
    pub idle: Option<Value>,
    pub idle_due: f64,
    pub running: bool,
    /// Handler registered via `frame.onClose(fn)`; truthy return vetoes close.
    pub on_close: Option<Value>,
    /// A close-check callback is queued/running; further close requests wait.
    pub close_pending: bool,
    /// Close approved (handler returned falsy); bypass the hook from now on.
    pub force_close: bool,
    pub title: String,
    pub size: (f32, f32),
    /// Set by `frame.center()`: on the first frame, place the window in the
    /// centre of its monitor (mirrors wx's frame.Centre()).
    pub center: bool,
    pub root: Option<usize>,
    pub dialogs: Vec<usize>,
    pub toolbar: Option<usize>,
    pub menu_bar: Option<Rc<RefCell<Vec<MenuDef>>>>,
    pub status: Vec<String>,
    pub status_fields: usize,
}

impl GuiState {
    pub fn new() -> Self {
        GuiState {
            widgets: Vec::new(),
            meta: std::collections::HashMap::new(),
            pending_action: None,
            window_size: (0.0, 0.0),
            scale: 1.0,
            on_resize: None,
            on_dpi_changed: None,
            queue: Vec::new(),
            idle: None,
            idle_due: 0.0,
            running: false,
            on_close: None,
            close_pending: false,
            force_close: false,
            title: "MiniScript".to_string(),
            size: (900.0, 650.0),
            center: false,
            root: None,
            dialogs: Vec::new(),
            toolbar: None,
            menu_bar: None,
            status: Vec::new(),
            status_fields: 0,
        }
    }

    pub fn add_widget(&mut self, k: Kind) -> usize {
        self.widgets.push(Some(k));
        self.widgets.len() - 1
    }

    pub fn get(&self, id: usize) -> Option<&Kind> {
        self.widgets.get(id).and_then(|w| w.as_ref())
    }

    pub fn get_mut(&mut self, id: usize) -> Option<&mut Kind> {
        self.widgets.get_mut(id).and_then(|w| w.as_mut())
    }

    /// Metadata for a widget, creating the default entry on first use.
    pub fn meta_of(&mut self, id: usize) -> &mut WidgetMeta {
        self.meta.entry(id).or_default()
    }

    pub fn meta_get(&self, id: usize) -> WidgetMeta {
        self.meta.get(&id).cloned().unwrap_or_default()
    }

    pub fn queue_call(&mut self, f: Value, args: Vec<Value>) {
        if matches!(f, Value::Null) {
            return;
        }
        self.queue.push((f, args, false));
    }

    pub fn queue_close_check(&mut self, f: Value) {
        self.queue.push((f, vec![], true));
    }

    /// Route a close request through the `onClose` hook when one is armed;
    /// otherwise close immediately. Returns true when the close is deferred
    /// to the queued handler.
    pub fn request_close(&mut self) -> bool {
        if self.force_close || self.close_pending {
            self.running = false;
            return false;
        }
        match self.on_close.clone() {
            Some(f) => {
                self.close_pending = true;
                self.queue_close_check(f);
                true
            }
            None => {
                self.running = false;
                false
            }
        }
    }

    pub fn label_of(id_val: &Value) -> String {
        match id_val {
            Value::Str(s) => s.as_ref().clone(),
            Value::Num(n) => ms_core::format::format_number(*n),
            Value::Null => String::new(),
            v => v.display(),
        }
    }
}

pub type SharedState = Rc<RefCell<GuiState>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_request_without_handler_closes() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        st.borrow_mut().running = true;
        assert!(!st.borrow_mut().request_close());
        assert!(!st.borrow().running);
        assert!(st.borrow().queue.is_empty());
    }

    #[test]
    fn close_request_with_handler_defers_to_hook() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        st.borrow_mut().running = true;
        st.borrow_mut().on_close = Some(Value::num(1.0));
        assert!(st.borrow_mut().request_close());
        assert!(st.borrow().close_pending);
        assert!(st.borrow().running);
        assert_eq!(st.borrow().queue.len(), 1);
        assert!(st.borrow().queue[0].2, "queued entry must be a close check");
    }

    #[test]
    fn close_request_while_pending_closes_without_rearm() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        st.borrow_mut().running = true;
        st.borrow_mut().on_close = Some(Value::num(1.0));
        assert!(st.borrow_mut().request_close());
        assert!(!st.borrow_mut().request_close());
        assert!(!st.borrow().running);
        assert_eq!(st.borrow().queue.len(), 1, "no second hook queued");
    }

    #[test]
    fn force_close_bypasses_hook() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        st.borrow_mut().running = true;
        st.borrow_mut().on_close = Some(Value::num(1.0));
        st.borrow_mut().force_close = true;
        assert!(!st.borrow_mut().request_close());
        assert!(!st.borrow().running);
        assert!(st.borrow().queue.is_empty());
    }
}
