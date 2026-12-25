//! HostObj bridge: the `gui` module object, bound methods, and widget objects.

use crate::state::*;
use crate::app;
use ms_core::error::{HostObj, Intrinsic, MsErr, Res, Signal};
use ms_core::interp::Interp;
use ms_core::value::*;
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

fn err<T>(e: MsErr) -> Result<T, Signal> {
    Err(Signal::Err(e))
}

fn num_arg(args: &[Value], i: usize, d: f64) -> f64 {
    match args.get(i) {
        None | Some(Value::Null) => d,
        Some(v) => v.as_num(),
    }
}

fn int_arg(args: &[Value], i: usize, d: i64) -> i64 {
    num_arg(args, i, d as f64) as i64
}

pub fn obj_of(v: &Value) -> Option<usize> {
    match v {
        Value::Foreign(h) => h.as_any().downcast_ref::<WidgetObj>().map(|w| w.id),
        _ => None,
    }
}

fn st_call<T>(st: &SharedState, f: impl FnOnce(&mut GuiState) -> T) -> T {
    let mut s = st.borrow_mut();
    f(&mut s)
}

// ---------------------------------------------------------------- module ---

pub struct GuiModule {
    pub st: SharedState,
}

impl HostObj for GuiModule {
    fn type_name(&self) -> &'static str {
        "module"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        match name {
            "EXPAND" => return Ok(Value::num(EXPAND as f64)),
            "NONE" => return Ok(Value::num(NONE as f64)),
            "STRETCH" => return Ok(Value::num(STRETCH as f64)),
            "ALL" => return Ok(Value::num(ALL as f64)),
            "LEFT" => return Ok(Value::num(LEFT as f64)),
            "RIGHT" => return Ok(Value::num(RIGHT as f64)),
            "TOP" => return Ok(Value::num(TOP as f64)),
            "BOTTOM" => return Ok(Value::num(BOTTOM as f64)),
            "ALIGN_CENTER" => return Ok(Value::num(ALIGN_CENTER as f64)),
            "ALIGN_CENTER_VERTICAL" => return Ok(Value::num(ALIGN_CENTER_VERTICAL as f64)),
            "ALIGN_CENTER_HORIZONTAL" => return Ok(Value::num(ALIGN_CENTER_HORIZONTAL as f64)),
            "CENTER" => return Ok(Value::num(CENTER as f64)),
            "ALIGN_LEFT" => return Ok(Value::num(ALIGN_LEFT as f64)),
            "ALIGN_RIGHT" => return Ok(Value::num(ALIGN_RIGHT as f64)),
            "ALIGN_TOP" => return Ok(Value::num(ALIGN_TOP as f64)),
            "ALIGN_BOTTOM" => return Ok(Value::num(ALIGN_BOTTOM as f64)),
            "GROW" => return Ok(Value::num(GROW as f64)),
            "SHAPED" => return Ok(Value::num(SHAPED as f64)),
            "FIXED" => return Ok(Value::num(FIXED as f64)),
            "BORDER_DEFAULT" => return Ok(Value::num(BORDER_DEFAULT as f64)),
            "BORDER_NONE" => return Ok(Value::num(BORDER_NONE as f64)),
            "PAD_S" => return Ok(Value::num(PAD_S as f64)),
            "PAD_M" => return Ok(Value::num(PAD_M as f64)),
            "PAD_L" => return Ok(Value::num(PAD_L as f64)),
            "GAP" => return Ok(Value::num(GAP as f64)),
            "SCALE" => return Ok(Value::num(SCALE)),
            _ => {}
        }
        if name == "__ms_init__" {
            return Ok(Value::Intrinsic(Rc::new(Intrinsic {
                name: "__ms_init__",
                params: &[],
                selfstyle: false,
                f: |_, _, _| Ok(Value::Null),
            })));
        }
        if name == "app" {
            return Ok(Value::Foreign(Rc::new(AppObj { st: self.st.clone() })));
        }
        Ok(Value::Foreign(Rc::new(GuiMethod {
            st: self.st.clone(),
            name: name.to_string(),
        })))
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("gui members are read-only"))
    }

    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        err(MsErr::ty("gui module is not callable; use gui.<function>"))
    }

    fn display(&self) -> String {
        "<module gui>".to_string()
    }
}

// ------------------------------------------------- bound module methods ----

pub struct GuiMethod {
    pub st: SharedState,
    pub name: String,
}

impl GuiMethod {
    fn invoke(&self, interp: &mut Interp, args: Vec<Value>) -> Res {
        if let Some(appfn) = self.name.strip_prefix("app.") {
            return self.app_invoke(interp, appfn, args);
        }
        let name = self.name.as_str();
        let st = self.st.clone();
        match name {
            "__ms_init__" | "setScaleOverride" | "setScaleOverride_" => Ok(Value::Null),
            "getScale" => Ok(Value::num(1.0)),
            "dpiInfo" => {
                let mut m = MapT::new();
                m.insert(Value::str("scale"), Value::num(1.0));
                m.insert(Value::str("dpi"), Value::num(96.0));
                Ok(Value::map(m))
            }
            "widgets" => {
                let names = [
                    "frame", "dialog", "panel", "scrolledWindow", "label", "staticLine",
                    "button", "toggleButton", "textField", "multilineText", "richText",
                    "searchCtrl", "listBox", "listCtrl", "treeCtrl", "choice", "comboBox",
                    "checkBox", "radioButton", "slider", "spinCtrl", "gauge", "progressBar",
                    "notebook", "tabs", "splitter", "image", "bitmap", "htmlWindow",
                    "hyperlink", "calendar", "datePicker", "colourPicker", "fontPicker",
                    "dirPicker", "filePicker", "menuBar", "menu", "toolBar", "statusBar",
                    "boxSizer", "gridSizer", "flexGridSizer", "messageBox", "errorBox",
                    "confirmBox", "choiceBox", "inputBox", "fileOpen", "fileSave", "dirOpen", "colourDialog",
                    "fontDialog", "webView", "timePicker", "scintillaEditor", "grid",
                    "spreadsheet", "markdownView", "setClipboard", "getClipboard", "dpiInfo",
                    "NONE", "STRETCH", "PAD_S", "PAD_M", "PAD_L", "GAP",
                ];
                Ok(Value::list(names.iter().map(|n| Value::str(*n)).collect()))
            }
            "frame" => {
                let title = match args.first() {
                    None | Some(Value::Null) => "MiniScript".to_string(),
                    Some(v) => v.display(),
                };
                let w = num_arg(&args, 1, 900.0);
                let h = num_arg(&args, 2, 650.0);
                let id = st_call(&st, |s| {
                    s.title = title;
                    s.size = (w as f32, h as f32);
                    let id = s.add_widget(Kind::Panel { sizer: None, dialog: None });
                    s.root = Some(id);
                    id
                });
                Ok(wrap_widget(st, id))
            }
            "dialog" => {
                let title = match args.first() {
                    None | Some(Value::Null) => "Dialog".to_string(),
                    Some(v) => v.display(),
                };
                let w = num_arg(&args, 1, 400.0);
                let h = num_arg(&args, 2, 300.0);
                let id = st_call(&st, |s| {
                    let id = s.add_widget(Kind::Panel {
                        sizer: None,
                        dialog: Some(DialogInfo {
                            title,
                            size: (w as f32, h as f32),
                            open: true,
                            kind: DialogKind::Custom,
                        }),
                    });
                    s.dialogs.push(id);
                    id
                });
                Ok(wrap_widget(st, id))
            }
            "panel" | "scrolledWindow" => {
                // gui.panel(f) / gui.scrolledWindow(f): a panel created
                // directly on the frame (the root panel) becomes that frame's
                // content automatically, so the script does not need the
                // redundant f.setPanel(p) call. An explicit setPanel still
                // wins (it overrides the auto choice).
                let scrolled = name == "scrolledWindow";
                let parent = args.first().cloned().unwrap_or(Value::Null);
                let pid = obj_of(&parent);
                let id = st_call(&st, |s| {
                    let id = s.add_widget(Kind::Panel { sizer: None, dialog: None });
                    if scrolled {
                        s.meta_of(id).scrolled = true;
                    }
                    if let Some(p) = pid {
                        if s.root == Some(p) {
                            if let Some(Kind::Panel { sizer: sz @ None, .. }) = s.get_mut(p) {
                                *sz = Some(id);
                            }
                        }
                    }
                    id
                });
                Ok(wrap_widget(st, id))
            }
            "label" => {
                let text = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let id = st_call(&st, |s| s.add_widget(Kind::Label { text }));
                Ok(wrap_widget(st, id))
            }
            "staticLine" => {
                let vertical = matches!(args.get(1), Some(v) if v.truth());
                let id = st_call(&st, |s| s.add_widget(Kind::StaticLine { vertical }));
                Ok(wrap_widget(st, id))
            }
            "button" => {
                let text = args
                    .get(1)
                    .map(|v| GuiState::label_of(v))
                    .unwrap_or_else(|| "Button".to_string());
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Button { text, on_click: None, close_dialog: None })
                });
                Ok(wrap_widget(st, id))
            }
            "toggleButton" => {
                let text = args
                    .get(1)
                    .map(|v| GuiState::label_of(v))
                    .unwrap_or_else(|| "Toggle".to_string());
                let id = st_call(&st, |s| s.add_widget(Kind::Toggle { text, on: false }));
                Ok(wrap_widget(st, id))
            }
            "textField" | "passwordField" | "searchCtrl" => {
                let default = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let password = name == "passwordField";
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::TextField {
                        text: default,
                        password,
                        hint: String::new(),
                        on_change: None,
                        on_enter: None,
                        pending_focus: false,
                        max_len: 0,
                        on_search: None,
                        on_cancel: None,
                        show_cancel: true,
                        show_search: true,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            "multilineText" | "scintillaEditor" | "richText" => {
                let default = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let syntax = match args.get(2) {
                    None | Some(Value::Null) => "text".to_string(),
                    Some(v) => v.display(),
                };
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::MultiText {
                        text: default,
                        read_only: false,
                        line_nums: false,
                        tab_width: 4,
                        syntax,
                        hint: String::new(),
                        on_change: None,
                        binds: vec![],
                        sel_start: 0,
                        sel_end: 0,
                        pending_range: None,
                        pending_scroll: false,
                        pending_focus: false,
                        wrap: true,
                        undo_stack: Vec::new(),
                        redo_stack: Vec::new(),
                        last_edit: 0.0,
                        style_bold: false,
                        style_italic: false,
                        style_underline: false,
                        style_size: 12.0,
                        text_colour: None,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            "checkBox" | "radioButton" => {
                let text = args
                    .get(1)
                    .map(|v| GuiState::label_of(v))
                    .unwrap_or_default();
                let checked = matches!(args.get(2), Some(v) if v.truth());
                let id = st_call(&st, |s| {
                    if name == "checkBox" {
                        s.add_widget(Kind::CheckBox { text, checked, on_change: None })
                    } else {
                        s.add_widget(Kind::Radio { text, checked })
                    }
                });
                Ok(wrap_widget(st, id))
            }
            "slider" => {
                let min = num_arg(&args, 0, 0.0);
                let max = num_arg(&args, 1, 100.0);
                let val = num_arg(&args, 2, 50.0);
                let id = st_call(&st, |s| s.add_widget(Kind::Slider { min, max, val, on_change: None }));
                Ok(wrap_widget(st, id))
            }
            "gauge" | "progressBar" => {
                let max = num_arg(&args, 0, 100.0);
                let id = st_call(&st, |s| s.add_widget(Kind::Gauge { max, val: 0.0 }));
                Ok(wrap_widget(st, id))
            }
            "listBox" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::ListBox { items: vec![], sel: None, on_select: None, on_activate: None })
                });
                Ok(wrap_widget(st, id))
            }
            "listCtrl" => {
                let mut cols: Vec<String> = Vec::new();
                if let Some(Value::Map(m)) = args.first() {
                    let key = Value::str("columns");
                    if let Some(Value::List(keys)) = m.borrow().get(&key) {
                        for k in keys.borrow().iter() {
                            cols.push(k.display());
                        }
                    }
                }
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::ListCtrl { cols, rows: vec![], sel: None, on_select: None, on_activate: None, on_col_click: None })
                });
                Ok(wrap_widget(st, id))
            }
            "choice" | "comboBox" => {
                let mut items: Vec<String> = Vec::new();
                if let Some(Value::List(l)) = args.first() {
                    for v in l.borrow().iter() {
                        items.push(v.display());
                    }
                }
                let id = st_call(&st, |s| s.add_widget(Kind::Choice { items, sel: 0, on_select: None }));
                Ok(wrap_widget(st, id))
            }
            "tabs" | "notebook" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Tabs { titles: vec![], pages: vec![], cur: 0, on_change: None })
                });
                Ok(wrap_widget(st, id))
            }
            "toolBar" => {
                let id = st_call(&st, |s| {
                    let id = s.add_widget(Kind::ToolBar { tools: vec![] });
                    s.toolbar = Some(id);
                    id
                });
                Ok(wrap_widget(st, id))
            }
            "menu" => {
                // Standalone menu (Python parity: gui.menu() -- for use as
                // submenu or popup). Attach via menuBar.addMenu(menu).
                let items = Rc::new(RefCell::new(Vec::new()));
                Ok(Value::Foreign(Rc::new(MenuObj {
                    items,
                    title: String::new(),
                })))
            }
            "menuBar" => Ok(Value::Foreign(Rc::new(MenuBarObj {
                menus: Rc::new(RefCell::new(vec![])),
            }))),
            "statusBar" => {
                let fields = int_arg(&args, 1, 1).max(1) as usize;
                st_call(&st, |s| {
                    s.status_fields = fields;
                    s.status = vec![String::new(); fields];
                });
                Ok(Value::Foreign(Rc::new(StatusBarObj { st: st.clone(), fields })))
            }
            "splitter" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Splitter {
                        vertical: false,
                        sash: 0.5,
                        first: None,
                        second: None,
                        pending_sash: None,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            "boxSizer" => {
                let orient = match args.first() {
                    Some(Value::Str(s)) => s.as_ref().clone(),
                    _ => "vertical".to_string(),
                };
                let vertical = orient.starts_with('v');
                let id = st_call(&st, |s| s.add_widget(Kind::BoxSizer { vertical, items: vec![] }));
                Ok(wrap_widget(st, id))
            }
            "gridSizer" | "flexGridSizer" => {
                let cols = if name == "flexGridSizer" {
                    int_arg(&args, 0, 1)
                } else {
                    int_arg(&args, 1, int_arg(&args, 0, 1))
                };
                let id = st_call(&st, |s| s.add_widget(Kind::GridSizer { cols: cols.max(1) as usize, items: vec![] }));
                Ok(wrap_widget(st, id))
            }
            "messageBox" | "errorBox" => {
                let msg = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let title = match args.get(1) {
                    None | Some(Value::Null) => {
                        if name == "messageBox" { "Info".to_string() } else { "Error".to_string() }
                    }
                    Some(v) => v.display(),
                };
                let _ = st_call(&st, |s| {
                    let dlg = s.add_widget(Kind::Panel {
                        sizer: None,
                        dialog: Some(DialogInfo {
                            title,
                            size: (360.0, 150.0),
                            open: true,
                            kind: DialogKind::Custom,
                        }),
                    });
                    s.dialogs.push(dlg);
                    let sz = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![] });
                    let label = s.add_widget(Kind::Label { text: msg });
                    let row = s.add_widget(Kind::BoxSizer { vertical: false, items: vec![] });
                    let ok = s.add_widget(Kind::Button {
                        text: "OK".to_string(),
                        on_click: None,
                        close_dialog: Some(dlg),
                    });
                    if let Some(Kind::BoxSizer { items, .. }) = s.get_mut(row) {
                        items.push(SizerItem { widget: ok, proportion: 0, flags: ALIGN_CENTER_HORIZONTAL, border: 6 });
                    }
                    if let Some(Kind::BoxSizer { items, .. }) = s.get_mut(sz) {
                        items.push(SizerItem { widget: label, proportion: 1, flags: EXPAND, border: 10 });
                        items.push(SizerItem { widget: row, proportion: 0, flags: 0, border: 4 });
                    }
                    if let Some(Kind::Panel { sizer, .. }) = s.get_mut(dlg) {
                        *sizer = Some(sz);
                    }
                    Ok::<Value, Signal>(Value::Null)
                });
                Ok(Value::Null)
            }
            "setClipboard" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                clip_set(&t);
                Ok(Value::Null)
            }
            "getClipboard" => Ok(Value::str(clip_get())),
            "confirmBox" => {
                let msg = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let title = match args.get(1) {
                    None | Some(Value::Null) => "Confirm".to_string(),
                    Some(v) => v.display(),
                };
                #[cfg(all(not(target_os = "linux"), feature = "native-dialogs"))]
                {
                    let yes = rfd::MessageDialog::new()
                        .set_title(&title)
                        .set_description(&msg)
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .set_level(rfd::MessageLevel::Info)
                        .show()
                        == rfd::MessageDialogResult::Yes;
                    Ok(Value::num(if yes { 1.0 } else { 0.0 }))
                }
                #[cfg(all(not(target_os = "linux"), not(feature = "native-dialogs")))]
                {
                    eprintln!("confirmBox: native dialogs disabled (build without the native-dialogs feature)");
                    let _ = (msg, title);
                    Ok(Value::num(0.0))
                }
                #[cfg(target_os = "linux")]
                {
                    let _ = (msg, title);
                    Ok(Value::Null)
                }
            }
            "choiceBox" => {
                let msg = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let title = match args.get(1) {
                    None | Some(Value::Null) => "Choose".to_string(),
                    Some(v) => v.display(),
                };
                let mut labels: Vec<String> = match args.get(2) {
                    None | Some(Value::Null) => Vec::new(),
                    Some(v) => v
                        .display()
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                };
                if labels.len() < 2 {
                    labels = vec!["OK".to_string(), "Cancel".to_string()];
                }
                #[cfg(all(not(target_os = "linux"), feature = "native-dialogs"))]
                {
                    use rfd::MessageButtons;
                    let dlg = rfd::MessageDialog::new()
                        .set_title(&title)
                        .set_description(&msg)
                        .set_level(rfd::MessageLevel::Info);
                    let dlg = if labels.len() == 2 {
                        let a = labels[0].clone();
                        let b = labels[1].clone();
                        dlg.set_buttons(MessageButtons::OkCancelCustom(a, b))
                    } else {
                        let a = labels[0].clone();
                        let b = labels[1].clone();
                        let c = labels[2].clone();
                        dlg.set_buttons(MessageButtons::YesNoCancelCustom(a, b, c))
                    };
                    let idx = match dlg.show() {
                        rfd::MessageDialogResult::Custom(s) => labels
                            .iter()
                            .position(|b| *b == s)
                            .map(|i| i as f64)
                            .unwrap_or(-1.0),
                        rfd::MessageDialogResult::Cancel => (labels.len() - 1) as f64,
                        _ => -1.0,
                    };
                    Ok(Value::num(idx))
                }
                #[cfg(all(not(target_os = "linux"), not(feature = "native-dialogs")))]
                {
                    eprintln!("choiceBox: native dialogs disabled (build without the native-dialogs feature)");
                    let _ = (msg, title, labels);
                    Ok(Value::num(-1.0))
                }
                #[cfg(target_os = "linux")]
                {
                    let _ = (msg, title, labels);
                    Ok(Value::Null)
                }
            }
            "fileOpen" | "fileSave" => {
                let dir = args.first().map(|v| v.display()).unwrap_or_default();
                let wildcard = args.get(1).map(|v| v.display()).unwrap_or_default();
                let picked = native_file_dialog(&dir, &wildcard, name == "fileSave");
                Ok(match picked {
                    Some(p) => Value::str(p),
                    None => Value::str(""),
                })
            }
            "treeCtrl" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Tree {
                        children: vec![(String::new(), Vec::new())],
                        sel: None,
                        expanded: Vec::new(),
                        on_select: None,
                        on_activate: None,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            "spinCtrl" => {
                let min = int_arg(&args, 1, 0);
                let max = int_arg(&args, 2, 100);
                let val = int_arg(&args, 3, 0).clamp(min, max);
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Spin { min, max, val, on_change: None })
                });
                Ok(wrap_widget(st, id))
            }
            "image" | "bitmap" => {
                let path = args.get(1).map(|v| v.display()).unwrap_or_default();
                let id = st_call(&st, |s| s.add_widget(Kind::ImageWidget { path, scale_mode: "normal".to_string() }));
                Ok(wrap_widget(st, id))
            }
            "hyperlink" => {
                let text = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let url = args.get(2).map(|v| v.display()).unwrap_or_default();
                let id = st_call(&st, |s| s.add_widget(Kind::Hyperlink { text, url }));
                Ok(wrap_widget(st, id))
            }
            "calendar" => {
                let now = today_ymd();
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Calendar { y: now.0, m: now.1, day: now.2 })
                });
                Ok(wrap_widget(st, id))
            }
            "datePicker" => {
                let now = today_ymd();
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::DatePicker { y: now.0, m: now.1, d: now.2, on_change: None })
                });
                Ok(wrap_widget(st, id))
            }
            "timePicker" => {
                let now = now_hms();
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::TimePicker { h: now.0, m: now.1, s: now.2, on_change: None })
                });
                Ok(wrap_widget(st, id))
            }
            "colourPicker" => {
                let id = st_call(&st, |s| s.add_widget(Kind::ColourPicker { rgb: [0, 0, 0] }));
                Ok(wrap_widget(st, id))
            }
            "fontPicker" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::FontPicker {
                        face: "Ubuntu-Light".to_string(),
                        size: 12.0,
                        bold: false,
                        italic: false,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            "dirPicker" => {
                let path = args.get(1).map(|v| v.display()).unwrap_or_default();
                let id = st_call(&st, |s| s.add_widget(Kind::DirPicker { path }));
                Ok(wrap_widget(st, id))
            }
            "filePicker" => {
                let path = args.get(1).map(|v| v.display()).unwrap_or_default();
                let id = st_call(&st, |s| s.add_widget(Kind::FilePicker { path, save: false }));
                Ok(wrap_widget(st, id))
            }
            "htmlWindow" | "markdownView" => {
                let content = args.get(1).map(|v| v.display()).unwrap_or_default();
                let markdown = name == "markdownView";
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::HtmlView { content, markdown })
                });
                Ok(wrap_widget(st, id))
            }
            "grid" | "spreadsheet" => {
                let rows = int_arg(&args, 1, 10).max(0) as usize;
                let cols = int_arg(&args, 2, 5).max(0) as usize;
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::GridView {
                        rows,
                        cols,
                        cells: vec![vec![String::new(); cols]; rows],
                        col_labels: Vec::new(),
                        row_labels: Vec::new(),
                        col_widths: Vec::new(),
                        row_heights: Vec::new(),
                        editable: true,
                        on_cell_change: None,
                        on_cell_select: None,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            "inputBox" => {
                let prompt = args.first().map(|v| v.display()).unwrap_or_default();
                let default = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let cb = args.get(2).cloned().unwrap_or(Value::Null);
                let _ = st_call(&st, |s| {
                    let dlg = s.add_widget(Kind::Panel {
                        sizer: None,
                        dialog: Some(DialogInfo {
                            title: "Input".to_string(),
                            size: (380.0, 160.0),
                            open: true,
                            kind: DialogKind::Prompt { prompt, text: default, cb: Some(cb) },
                        }),
                    });
                    s.dialogs.push(dlg);
                    Ok::<Value, Signal>(Value::Null)
                });
                Ok(Value::Null)
            }
            "dirOpen" => {
                let dir = args.first().map(|v| v.display()).unwrap_or_default();
                let picked = native_dir_dialog(&dir);
                Ok(match picked {
                    Some(p) => Value::str(p),
                    None => Value::str(""),
                })
            }
            "colourDialog" => {
                let initial = args.first().cloned().unwrap_or(Value::Null);
                let rgb = match &initial {
                    Value::List(items) => {
                        let c = |i: usize| -> u8 {
                            items
                                .borrow()
                                .get(i)
                                .map(|v| v.as_num())
                                .unwrap_or(0.0)
                                .clamp(0.0, 255.0) as u8
                        };
                        [c(0), c(1), c(2)]
                    }
                    _ => [0, 0, 0],
                };
                let cb = args.get(1).cloned().unwrap_or(Value::Null);
                let _ = st_call(&st, |s| {
                    let dlg = s.add_widget(Kind::Panel {
                        sizer: None,
                        dialog: Some(DialogInfo {
                            title: "Choose a colour".to_string(),
                            size: (360.0, 170.0),
                            open: true,
                            kind: DialogKind::Colour { rgb, cb: Some(cb), target: None },
                        }),
                    });
                    s.dialogs.push(dlg);
                    Ok::<Value, Signal>(Value::Null)
                });
                Ok(Value::Null)
            }
            "fontDialog" => {
                let faces: Vec<String> = [
                    "Ubuntu-Light", "Hack", "serif", "monospace", "proportional",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect();
                // Accept (cb) or (initial, cb) -- the callback is whichever
                // argument is a function.
                let cb = match args.first() {
                    Some(v @ (Value::Func(_) | Value::Foreign(_))) => Some(v.clone()),
                    _ => args.get(1).cloned(),
                };
                let _ = st_call(&st, |s| {
                    let dlg = s.add_widget(Kind::Panel {
                        sizer: None,
                        dialog: Some(DialogInfo {
                            title: "Choose a font".to_string(),
                            size: (380.0, 240.0),
                            open: true,
                            kind: DialogKind::Font { faces, sel: 0, size: 12.0, bold: false, italic: false, cb, target: None },
                        }),
                    });
                    s.dialogs.push(dlg);
                    Ok::<Value, Signal>(Value::Null)
                });
                Ok(Value::Null)
            }
            "webView" => {
                // The egui engine cannot render web content; the API surface
                // (URL/history/events) works like Python's MSWebView and the
                // widget area shows a notice.
                let url = match args.first() {
                    Some(v) if !matches!(v, Value::Null) => v.display(),
                    _ => String::new(),
                };
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::WebView {
                        title: url_host(&url),
                        url: url.clone(),
                        history: vec![url.clone()],
                        idx: 0,
                        on_loaded: None,
                        on_navigate: None,
                    })
                });
                Ok(wrap_widget(st, id))
            }
            _ => err(MsErr::key(format!("gui has no function '{}'", name))),
        }
    }

    fn app_invoke(&self, interp: &mut Interp, name: &str, args: Vec<Value>) -> Res {
        let st = self.st.clone();
        match name {
            "run" => {
                let ptr: *mut Interp = interp;
                if let Err(m) = app::run_app(st, ptr) {
                    let msg = format!("{} (the script needs a graphical session)", m);
                    crate::show_error_dialog(&msg);
                    err(MsErr::new("E_GUI", &msg))?;
                }
                Ok(Value::Null)
            }
            "quit" | "close" | "exit" => {
                st.borrow_mut().request_close();
                Ok(Value::Null)
            }
            "setTitle" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st.borrow_mut().title = t;
                Ok(Value::Null)
            }
            "refresh" | "yield" | "yield_" | "processEvents" => Ok(Value::Null),
            "after" => {
                let f = args.get(1).cloned().unwrap_or(Value::Null);
                st.borrow_mut().queue_call(f, vec![]);
                Ok(Value::Null)
            }
            "setIdle" | "onIdle" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st.borrow_mut().idle = if matches!(f, Value::Null) { None } else { Some(f) };
                Ok(Value::Null)
            }
            "callAfter" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st.borrow_mut().queue_call(f, vec![]);
                Ok(Value::Null)
            }
            _ => err(MsErr::key(format!("app has no method '{}'", name))),
        }
    }
}

impl HostObj for GuiMethod {
    fn type_name(&self) -> &'static str {
        "function"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, _name: &str) -> Res {
        err(MsErr::key("methods have no members"))
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("methods have no members"))
    }

    fn call(&self, interp: &mut Interp, args: Vec<Value>) -> Res {
        self.invoke(interp, args)
    }

    fn display(&self) -> String {
        format!("<function {}>", self.name)
    }
}

// ------------------------------------------------------------------ app ----

pub struct AppObj {
    pub st: SharedState,
}

impl HostObj for AppObj {
    fn type_name(&self) -> &'static str {
        "guiapp"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        Ok(Value::Foreign(Rc::new(GuiMethod {
            st: self.st.clone(),
            name: format!("app.{}", name),
        })))
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("app members are read-only"))
    }

    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        Ok(Value::Foreign(Rc::new(AppObj { st: self.st.clone() })))
    }

    fn display(&self) -> String {
        "<gui app>".to_string()
    }
}

// -------------------------------------------------------------- widgets ----

pub fn wrap_widget(st: SharedState, id: usize) -> Value {
    Value::Foreign(Rc::new(WidgetObj { st, id }))
}

pub struct WidgetObj {
    pub st: SharedState,
    pub id: usize,
}

impl HostObj for WidgetObj {
    fn type_name(&self) -> &'static str {
        "widget"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        Ok(Value::Foreign(Rc::new(WidgetMethod {
            st: self.st.clone(),
            id: self.id,
            name: name.to_string(),
        })))
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("widget members are methods; call widget.method(...)"))
    }

    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        err(MsErr::ty("widget is not callable"))
    }

    fn display(&self) -> String {
        format!("<widget {}>", self.id)
    }
}

pub struct WidgetMethod {
    pub st: SharedState,
    pub id: usize,
    pub name: String,
}

#[cfg(feature = "clipboard")]
fn clip_set(s: &str) -> bool {
    (|| -> Result<(), arboard::Error> {
        let mut cb = arboard::Clipboard::new()?;
        cb.set_text(s.to_string())?;
        Ok(())
    })()
    .is_ok()
}

#[cfg(not(feature = "clipboard"))]
fn clip_set(_s: &str) -> bool {
    false
}

#[cfg(feature = "clipboard")]
fn clip_get() -> String {
    (|| -> Result<String, arboard::Error> {
        let mut cb = arboard::Clipboard::new()?;
        cb.get_text()
    })()
    .unwrap_or_default()
}

#[cfg(not(feature = "clipboard"))]
fn clip_get() -> String {
    String::new()
}

pub fn date_map(y: i64, m: i64, d: i64) -> Value {
    let mut m_ = MapT::new();
    m_.insert(Value::str("year"), Value::num(y as f64));
    m_.insert(Value::str("month"), Value::num(m as f64));
    m_.insert(Value::str("day"), Value::num(d as f64));
    Value::map(m_)
}

pub fn time_map(h: i64, m: i64, s: i64) -> Value {
    let mut m_ = MapT::new();
    m_.insert(Value::str("hour"), Value::num(h as f64));
    m_.insert(Value::str("minute"), Value::num(m as f64));
    m_.insert(Value::str("second"), Value::num(s as f64));
    Value::map(m_)
}

pub fn colour_map(rgb: &[u8; 3]) -> Value {
    let mut m = MapT::new();
    m.insert(Value::str("r"), Value::num(rgb[0] as f64));
    m.insert(Value::str("g"), Value::num(rgb[1] as f64));
    m.insert(Value::str("b"), Value::num(rgb[2] as f64));
    Value::map(m)
}

fn date_from_value(v: &Value) -> Option<(i64, i64, i64)> {
    if let Value::Map(m) = v {
        let get = |k: &str| -> i64 {
            m.borrow()
                .get(&Value::str(k))
                .map(|x| x.as_num())
                .unwrap_or(0.0) as i64
        };
        return Some((get("year"), get("month").clamp(1, 12), get("day").clamp(1, 31)));
    }
    let s = GuiState::label_of(v);
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() == 3 {
        if let (Ok(y), Ok(m), Ok(d)) = (
            parts[0].trim().parse::<i64>(),
            parts[1].trim().parse::<i64>(),
            parts[2].trim().parse::<i64>(),
        ) {
            return Some((y, m.clamp(1, 12), d.clamp(1, 31)));
        }
    }
    None
}

fn ensure_grid(rows: &mut usize, cols: &mut usize, cells: &mut Vec<Vec<String>>) {
    while cells.len() < *rows {
        cells.push(vec![String::new(); *cols]);
    }
    for row in cells.iter_mut() {
        while row.len() < *cols {
            row.push(String::new());
        }
    }
}

fn push_undo_if_editable(k: &mut Kind) {
    if let Kind::MultiText { read_only, .. } = &*k {
        if *read_only {
            return;
        }
    }
    push_undo(k);
}

fn push_undo(k: &mut Kind) {
    if let Kind::MultiText { text, undo_stack, redo_stack, .. } = k {
        undo_stack.push(text.clone());
        if undo_stack.len() > 100 {
            undo_stack.remove(0);
        }
        redo_stack.clear();
    }
}

fn get_text(k: &Kind) -> String {
    match k {
        Kind::Label { text }
        | Kind::Button { text, .. }
        | Kind::Toggle { text, .. }
        | Kind::TextField { text, .. }
        | Kind::MultiText { text, .. }
        | Kind::CheckBox { text, .. }
        | Kind::Radio { text, .. } => text.clone(),
        _ => String::new(),
    }
}

fn set_text(k: &mut Kind, t: &str) {
    match k {
        Kind::Label { text }
        | Kind::Button { text, .. }
        | Kind::Toggle { text, .. }
        | Kind::TextField { text, .. }
        | Kind::MultiText { text, .. }
        | Kind::CheckBox { text, .. }
        | Kind::Radio { text, .. } => *text = t.to_string(),
        _ => {}
    }
}

impl WidgetMethod {
    fn invoke(&self, _interp: &mut Interp, args: Vec<Value>) -> Res {
        let name = self.name.as_str();
        let st = self.st.clone();
        let id = self.id;
        match name {
            "getValue" => st_call(&st, |s| match s.get(id) {
                Some(Kind::TextField { text, .. }) | Some(Kind::MultiText { text, .. }) => {
                    Ok(Value::str(text.clone()))
                }
                Some(Kind::CheckBox { checked, .. })
                | Some(Kind::Toggle { on: checked, .. })
                | Some(Kind::Radio { checked, .. }) => Ok(Value::num(*checked as i64 as f64)),
                Some(Kind::Slider { val, .. }) | Some(Kind::Gauge { val, .. }) => Ok(Value::num(*val)),
                Some(Kind::ListBox { sel, items, .. }) => match sel {
                    Some(i) if (*i as usize) < items.len() => Ok(Value::str(items[*i as usize].clone())),
                    _ => Ok(Value::Null),
                },
                Some(Kind::Choice { items, sel, .. }) => Ok(items
                    .get(*sel)
                    .map(|t| Value::str(t.clone()))
                    .unwrap_or(Value::Null)),
                Some(Kind::ListCtrl { sel, .. }) => Ok(Value::num(sel.map(|i| i as f64).unwrap_or(-1.0))),
                Some(Kind::Tabs { cur, .. }) => Ok(Value::num(*cur as f64)),
                Some(Kind::Spin { val, .. }) => Ok(Value::num(*val as f64)),
                Some(Kind::DatePicker { y, m, d, .. }) => Ok(date_map(*y, *m, *d)),
                Some(Kind::TimePicker { h, m, s, .. }) => Ok(time_map(*h, *m, *s)),
                Some(Kind::Calendar { y, m, day }) => Ok(date_map(*y, *m, *day)),
                Some(Kind::ColourPicker { rgb }) => Ok(colour_map(rgb)),
                Some(Kind::FontPicker { face, size, bold, italic }) => Ok(Value::str(format!(
                    "{} {}pt{}{}", face, size, if *bold { " bold" } else { "" },
                    if *italic { " italic" } else { "" }
                ))),
                Some(Kind::DirPicker { path }) | Some(Kind::FilePicker { path, .. }) => {
                    Ok(Value::str(path.clone()))
                }
                Some(Kind::ImageWidget { path, .. }) => Ok(Value::str(path.clone())),
                Some(Kind::Tree { sel, .. }) => match sel {
                    Some(p) => Ok(Value::str(p.clone())),
                    None => Ok(Value::Null),
                },
                Some(k) => Ok(Value::str(get_text(k))),
                None => err(MsErr::null("stale widget reference")),
            }),
            "getDate" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Calendar { y, m, day }) | Some(Kind::DatePicker { y, m, d: day, .. }) => {
                    Ok(date_map(*y, *m, *day))
                }
                Some(k) => Ok(Value::str(get_text(k))),
                None => err(MsErr::null("stale widget reference")),
            }),
            "setValue" | "setText" | "setLabel" => {
                let v = args.first().cloned().unwrap_or(Value::Null);
                let t = GuiState::label_of(&v);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(k) => {
                        if t != get_text(k) {
                            push_undo(k);
                        }
                        set_text(k, &t);
                        match k {
                            Kind::CheckBox { checked, .. } => *checked = v.truth(),
                            Kind::Toggle { on, .. } => *on = v.truth(),
                            Kind::Slider { val, .. } => *val = v.as_num(),
                            Kind::Gauge { val, max } => *val = v.as_num().clamp(0.0, *max),
                            Kind::Spin { val, min, max, .. } => {
                                *val = (v.as_num() as i64).clamp(*min, *max);
                            }
                            Kind::DirPicker { path } | Kind::FilePicker { path, .. } => {
                                *path = t;
                            }
                            Kind::DatePicker { y, m, d, .. } => {
                                if let Some((ny, nm, nd)) = date_from_value(&v) {
                                    *y = ny;
                                    *m = nm;
                                    *d = nd;
                                }
                            }
                            Kind::TimePicker { h, m, s, .. } => {
                                *h = int_arg(&args, 0, *h).clamp(0, 23);
                                *m = int_arg(&args, 1, *m).clamp(0, 59);
                                *s = int_arg(&args, 2, *s).clamp(0, 59);
                            }
                            Kind::ListBox { sel, items, .. } => {
                                // Consistent setValue: a number selects by
                                // index, a string selects the first matching
                                // item (wx.ComboBox.SetValue parity).
                                match v {
                                    Value::Num(n) => *sel = Some(n as i64),
                                    s => {
                                        let t = GuiState::label_of(&s);
                                        if let Some(p) = items.iter().position(|it| *it == t) {
                                            *sel = Some(p as i64);
                                        }
                                    }
                                }
                            }
                            Kind::Choice { sel, items, .. } => {
                                match v {
                                    Value::Num(n) => *sel = n.max(0.0) as usize,
                                    s => {
                                        let t = GuiState::label_of(&s);
                                        if let Some(p) = items.iter().position(|it| *it == t) {
                                            *sel = p;
                                        }
                                    }
                                }
                            }
                            Kind::ListCtrl { sel, .. } => {
                                if let Value::Num(n) = v {
                                    *sel = Some(n as i64);
                                }
                            }
                            _ => {}
                        }
                        Ok(Value::Null)
                    }
                    None => err(MsErr::null("stale widget reference")),
                })
            }
            "getText" | "getLabel" => st_call(&st, |s| match s.get(id) {
                Some(k) => Ok(Value::str(get_text(k))),
                None => err(MsErr::null("stale widget reference")),
            }),
            "onClick" | "onChange" | "onChanged" | "onSelect" | "onActivate"
            | "onDoubleClick" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                let change = name == "onChange" || name == "onChanged";
                st_call(&st, |s| {
                    if let Some(k) = s.get_mut(id) {
                        match k {
                            Kind::Button { on_click, .. } if name == "onClick" => *on_click = Some(f),
                            Kind::TextField { on_change, .. }
                            | Kind::CheckBox { on_change, .. }
                            | Kind::Slider { on_change, .. }
                            | Kind::Tabs { on_change, .. }
                                if change =>
                            {
                                *on_change = Some(f)
                            }
                            Kind::MultiText { on_change, .. } if change => *on_change = Some(f),
                            Kind::Spin { on_change, .. }
                            | Kind::DatePicker { on_change, .. }
                            | Kind::TimePicker { on_change, .. }
                                if change =>
                            {
                                *on_change = Some(f)
                            }
                            Kind::GridView { on_cell_change, .. } if name == "onChange" || name == "onChanged" => {
                                *on_cell_change = Some(f)
                            }
                            Kind::ListBox { on_select, on_activate, .. }
                            | Kind::ListCtrl { on_select, on_activate, .. }
                            | Kind::Tree { on_select, on_activate, .. } => {
                                // Consistent selection vocabulary: onSelect
                                // and onChange both bind the selection event
                                // on every selection widget.
                                if name == "onSelect" || change {
                                    *on_select = Some(f);
                                } else if name == "onActivate" || name == "onDoubleClick" {
                                    // double click == the activate event (wx
                                    // EVT_LISTBOX_DCLICK parity)
                                    *on_activate = Some(f);
                                }
                            }
                            Kind::Choice { on_select, .. } if name == "onSelect" || change => {
                                *on_select = Some(f)
                            }
                            _ => {}
                        }
                    }
                    Ok(Value::Null)
                })
            }
            "setSizer" | "setPanel" => {
                let sz = args.first().cloned().unwrap_or(Value::Null);
                let szid = obj_of(&sz);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Panel { sizer, .. }) => {
                        *sizer = szid;
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("setSizer requires a panel")),
                })
            }
            "add" => {
                let w = args.first().cloned().unwrap_or(Value::Null);
                let wid = match obj_of(&w) {
                    Some(i) => i,
                    None => return err(MsErr::ty("sizer.add requires a widget")),
                };
                let proportion = int_arg(&args, 1, 0);
                let mut flags = int_arg(&args, 2, 0);
                let border = int_arg(&args, 3, 0);
                // Ergonomic default: a border with no explicit side flags
                // applies to all four sides, so scripts write
                // add(w, 1, gui.EXPAND, 4) instead of
                // add(w, 1, gui.EXPAND + gui.ALL, 4).
                if border > 0 && flags & (LEFT | RIGHT | TOP | BOTTOM) == 0 {
                    flags |= ALL;
                }
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::BoxSizer { items, .. }) | Some(Kind::GridSizer { items, .. }) => {
                        items.push(SizerItem { widget: wid, proportion, flags, border });
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("add requires a sizer")),
                })
            }
            "addStretchSpacer" => {
                // wx parity: AddStretchSpacer(prop=1) -- stretch, not fixed.
                let proportion = int_arg(&args, 0, 1);
                st_call(&st, |s| {
                    let is_sizer = matches!(s.get(id), Some(Kind::BoxSizer { .. }));
                    if is_sizer {
                        let stretch = s.add_widget(Kind::Panel { sizer: None, dialog: None });
                        if let Some(Kind::BoxSizer { items, .. }) = s.get_mut(id) {
                            items.push(SizerItem { widget: stretch, proportion, flags: EXPAND, border: 0 });
                        }
                        Ok::<Value, Signal>(Value::Null)
                    } else {
                        err(MsErr::ty("addStretchSpacer requires a sizer"))
                    }
                })
            }
            // Consistent selection vocabulary: appendItem works on every
            // list-like widget (listBox, choice, tree); addItem is its alias.
            "addItem" | "appendItem" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ListBox { items, .. })
                    | Some(Kind::Choice { items, .. }) => {
                        items.push(t);
                        Ok(Value::num((items.len() - 1) as f64))
                    }
                    Some(Kind::Tree { children, .. }) => {
                        let parent = t;
                        let text = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                        let key = if parent == "/" { String::new() } else { parent };
                        if !children.iter().any(|(p, _)| *p == key) {
                            children.push((key.clone(), Vec::new()));
                        }
                        for (p, kids) in children.iter_mut() {
                            if *p == key {
                                kids.push(text.clone());
                            }
                        }
                        let path = if key.is_empty() {
                            text
                        } else {
                            format!("{}/{}", key, text)
                        };
                        if !children.iter().any(|(p, _)| *p == path) {
                            children.push((path.clone(), Vec::new()));
                        }
                        Ok(Value::str(path))
                    }
                    Some(Kind::ListCtrl { rows, .. }) => {
                        rows.push(vec![t]);
                        Ok(Value::num((rows.len() - 1) as f64))
                    }
                    _ => err(MsErr::ty("addItem requires a listBox, choice, treeCtrl or listCtrl")),
                })
            }
            "setItems" => {
                let mut items: Vec<String> = Vec::new();
                if let Some(Value::List(l)) = args.first() {
                    for v in l.borrow().iter() {
                        items.push(v.display());
                    }
                }
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ListBox { items: it, .. }) | Some(Kind::Choice { items: it, .. }) => {
                        *it = items;
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("setItems requires a listBox or choice")),
                })
            }
            "getItems" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListBox { items, .. }) | Some(Kind::Choice { items, .. }) => {
                    Ok(Value::list(items.iter().map(|t| Value::str(t.clone())).collect()))
                }
                _ => err(MsErr::ty("getItems requires a listBox or choice")),
            }),
            "clear" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::ListBox { items, sel, .. }) => {
                    items.clear();
                    *sel = None;
                    Ok(Value::Null)
                }
                Some(Kind::ListCtrl { rows, sel, .. }) => {
                    rows.clear();
                    *sel = None;
                    Ok(Value::Null)
                }
                Some(Kind::BoxSizer { items, .. }) | Some(Kind::GridSizer { items, .. }) => {
                    items.clear();
                    Ok(Value::Null)
                }
                Some(Kind::Tree { children, sel, expanded, .. }) => {
                    children.clear();
                    children.push((String::new(), Vec::new()));
                    *sel = None;
                    *expanded = Vec::new();
                    Ok(Value::Null)
                }
                Some(Kind::HtmlView { content, .. }) => {
                    *content = String::new();
                    Ok(Value::Null)
                }
                Some(Kind::GridView { cells, row_labels, .. }) => {
                    for row in cells.iter_mut() {
                        for c in row.iter_mut() {
                            *c = String::new();
                        }
                    }
                    row_labels.clear();
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "getSelection" | "getSelectedRow" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListBox { sel, .. }) | Some(Kind::ListCtrl { sel, .. }) => {
                    Ok(Value::num(sel.map(|i| i as f64).unwrap_or(-1.0)))
                }
                Some(Kind::Tabs { cur, .. }) => Ok(Value::num(*cur as f64)),
                Some(Kind::Tree { sel, .. }) => match sel {
                    Some(p) => Ok(Value::str(p.clone())),
                    None => Ok(Value::Null),
                },
                _ => Ok(Value::num(-1.0)),
            }),
            "setSelection" => {
                let i = int_arg(&args, 0, -1);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ListBox { sel, .. }) | Some(Kind::ListCtrl { sel, .. }) => {
                        *sel = if i < 0 { None } else { Some(i) };
                        Ok(Value::Null)
                    }
                    Some(Kind::Tabs { cur, .. }) => {
                        *cur = i.max(0) as usize;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "addColumn" => {
                let cname = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ListCtrl { cols, .. }) => {
                        cols.push(cname);
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("addColumn requires a listCtrl")),
                })
            }
            "addRow" => {
                let mut row: Vec<String> = Vec::new();
                if let Some(Value::List(l)) = args.first() {
                    for v in l.borrow().iter() {
                        row.push(v.display());
                    }
                }
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ListCtrl { rows, .. }) => {
                        rows.push(row);
                        Ok(Value::num((rows.len() - 1) as f64))
                    }
                    _ => err(MsErr::ty("addRow requires a listCtrl")),
                })
            }
            // Python parity: MSListCtrl.getRowCount / getColumnCount
            // (wx GetItemCount / GetColumnCount); also valid on listBox
            // (item count) and grid (row/column counts).
            "getRowCount" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListCtrl { rows, .. }) => Ok(Value::num(rows.len() as f64)),
                Some(Kind::ListBox { items, .. }) => Ok(Value::num(items.len() as f64)),
                Some(Kind::GridView { rows, .. }) => Ok(Value::num(*rows as f64)),
                _ => Ok(Value::num(0.0)),
            }),
            "getColumnCount" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListCtrl { cols, .. }) => Ok(Value::num(cols.len() as f64)),
                Some(Kind::GridView { cols, .. }) => Ok(Value::num(*cols as f64)),
                _ => Ok(Value::num(0.0)),
            }),

            // ==== widget base API (Python MSWidget/MSFrame parity) ====
            "getName" => st_call(&st, |s| {
                Ok(Value::str(s.meta_get(id).name.clone().unwrap_or_default()))
            }),
            "setName" => st_call(&st, |s| {
                let n = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                s.meta_of(id).name = Some(n);
                Ok(Value::Null)
            }),
            "id" => Ok(Value::num(id as f64)),
            "getParent" => {
                let parent = st.borrow().meta_get(id).parent;
                match parent {
                    Some(p) => Ok(wrap_widget(st, p)),
                    None => Ok(Value::Null),
                }
            }
            "getPosition" => st_call(&st, |s| {
                let pos = s.meta_get(id).pos.unwrap_or((0.0, 0.0));
                let mut m = ms_core::value::MapT::new();
                m.insert(Value::str("x"), Value::num(pos.0));
                m.insert(Value::str("y"), Value::num(pos.1));
                Ok(Value::map(m))
            }),
            "setPosition" => st_call(&st, |s| {
                let x = num_arg(&args, 0, 0.0);
                let y = num_arg(&args, 1, 0.0);
                s.meta_of(id).pos = Some((x, y));
                Ok(Value::Null)
            }),
            "getSize" => st_call(&st, |s| {
                let sz = s.meta_get(id).size.unwrap_or((0.0, 0.0));
                let mut m = ms_core::value::MapT::new();
                m.insert(Value::str("width"), Value::num(sz.0));
                m.insert(Value::str("height"), Value::num(sz.1));
                Ok(Value::map(m))
            }),
            "setSize" => st_call(&st, |s| {
                let w = num_arg(&args, 0, 0.0);
                let h = num_arg(&args, 1, 0.0);
                s.meta_of(id).size = Some((w, h));
                Ok(Value::Null)
            }),
            "setMaxSize" => st_call(&st, |s| {
                let w = num_arg(&args, 0, 0.0);
                let h = num_arg(&args, 1, 0.0);
                s.meta_of(id).max_size = Some((w, h));
                Ok(Value::Null)
            }),
            "getHeightLock" => st_call(&st, |s| {
                Ok(Value::num(s.meta_get(id).height_lock as i64 as f64))
            }),
            "setHeightLock" => st_call(&st, |s| {
                let f = matches!(args.first(), Some(v) if v.truth());
                s.meta_of(id).height_lock = f;
                Ok(Value::Null)
            }),
            "setBackground" | "setBackgroundColour" => st_call(&st, |s| {
                let r = num_arg(&args, 0, 0.0).clamp(0.0, 255.0) as u8;
                let g = num_arg(&args, 1, 0.0).clamp(0.0, 255.0) as u8;
                let b = num_arg(&args, 2, 0.0).clamp(0.0, 255.0) as u8;
                s.meta_of(id).bg = Some([r, g, b]);
                Ok(Value::Null)
            }),
            "setForeground" => st_call(&st, |s| {
                let r = num_arg(&args, 0, 0.0).clamp(0.0, 255.0) as u8;
                let g = num_arg(&args, 1, 0.0).clamp(0.0, 255.0) as u8;
                let b = num_arg(&args, 2, 0.0).clamp(0.0, 255.0) as u8;
                s.meta_of(id).fg = Some([r, g, b]);
                Ok(Value::Null)
            }),
            "isShown" => st_call(&st, |s| {
                Ok(Value::num(s.meta_get(id).shown as i64 as f64))
            }),
            "isEnabled" => st_call(&st, |s| {
                Ok(Value::num(s.meta_get(id).enabled as i64 as f64))
            }),
            "setEnabled" => st_call(&st, |s| {
                let f = matches!(args.first(), Some(v) if v.truth());
                s.meta_of(id).enabled = f;
                Ok(Value::Null)
            }),
            "isEditable" => st_call(&st, |s| match s.get(id) {
                Some(Kind::TextField { .. }) => Ok(Value::num(1.0)),
                Some(Kind::MultiText { read_only, .. }) => {
                    Ok(Value::num((!*read_only) as i64 as f64))
                }
                Some(Kind::GridView { editable, .. }) => {
                    Ok(Value::num(*editable as i64 as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "getTitle" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Panel { dialog: Some(d), .. }) => Ok(Value::str(d.title.clone())),
                _ => Ok(Value::str(s.title.clone())),
            }),
            "createStatusBar" => st_call(&st, |s| {
                let n = int_arg(&args, 0, 1).max(1) as usize;
                s.status_fields = n;
                s.status = vec![String::new(); n];
                Ok(Value::Null)
            }),
            "setStatusText" => st_call(&st, |s| {
                let txt = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let f = int_arg(&args, 1, 0).max(0) as usize;
                if s.status_fields == 0 {
                    s.status_fields = 1;
                }
                while s.status.len() <= f {
                    s.status.push(String::new());
                }
                if f >= s.status_fields {
                    s.status_fields = f + 1;
                }
                s.status[f] = txt;
                Ok(Value::Null)
            }),
            "iconize" => st_call(&st, |s| {
                s.pending_action = Some(crate::state::ViewportAction::Minimize);
                Ok(Value::Null)
            }),
            "maximize" => st_call(&st, |s| {
                s.pending_action = Some(crate::state::ViewportAction::Maximize);
                Ok(Value::Null)
            }),
            "restore" => st_call(&st, |s| {
                s.pending_action = Some(crate::state::ViewportAction::Restore);
                Ok(Value::Null)
            }),
            "onResize" => st_call(&st, |s| {
                let f = args.first().cloned().unwrap_or(Value::Null);
                s.on_resize = if matches!(f, Value::Null) { None } else { Some(f) };
                Ok(Value::Null)
            }),
            "onDpiChanged" => st_call(&st, |s| {
                let f = args.first().cloned().unwrap_or(Value::Null);
                s.on_dpi_changed = if matches!(f, Value::Null) { None } else { Some(f) };
                Ok(Value::Null)
            }),
            "setToolBar" => st_call(&st, |s| {
                if let Some(tid) = args.first().and_then(|v| obj_of(v)) {
                    s.toolbar = Some(tid);
                }
                Ok(Value::Null)
            }),
            "destroy" => st_call(&st, |s| {
                s.widgets.get_mut(id).map(|w| *w = None);
                s.meta.remove(&id);
                // Drop the widget from every sizer / container holding it.
                for slot in s.widgets.iter_mut() {
                    match slot {
                        Some(Kind::BoxSizer { items, .. })
                        | Some(Kind::GridSizer { items, .. }) => {
                            items.retain(|it| it.widget != id);
                        }
                        Some(Kind::Tabs { pages, .. }) => {
                            pages.retain(|p| *p != id);
                        }
                        Some(Kind::Splitter { first, second, .. }) => {
                            if *first == Some(id) {
                                *first = None;
                            }
                            if *second == Some(id) {
                                *second = None;
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Value::Null)
            }),
            // Generic event binder: widget.on("click", fn) == widget.onClick(fn).
            // Event names follow gui.py's _event_map().
            "on" => st_call(&st, |s| {
                let evname = args.first().map(|v| v.display()).unwrap_or_default();
                let f = args.get(1).cloned().unwrap_or(Value::Null);
                let f = if matches!(f, Value::Null) { None } else { Some(f) };
                set_event_handler(s, id, &evname, f)
            }),
            "unbind" => st_call(&st, |s| {
                let evname = args.first().map(|v| v.display()).unwrap_or_default();
                clear_event_handler(s, id, &evname)
            }),

            // ==== list/choice API (Python MSListBox/MSChoice/MSComboBox) ====
            "appendItems" => st_call(&st, |s| {
                let mut vals: Vec<String> = Vec::new();
                if let Some(Value::List(l)) = args.first() {
                    for v in l.borrow().iter() {
                        vals.push(v.display());
                    }
                }
                match s.get_mut(id) {
                    Some(Kind::ListBox { items, .. }) | Some(Kind::Choice { items, .. }) => {
                        items.extend(vals);
                        Ok(Value::Null)
                    }
                    Some(Kind::ListCtrl { rows, .. }) => {
                        for t in vals {
                            rows.push(vec![t]);
                        }
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                }
            }),
            "delete" => st_call(&st, |s| {
                let i = int_arg(&args, 0, -1);
                match s.get_mut(id) {
                    Some(Kind::ListBox { items, sel, .. }) => {
                        if i >= 0 && (i as usize) < items.len() {
                            items.remove(i as usize);
                            if *sel == Some(i) {
                                *sel = None;
                            } else if let Some(x) = *sel {
                                if x > i {
                                    *sel = Some(x - 1);
                                }
                            }
                        }
                        Ok(Value::Null)
                    }
                    Some(Kind::Choice { items, sel, .. }) => {
                        if i >= 0 && (i as usize) < items.len() && (i as usize) != *sel {
                            items.remove(i as usize);
                            if (i as usize) < *sel {
                                *sel -= 1;
                            }
                        }
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                }
            }),
            "getCount" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListBox { items, .. }) | Some(Kind::Choice { items, .. }) => {
                    Ok(Value::num(items.len() as f64))
                }
                Some(Kind::ListCtrl { rows, .. }) => Ok(Value::num(rows.len() as f64)),
                // tree: wx TreeCtrl.GetCount() counts every item, roots
                // included.
                Some(Kind::Tree { children, .. }) => Ok(Value::num(
                    (children.len() + children.iter().map(|(_, k)| k.len()).sum::<usize>()) as f64,
                )),
                _ => Ok(Value::num(0.0)),
            }),
            "getString" => st_call(&st, |s| {
                let i = int_arg(&args, 0, -1);
                match s.get(id) {
                    Some(Kind::ListBox { items, .. }) | Some(Kind::Choice { items, .. }) => {
                        Ok(Value::str(items.get(i.max(0) as usize).cloned().unwrap_or_default()))
                    }
                    _ => Ok(Value::str("")),
                }
            }),
            "getSelectedValue" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListBox { items, sel, .. }) => match sel {
                    Some(i) if (*i as usize) < items.len() => {
                        Ok(Value::str(items[*i as usize].clone()))
                    }
                    _ => Ok(Value::Null),
                },
                Some(Kind::Choice { items, sel, .. }) => {
                    Ok(items
                        .get(*sel)
                        .map(|t| Value::str(t.clone()))
                        .unwrap_or(Value::Null))
                }
                _ => Ok(Value::Null),
            }),
            "getCell" => st_call(&st, |s| {
                let r = int_arg(&args, 0, -1);
                let c = int_arg(&args, 1, 0);
                match s.get(id) {
                    Some(Kind::ListCtrl { rows, .. }) => Ok(Value::str(
                        rows.get(r.max(0) as usize)
                            .and_then(|row| row.get(c.max(0) as usize))
                            .cloned()
                            .unwrap_or_default(),
                    )),
                    Some(Kind::GridView { cells, .. }) => Ok(Value::str(
                        cells.get(r.max(0) as usize)
                            .and_then(|row| row.get(c.max(0) as usize))
                            .cloned()
                            .unwrap_or_default(),
                    )),
                    _ => Ok(Value::str("")),
                }
            }),
            "selectRow" => st_call(&st, |s| {
                let r = int_arg(&args, 0, -1);
                match s.get_mut(id) {
                    Some(Kind::ListCtrl { sel, .. }) => {
                        *sel = if r >= 0 { Some(r) } else { None };
                        Ok(Value::Null)
                    }
                    Some(Kind::ListBox { sel, .. }) => {
                        *sel = if r >= 0 { Some(r) } else { None };
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                }
            }),
            "onColumnClick" => st_call(&st, |s| {
                let f = args.first().cloned().unwrap_or(Value::Null);
                match s.get_mut(id) {
                    Some(Kind::ListCtrl { on_col_click, .. }) => {
                        *on_col_click = if matches!(f, Value::Null) { None } else { Some(f) };
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("onColumnClick requires a listCtrl")),
                }
            }),

            // ==== misc widget API ====
            "getPageTitle" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Tabs { titles, .. }) => {
                    let i = int_arg(&args, 0, 0);
                    Ok(Value::str(titles.get(i.max(0) as usize).cloned().unwrap_or_default()))
                }
                _ => Ok(Value::str("")),
            }),
            "getSashPosition" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Splitter { sash, .. }) => Ok(Value::num(*sash as f64)),
                _ => Ok(Value::num(0.0)),
            }),
            "isVertical" => st_call(&st, |s| match s.get(id) {
                Some(Kind::StaticLine { vertical }) => Ok(Value::num(*vertical as i64 as f64)),
                Some(Kind::Splitter { vertical, .. }) => Ok(Value::num(*vertical as i64 as f64)),
                _ => Ok(Value::num(0.0)),
            }),
            "isIndeterminate" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Gauge { max, .. }) => Ok(Value::num((*max <= 0.0) as i64 as f64)),
                _ => Ok(Value::num(0.0)),
            }),
            "setIndeterminate" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::Gauge { max, val }) => {
                    // Python parity: range 0 == indeterminate (pulse mode)
                    let f = matches!(args.first(), Some(v) if v.truth());
                    if f {
                        *max = 0.0;
                    } else {
                        if *max <= 0.0 {
                            *max = 100.0;
                        }
                        *val = val.clamp(0.0, *max);
                    }
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "addSpacer" => st_call(&st, |s| {
                let size = num_arg(&args, 0, 0.0) as f32;
                let sid = s.add_widget(Kind::Spacer { size });
                match s.get_mut(id) {
                    Some(Kind::BoxSizer { items, .. })
                    | Some(Kind::GridSizer { items, .. }) => {
                        items.push(SizerItem { widget: sid, proportion: 0, flags: 0, border: 0 });
                    }
                    _ => {}
                }
                Ok(Value::Null)
            }),
            "setScaleMode" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::ImageWidget { scale_mode, .. }) => {
                    let m = args.first().map(|v| v.display()).unwrap_or_default();
                    if ["normal", "stretch", "aspect_fit", "aspect_fill"].contains(&m.as_str()) {
                        *scale_mode = m;
                    }
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            // scrolledWindow scroll rate: the egui engine scrolls by content
            // size; the rate itself is not configurable. Accepted no-op.
            "setScrollRate" => {
                let x = num_arg(&args, 0, 0.0);
                let y = num_arg(&args, 1, 0.0);
                st_call(&st, |s| {
                    s.meta_of(id).scroll_rate = (x as f32, y as f32);
                });
                Ok(Value::Null)
            }
            // label word wrap: egui labels wrap to the available width.
            "setWrap" => Ok(Value::Null),

            // ==== text widget API (Python MSMultiText/MSRichText/MSScintilla) ====
            "appendLine" => st_call(&st, |s| {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                match s.get_mut(id) {
                    Some(Kind::MultiText { text, .. }) => {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&t);
                        text.push('\n');
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                }
            }),
            "scrollToLine" => st_call(&st, |s| {
                let line = int_arg(&args, 0, 0).max(0);
                match s.get_mut(id) {
                    Some(Kind::MultiText { text, sel_start, sel_end, pending_scroll, .. }) => {
                        // Put the cursor at the line start, then scroll to it.
                        let mut off = 0usize;
                        for (i, l) in text.split('\n').enumerate() {
                            if i == line as usize {
                                break;
                            }
                            off += l.len() + 1;
                        }
                        *sel_start = off as i64;
                        *sel_end = off as i64;
                        *pending_scroll = true;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                }
            }),
            "setLineText" => st_call(&st, |s| {
                let line = int_arg(&args, 0, 0).max(0) as usize;
                let new = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                match s.get_mut(id) {
                    Some(Kind::MultiText { text, .. }) => {
                        let mut lines: Vec<String> =
                            text.split('\n').map(|x| x.to_string()).collect();
                        if lines.len() <= line {
                            lines.resize(line + 1, String::new());
                        }
                        lines[line] = new;
                        *text = lines.join("\n");
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                }
            }),
            "canUndo" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { undo_stack, .. }) => {
                    Ok(Value::num(!undo_stack.is_empty() as i64 as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "canRedo" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { redo_stack, .. }) => {
                    Ok(Value::num(!redo_stack.is_empty() as i64 as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "setLexer" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { syntax, .. }) => {
                    let name = args.first().map(|v| v.display()).unwrap_or_default();
                    *syntax = if name.is_empty() { "text".to_string() } else { name };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "applyMiniScriptHighlight" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { syntax, .. }) => {
                    *syntax = "miniscript".to_string();
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "applyBold" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { style_bold, .. }) => {
                    *style_bold = match args.first() {
                        None | Some(Value::Null) => true,
                        Some(v) => v.truth(),
                    };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "applyItalic" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { style_italic, .. }) => {
                    *style_italic = match args.first() {
                        None | Some(Value::Null) => true,
                        Some(v) => v.truth(),
                    };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "applyUnderline" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { style_underline, .. }) => {
                    *style_underline = match args.first() {
                        None | Some(Value::Null) => true,
                        Some(v) => v.truth(),
                    };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "setFontSize" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { style_size, .. }) => {
                    *style_size = num_arg(&args, 0, 12.0) as f32;
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "setTextColor" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { text_colour, .. }) => {
                    let r = num_arg(&args, 0, 0.0).clamp(0.0, 255.0) as u8;
                    let g = num_arg(&args, 1, 0.0).clamp(0.0, 255.0) as u8;
                    let b = num_arg(&args, 2, 0.0).clamp(0.0, 255.0) as u8;
                    *text_colour = Some([r, g, b]);
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "getStyle" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText {
                    style_bold,
                    style_italic,
                    style_underline,
                    style_size,
                    ..
                }) => {
                    let mut m = ms_core::value::MapT::new();
                    m.insert(Value::str("bold"), Value::num(*style_bold as i64 as f64));
                    m.insert(Value::str("italic"), Value::num(*style_italic as i64 as f64));
                    m.insert(Value::str("underline"), Value::num(*style_underline as i64 as f64));
                    m.insert(Value::str("pointSize"), Value::num(*style_size as f64));
                    Ok(Value::map(m))
                }
                _ => Ok(Value::Null),
            }),
            // ==== searchCtrl API (Python MSSearchCtrl) ====
            "setMaxLength" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::TextField { max_len, .. }) => {
                    *max_len = int_arg(&args, 0, 0);
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "getDescriptiveText" => st_call(&st, |s| match s.get(id) {
                Some(Kind::TextField { hint, .. }) => Ok(Value::str(hint.clone())),
                _ => Ok(Value::str("")),
            }),
            "showCancelButton" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::TextField { show_cancel, .. }) => {
                    *show_cancel = match args.first() {
                        None | Some(Value::Null) => true,
                        Some(v) => v.truth(),
                    };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "showSearchButton" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::TextField { show_search, .. }) => {
                    *show_search = match args.first() {
                        None | Some(Value::Null) => true,
                        Some(v) => v.truth(),
                    };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "onSearch" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::TextField { on_search, .. }) => {
                    let f = args.first().cloned().unwrap_or(Value::Null);
                    *on_search = if matches!(f, Value::Null) { None } else { Some(f) };
                    Ok(Value::Null)
                }
                _ => err(MsErr::ty("onSearch requires a searchCtrl")),
            }),
            "onCancel" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::TextField { on_cancel, .. }) => {
                    let f = args.first().cloned().unwrap_or(Value::Null);
                    *on_cancel = if matches!(f, Value::Null) { None } else { Some(f) };
                    Ok(Value::Null)
                }
                _ => err(MsErr::ty("onCancel requires a searchCtrl")),
            }),

            // ==== webView API (Python MSWebView; egui cannot render web
            // content -- the URL/history/events work, the page area shows a
            // notice) ====
            "loadURL" => {
                let (mut nav, mut load) = (None, None);
                let _ = st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::WebView { url, title, history, idx, on_navigate, on_loaded, .. }) => {
                        let u = args.first().map(|v| v.display()).unwrap_or_default();
                        *title = url_host(&u);
                        history.truncate(*idx + 1);
                        history.push(u.clone());
                        *idx = history.len() - 1;
                        *url = u.clone();
                        nav = on_navigate.clone();
                        load = on_loaded.clone();
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("loadURL requires a webView")),
                });
                if let Some(f) = nav {
                    st.borrow_mut().queue_call(f, vec![Value::str(
                        args.first().map(|v| v.display()).unwrap_or_default(),
                    )]);
                }
                if let Some(f) = load {
                    st.borrow_mut().queue_call(f, vec![Value::str(
                        st.borrow().get(id).map(|k| match k {
                            Kind::WebView { url, .. } => url.clone(),
                            _ => String::new(),
                        }).unwrap_or_default(),
                    )]);
                }
                Ok(Value::Null)
            }
            "reload" => {
                let f = st.borrow().get(id).and_then(|k| match k {
                    Kind::WebView { on_loaded, .. } => on_loaded.clone(),
                    _ => None,
                });
                if let Some(f) = f {
                    let u = st.borrow().get(id).map(|k| match k {
                        Kind::WebView { url, .. } => url.clone(),
                        _ => String::new(),
                    }).unwrap_or_default();
                    st.borrow_mut().queue_call(f, vec![Value::str(u)]);
                }
                Ok(Value::Null)
            }
            "goBack" => {
                let mut loaded: Option<Value> = None;
                let _ = st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::WebView { url, history, idx, on_loaded, .. }) => {
                        if *idx > 0 {
                            *idx -= 1;
                            *url = history[*idx].clone();
                            loaded = on_loaded.clone();
                        }
                        Ok::<Value, Signal>(Value::Null)
                    }
                    _ => Ok(Value::Null),
                });
                if let Some(f) = loaded {
                    let u = st.borrow().get(id).map(|k| match k {
                        Kind::WebView { url, .. } => url.clone(),
                        _ => String::new(),
                    }).unwrap_or_default();
                    st.borrow_mut().queue_call(f, vec![Value::str(u)]);
                }
                Ok(Value::Null)
            }
            "goForward" => {
                let mut loaded: Option<Value> = None;
                let _ = st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::WebView { url, history, idx, on_loaded, .. }) => {
                        if *idx + 1 < history.len() {
                            *idx += 1;
                            *url = history[*idx].clone();
                            loaded = on_loaded.clone();
                        }
                        Ok::<Value, Signal>(Value::Null)
                    }
                    _ => Ok(Value::Null),
                });
                if let Some(f) = loaded {
                    let u = st.borrow().get(id).map(|k| match k {
                        Kind::WebView { url, .. } => url.clone(),
                        _ => String::new(),
                    }).unwrap_or_default();
                    st.borrow_mut().queue_call(f, vec![Value::str(u)]);
                }
                Ok(Value::Null)
            }
            "canGoBack" => st_call(&st, |s| match s.get(id) {
                Some(Kind::WebView { idx, .. }) => Ok(Value::num((*idx > 0) as i64 as f64)),
                _ => Ok(Value::num(0.0)),
            }),
            "canGoForward" => st_call(&st, |s| match s.get(id) {
                Some(Kind::WebView { idx, history, .. }) => {
                    Ok(Value::num((*idx + 1 < history.len()) as i64 as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "onLoaded" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::WebView { on_loaded, .. }) => {
                    let f = args.first().cloned().unwrap_or(Value::Null);
                    *on_loaded = if matches!(f, Value::Null) { None } else { Some(f) };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "onNavigate" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::WebView { on_navigate, .. }) => {
                    let f = args.first().cloned().unwrap_or(Value::Null);
                    *on_navigate = if matches!(f, Value::Null) { None } else { Some(f) };
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "stop" => Ok(Value::Null),
            "runScript" => {
                // No JS engine in the egui build; Python returns the result
                // string, so return an empty one.
                Ok(Value::str(""))
            }
            "setMin" => {
                let v = num_arg(&args, 0, 0.0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Slider { min, .. }) => {
                        *min = v;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setMax" => {
                let v = num_arg(&args, 0, 100.0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Slider { max, .. }) => {
                        *max = v;
                        Ok(Value::Null)
                    }
                    Some(Kind::Gauge { max, .. }) => {
                        *max = v;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getMin" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Slider { min, .. }) => Ok(Value::num(*min)),
                _ => Ok(Value::num(0.0)),
            }),
            "getMax" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Slider { max, .. }) | Some(Kind::Gauge { max, .. }) => Ok(Value::num(*max)),
                _ => Ok(Value::num(100.0)),
            }),
            "pulse" => Ok(Value::Null),
            "addPage" => {
                let a = args.first().cloned().unwrap_or(Value::Null);
                let b = args.get(1).cloned().unwrap_or(Value::Null);
                let (panel, title) = if obj_of(&a).is_some() {
                    (obj_of(&a).unwrap(), GuiState::label_of(&b))
                } else {
                    (obj_of(&b).unwrap_or(usize::MAX), GuiState::label_of(&a))
                };
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Tabs { titles, pages, .. }) => {
                        titles.push(title);
                        pages.push(panel);
                        Ok(Value::num((titles.len() - 1) as f64))
                    }
                    _ => err(MsErr::ty("addPage requires a tabs widget")),
                })
            }
            "splitHorizontally" | "splitVertically" => {
                let a = args.first().cloned().unwrap_or(Value::Null);
                let b = args.get(1).cloned().unwrap_or(Value::Null);
                let aid = obj_of(&a);
                let bid = obj_of(&b);
                let px = if args.len() > 2 {
                    Some(num_arg(&args, 2, 0.0))
                } else {
                    None
                };
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Splitter { vertical, first, second, pending_sash, .. }) => {
                        // wx semantics: splitHorizontally puts a horizontal
                        // bar between a top and a bottom pane (vertical
                        // stack); splitVertically puts panes side by side.
                        *vertical = name == "splitHorizontally";
                        *first = aid;
                        *second = bid;
                        *pending_sash = px;
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("splitHorizontally/splitVertically requires a splitter")),
                })
            }
            "setFirst" | "setSecond" => {
                let w = args.first().cloned().unwrap_or(Value::Null);
                let wid = obj_of(&w);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Splitter { first, second, .. }) => {
                        if name == "setFirst" {
                            *first = wid;
                        } else {
                            *second = wid;
                        }
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("setFirst/setSecond requires a splitter")),
                })
            }
            "setSash" | "setSashPosition" => {
                let v = num_arg(&args, 0, 500.0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Splitter { pending_sash, .. }) => {
                        *pending_sash = Some(v);
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setOrientation" => {
                let vert = matches!(args.first(), Some(v) if v.display().starts_with('v'));
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::BoxSizer { vertical, .. })
                    | Some(Kind::Splitter { vertical, .. })
                    | Some(Kind::StaticLine { vertical, .. }) => {
                        *vertical = vert;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "show" | "hide" => {
                let show = name == "show";
                st_call(&st, |s| {
                    if let Some(Kind::Panel { dialog: Some(d), .. }) = s.get_mut(id) {
                        d.open = show;
                    }
                    Ok(Value::Null)
                })
            }
            "setTitle" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| {
                    match s.get_mut(id) {
                        Some(Kind::Panel { dialog: Some(d), .. }) => d.title = t,
                        _ => s.title = t,
                    }
                    Ok::<Value, Signal>(Value::Null)
                })
            }
            // frame.center() -- centre the window on its monitor when the
            // event loop starts. Python parity: wx frame.Centre(); ide.txt,
            // notepad_ide.txt and demogui.txt all call this before show().
            "center" | "centre" => {
                st_call(&st, |s| {
                    s.center = true;
                    Ok::<Value, Signal>(Value::Null)
                })
            }
            "focus" | "setFocus" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { pending_focus, .. })
                | Some(Kind::TextField { pending_focus, .. }) => {
                    *pending_focus = true;
                    Ok(Value::Null)
                }
                Some(_) => Ok(Value::Null),
                None => err(MsErr::null("stale widget reference")),
            }),
            "enable" | "disable" | "refresh" | "setMinSize" | "fit" | "layout"
            | "setFont" | "setTooltip" => Ok(Value::Null),
            "setDescriptiveText" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::TextField { hint, .. }) | Some(Kind::MultiText { hint, .. }) => {
                        *hint = t;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "onEnter" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::TextField { on_enter, .. }) => {
                        *on_enter = if matches!(f, Value::Null) { None } else { Some(f) };
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("onEnter requires a textField")),
                })
            }
            "gotoLine" => {
                let target = int_arg(&args, 0, 0).max(0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { text, pending_range, pending_scroll, pending_focus, .. }) => {
                        let mut idx = 0usize;
                        let mut ln = 0i64;
                        for c in text.chars() {
                            if ln >= target {
                                break;
                            }
                            if c == '\n' {
                                ln += 1;
                            }
                            idx += 1;
                        }
                        let idx = idx as i64;
                        *pending_range = Some((idx, idx));
                        *pending_scroll = true;
                        *pending_focus = true;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getLineCount" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { text, .. }) => {
                    Ok(Value::num(text.split('\n').count() as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "appendText" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(k) => {
                        if !t.is_empty() {
                            push_undo_if_editable(k);
                        }
                        if let Kind::MultiText { text, .. } = k {
                            text.push_str(&t);
                            return Ok(Value::Null);
                        }
                        err(MsErr::ty("appendText requires a text editor"))
                    }
                    None => err(MsErr::null("stale widget reference")),
                })
            }
            "clearAll" => st_call(&st, |s| match s.get_mut(id) {
                Some(k) => {
                    push_undo_if_editable(k);
                    if let Kind::MultiText { text, sel_start, sel_end, .. } = k {
                        text.clear();
                        *sel_start = 0;
                        *sel_end = 0;
                    }
                    Ok(Value::Null)
                }
                None => Ok(Value::Null),
            }),
            "setReadOnly" => {
                let f = matches!(args.first(), Some(v) if v.truth());
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { read_only, .. }) => {
                        *read_only = f;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getReadOnly" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { read_only, .. }) => {
                    Ok(Value::num(*read_only as i64 as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "setLineNumbers" => {
                let f = matches!(args.first(), Some(v) if v.truth());
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { line_nums, .. }) => {
                        *line_nums = f;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setTabWidth" => {
                let n = int_arg(&args, 0, 4);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { tab_width, .. }) => {
                        *tab_width = n;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "undo" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { text, undo_stack, redo_stack, pending_range, pending_focus, .. }) => {
                    match undo_stack.pop() {
                        Some(prev) => {
                            redo_stack.push(text.clone());
                            *text = prev;
                            *pending_range = Some((0, 0));
                            *pending_focus = true;
                            Ok(Value::Null)
                        }
                        None => Ok(Value::Null),
                    }
                }
                _ => Ok(Value::Null),
            }),
            "redo" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { text, undo_stack, redo_stack, pending_range, pending_focus, .. }) => {
                    match redo_stack.pop() {
                        Some(next) => {
                            undo_stack.push(text.clone());
                            *text = next;
                            *pending_range = Some((0, 0));
                            *pending_focus = true;
                            Ok(Value::Null)
                        }
                        None => Ok(Value::Null),
                    }
                }
                _ => Ok(Value::Null),
            }),
            "cut" | "copy" => {
                let is_cut = name == "cut";
                let picked = st_call(&st, |s| match s.get(id) {
                    Some(Kind::MultiText { text, sel_start, sel_end, read_only, .. }) => {
                        let chars: Vec<char> = text.chars().collect();
                        let a = (*sel_start).max(0) as usize;
                        let b = (*sel_end).max(0) as usize;
                        let (a, b) = (a.min(b).min(chars.len()), b.max(a).min(chars.len()));
                        if b > a {
                            Ok(Some((chars[a..b].iter().collect::<String>(), a, b, *read_only)))
                        } else {
                            Ok(None)
                        }
                    }
                    _ => Ok(None),
                })?;
                match picked {
                    Some((sel, a, b, read_only)) => {
                        clip_set(&sel);
                        if is_cut && !read_only {
                            st_call(&st, |s| match s.get_mut(id) {
                                Some(k) => {
                                    push_undo(k);
                                    if let Kind::MultiText { text, sel_start, sel_end, pending_range, .. } = k {
                                        let chars: Vec<char> = text.chars().collect();
                                        let a = a.min(chars.len());
                                        let b2 = b.max(a).min(chars.len());
                                        let mut out: String = chars[..a].iter().collect();
                                        out.extend(chars[b2..].iter());
                                        *text = out;
                                        *sel_start = a as i64;
                                        *sel_end = a as i64;
                                        *pending_range = Some((a as i64, a as i64));
                                    }
                                    Ok(Value::Null)
                                }
                                None => Ok(Value::Null),
                            })?;
                        }
                        Ok(Value::Null)
                    }
                    None => Ok(Value::Null),
                }
            }
            "paste" => {
                if let Some(Kind::MultiText { read_only, .. }) = st.borrow().get(id) {
                    if *read_only {
                        return Ok(Value::Null);
                    }
                }
                let ins = clip_get();
                if ins.is_empty() {
                    return Ok(Value::Null);
                }
                st_call(&st, |s| match s.get_mut(id) {
                    Some(k) => {
                        push_undo(k);
                        if let Kind::MultiText { text, sel_start, sel_end, pending_range, .. } = k {
                            let chars: Vec<char> = text.chars().collect();
                            let a = (*sel_start).max(0) as usize;
                            let b = (*sel_end).max(0) as usize;
                            let (a, b) = (a.min(b).min(chars.len()), b.max(a).min(chars.len()));
                            let ins_chars: Vec<char> = ins.chars().collect();
                            let mut out: String = chars[..a].iter().collect();
                            out.extend(ins_chars.iter());
                            out.extend(chars[b..].iter());
                            let end = (a + ins_chars.len()) as i64;
                            *text = out;
                            *sel_start = end;
                            *sel_end = end;
                            *pending_range = Some((end, end));
                        }
                        Ok(Value::Null)
                    }
                    None => Ok(Value::Null),
                })
            }
            "setWrapMode" => {
                let f = matches!(args.first(), Some(v) if v.truth());
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { wrap, .. }) => {
                        *wrap = f;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getCurrentLine" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { text, sel_start, sel_end, .. }) => {
                    let pos = (*sel_start).min(*sel_end).max(0) as usize;
                    let chars: Vec<char> = text.chars().collect();
                    let n = chars[..pos.min(chars.len())].iter().filter(|c| **c == '\n').count();
                    Ok(Value::num(n as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "getLineText" => {
                let line = int_arg(&args, 0, 0);
                st_call(&st, |s| match s.get(id) {
                    Some(Kind::MultiText { text, .. }) => {
                        Ok(Value::str(text.split('\n').nth(line.max(0) as usize).unwrap_or("").to_string()))
                    }
                    _ => Ok(Value::str("")),
                })
            }
            "getInsertionPoint" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { sel_start, sel_end, .. }) => {
                    Ok(Value::num((*sel_start).max(*sel_end) as f64))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "setInsertionPoint" => {
                let pos = int_arg(&args, 0, 0).max(0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { pending_range, pending_focus, .. }) => {
                        *pending_range = Some((pos, pos));
                        *pending_focus = true;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getRange" => {
                let a = int_arg(&args, 0, 0);
                let b = int_arg(&args, 1, 0);
                st_call(&st, |s| match s.get(id) {
                    Some(Kind::MultiText { text, .. }) => {
                        let chars: Vec<char> = text.chars().collect();
                        let start = (a.max(0) as usize).min(chars.len());
                        let end = (b.max(0) as usize).min(chars.len());
                        let sub: String = if end > start {
                            chars[start..end].iter().collect()
                        } else {
                            String::new()
                        };
                        Ok(Value::str(sub))
                    }
                    _ => Ok(Value::str("")),
                })
            }
            "getSelectionRange" => st_call(&st, |s| match s.get(id) {
                Some(Kind::MultiText { sel_start, sel_end, .. }) => {
                    let mut m = MapT::new();
                    m.insert(Value::str("start"), Value::num(*sel_start as f64));
                    m.insert(Value::str("end"), Value::num(*sel_end as f64));
                    Ok(Value::map(m))
                }
                _ => err(MsErr::ty("getSelectionRange requires a text editor")),
            }),
            "setSelectionRange" => {
                let a = int_arg(&args, 0, 0).max(0);
                let b = int_arg(&args, 1, 0).max(0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { pending_range, pending_focus, .. }) => {
                        *pending_range = Some((a, b));
                        *pending_focus = true;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "selectAll" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::MultiText { text, pending_range, pending_focus, .. }) => {
                    let n = text.chars().count() as i64;
                    *pending_range = Some((0, n));
                    *pending_focus = true;
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "bind" => {
                let ev = args.first().map(|v| v.display()).unwrap_or_default();
                let f = args.get(1).cloned().unwrap_or(Value::Null);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::MultiText { binds, .. }) => {
                        binds.retain(|(n, _)| n != &ev);
                        if !matches!(f, Value::Null) {
                            binds.push((ev, f));
                        }
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getPageCount" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Tabs { titles, .. }) => Ok(Value::num(titles.len() as f64)),
                _ => Ok(Value::num(0.0)),
            }),
            "removePage" => {
                let i = int_arg(&args, 0, -1);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Tabs { titles, pages, cur, .. }) => {
                        if i >= 0 && (i as usize) < titles.len() {
                            titles.remove(i as usize);
                            pages.remove(i as usize);
                            if titles.is_empty() {
                                *cur = 0;
                            } else if *cur >= titles.len() {
                                *cur = titles.len() - 1;
                            }
                        }
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("removePage requires a tabs widget")),
                })
            }
            "setPageTitle" => {
                let i = int_arg(&args, 0, -1);
                let t = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Tabs { titles, .. }) => {
                        if i >= 0 && (i as usize) < titles.len() {
                            titles[i as usize] = t;
                        }
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("setPageTitle requires a tabs widget")),
                })
            }
            "addTool" => {
                let label = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let cb = args.get(1).cloned().unwrap_or(Value::Null);
                let tip = match args.get(3) {
                    None | Some(Value::Null) => label.clone(),
                    Some(v) => v.display(),
                };
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ToolBar { tools }) => {
                        tools.push(ToolDef {
                            label,
                            cb: if matches!(cb, Value::Null) { None } else { Some(cb) },
                            enabled: true,
                            tip,
                            sep: false,
                            checkable: false,
                            checked: false,
                        });
                        Ok(Value::num((tools.len() - 1) as f64))
                    }
                    _ => err(MsErr::ty("addTool requires a toolBar")),
                })
            }
            "enableTool" => {
                let i = int_arg(&args, 0, -1);
                let f = matches!(args.get(1), Some(v) if v.truth());
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ToolBar { tools }) => {
                        if let Some(t) = tools.get_mut(i.max(0) as usize) {
                            t.enabled = f;
                        }
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            // Python parity: MSBar.addCheckTool -- a checkable tool.
            "addCheckTool" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::ToolBar { tools }) => {
                    let label = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Null);
                    let tip = label.clone();
                    tools.push(ToolDef {
                        label,
                        cb: if matches!(cb, Value::Null) { None } else { Some(cb) },
                        enabled: true,
                        tip,
                        sep: false,
                        checkable: true,
                        checked: false,
                    });
                    Ok(Value::num((tools.len() - 1) as f64))
                }
                _ => err(MsErr::ty("addCheckTool requires a toolBar")),
            }),
            "getToolState" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ToolBar { tools }) => {
                    let i = int_arg(&args, 0, -1).max(0) as usize;
                    Ok(Value::num(
                        tools.get(i).map(|t| t.checked).unwrap_or(false) as i64 as f64,
                    ))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "toggleTool" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::ToolBar { tools }) => {
                    let i = int_arg(&args, 0, -1).max(0) as usize;
                    if let Some(t) = tools.get_mut(i) {
                        t.checked = match args.get(1) {
                            None | Some(Value::Null) => !t.checked,
                            Some(v) => v.truth(),
                        };
                    }
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "setToolBitmapSize" => Ok(Value::Null),
            "addSeparator" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::ToolBar { tools }) => {
                    tools.push(ToolDef {
                        label: String::new(),
                        cb: None,
                        enabled: true,
                        tip: String::new(),
                        sep: true,
                        checkable: false,
                        checked: false,
                    });
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "showModal" => st_call(&st, |s| {
                if let Some(Kind::Panel { dialog: Some(d), .. }) = s.get_mut(id) {
                    d.open = true;
                }
                if !s.dialogs.contains(&id) {
                    s.dialogs.push(id);
                }
                Ok(Value::Null)
            }),
            "endModal" => st_call(&st, |s| {
                if let Some(Kind::Panel { dialog: Some(d), .. }) = s.get_mut(id) {
                    d.open = false;
                }
                Ok(Value::Null)
            }),
            "setMenuBar" => {
                let mb = args.first().cloned().unwrap_or(Value::Null);
                let menus = match &mb {
                    Value::Foreign(h) => h
                        .as_any()
                        .downcast_ref::<MenuBarObj>()
                        .map(|m| m.menus.clone()),
                    _ => None,
                };
                match menus {
                    Some(m) => {
                        st.borrow_mut().menu_bar = Some(m);
                        Ok(Value::Null)
                    }
                    None => err(MsErr::ty("setMenuBar requires a gui.menuBar")),
                }
            }
            "quit" | "close" => {
                st.borrow_mut().request_close();
                Ok(Value::Null)
            }
            "onClose" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st.borrow_mut().on_close = if matches!(f, Value::Null) { None } else { Some(f) };
                Ok(Value::Null)
            }
            "expandAll" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::Tree { children, expanded, .. }) => {
                    *expanded = children
                        .iter()
                        .filter(|(p, kids)| !p.is_empty() && !kids.is_empty())
                        .map(|(p, _)| p.clone())
                        .collect();
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "collapseAll" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::Tree { expanded, .. }) => {
                    expanded.clear();
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }),
            "setBitmap" => {
                let p = args.first().map(|v| v.display()).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ImageWidget { path, .. }) => {
                        *path = p;
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("setBitmap requires an image widget")),
                })
            }
            "getBitmap" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ImageWidget { path, .. }) => Ok(Value::str(path.clone())),
                _ => Ok(Value::str("")),
            }),
            "getURL" => st_call(&st, |s| match s.get(id) {
                Some(Kind::Hyperlink { url, .. }) => Ok(Value::str(url.clone())),
                _ => Ok(Value::str("")),
            }),
            "setURL" => {
                let u = args.first().map(|v| v.display()).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Hyperlink { url, .. }) => {
                        *url = u;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setDate" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::Calendar { y, m, day }) => {
                    *y = int_arg(&args, 0, *y);
                    *m = int_arg(&args, 1, *m).clamp(1, 12);
                    *day = int_arg(&args, 2, *day).clamp(1, days_in_month(*y, *m));
                    Ok(Value::Null)
                }
                _ => err(MsErr::ty("setDate requires a calendar")),
            }),
            "getColour" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ColourPicker { rgb }) => Ok(colour_map(rgb)),
                _ => Ok(Value::Null),
            }),
            "setColour" => st_call(&st, |s| match s.get_mut(id) {
                Some(Kind::ColourPicker { rgb }) => {
                    *rgb = [
                        int_arg(&args, 0, 0).clamp(0, 255) as u8,
                        int_arg(&args, 1, 0).clamp(0, 255) as u8,
                        int_arg(&args, 2, 0).clamp(0, 255) as u8,
                    ];
                    Ok(Value::Null)
                }
                _ => err(MsErr::ty("setColour requires a colourPicker")),
            }),
            "getSelectedFont" => st_call(&st, |s| match s.get(id) {
                Some(Kind::FontPicker { face, size, bold, italic }) => {
                    let mut m = MapT::new();
                    m.insert(Value::str("face"), Value::str(face.clone()));
                    m.insert(Value::str("pointSize"), Value::num(*size as f64));
                    m.insert(Value::str("bold"), Value::num(*bold as i64 as f64));
                    m.insert(Value::str("italic"), Value::num(*italic as i64 as f64));
                    Ok(Value::map(m))
                }
                _ => Ok(Value::Null),
            }),
            "getPath" => st_call(&st, |s| match s.get(id) {
                Some(Kind::DirPicker { path }) | Some(Kind::FilePicker { path, .. }) => {
                    Ok(Value::str(path.clone()))
                }
                _ => Ok(Value::str("")),
            }),
            "setPath" => {
                let p = args.first().map(|v| v.display()).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::DirPicker { path }) | Some(Kind::FilePicker { path, .. }) => {
                        *path = p;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setPage" | "setMarkdown" | "setHtml" => {
                let c = args.first().map(|v| v.display()).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::HtmlView { content, markdown }) => {
                        *content = c;
                        if name == "setMarkdown" {
                            *markdown = true;
                        } else if name == "setHtml" || name == "setPage" {
                            *markdown = name == "setPage" && *markdown;
                        }
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty(&format!("{} requires an htmlWindow or markdownView", name))),
                })
            }
            "appendPage" | "appendMarkdown" => {
                let c = args.first().map(|v| v.display()).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::HtmlView { content, .. }) => {
                        content.push_str(&c);
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "toHtml" | "getMarkdown" => st_call(&st, |s| match s.get(id) {
                Some(Kind::HtmlView { content, .. }) => Ok(Value::str(content.clone())),
                _ => Ok(Value::str("")),
            }),
            "loadFile" => {
                let p = args.first().map(|v| v.display()).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::HtmlView { content, .. }) => {
                        *content = std::fs::read_to_string(&p).unwrap_or_default();
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setCell" => {
                let r = int_arg(&args, 0, 0).max(0) as usize;
                let c = int_arg(&args, 1, 0).max(0) as usize;
                let v = args.get(2).map(|x| GuiState::label_of(x)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { rows, cols, cells, .. }) => {
                        ensure_grid(rows, cols, cells);
                        if r < *rows && c < *cols {
                            cells[r][c] = v;
                        }
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("setCell requires a grid")),
                })
            }
            "getCellValue" => st_call(&st, |s| match s.get(id) {
                Some(Kind::GridView { cells, .. }) => {
                    let r = int_arg(&args, 0, 0).max(0) as usize;
                    let c = int_arg(&args, 1, 0).max(0) as usize;
                    Ok(Value::str(cells.get(r).and_then(|row| row.get(c)).cloned().unwrap_or_default()))
                }
                _ => Ok(Value::str("")),
            }),
            "setColLabel" | "setRowLabel" => {
                let i = int_arg(&args, 0, 0).max(0) as usize;
                let label = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { col_labels, row_labels, .. }) => {
                        let list = if name == "setColLabel" { col_labels } else { row_labels };
                        while list.len() <= i {
                            list.push(String::new());
                        }
                        list[i] = label;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getColLabel" | "getRowLabel" => st_call(&st, |s| match s.get(id) {
                Some(Kind::GridView { col_labels, row_labels, .. }) => {
                    let i = int_arg(&args, 0, 0).max(0) as usize;
                    let list = if name == "getColLabel" { col_labels } else { row_labels };
                    Ok(Value::str(list.get(i).cloned().unwrap_or_default()))
                }
                _ => Ok(Value::str("")),
            }),
            "setColSize" | "setRowSize" => {
                let i = int_arg(&args, 0, 0).max(0) as usize;
                let size = num_arg(&args, 1, 60.0) as f32;
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { col_widths, row_heights, .. }) => {
                        let list: &mut Vec<f32> = if name == "setColSize" {
                            col_widths
                        } else {
                            row_heights
                        };
                        while list.len() <= i {
                            list.push(0.0);
                        }
                        list[i] = size;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "appendRow" | "appendCol" => {
                let n = int_arg(&args, 0, 1).max(1) as usize;
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { rows, cols, cells, .. }) => {
                        if name == "appendRow" {
                            for _ in 0..n {
                                cells.push(vec![String::new(); *cols]);
                                *rows += 1;
                            }
                        } else {
                            for row in cells.iter_mut() {
                                for _ in 0..n {
                                    row.push(String::new());
                                }
                            }
                            *cols += n;
                        }
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty(&format!("{} requires a grid", name))),
                })
            }
            "deleteRow" | "deleteCol" | "insertRow" => {
                let i = int_arg(&args, 0, 0).max(0) as usize;
                let n = int_arg(&args, 1, 1).max(1) as usize;
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { rows, cols, cells, .. }) => {
                        if name == "deleteRow" {
                            for _ in 0..n {
                                if i < cells.len() {
                                    cells.remove(i);
                                    *rows = rows.saturating_sub(1);
                                }
                            }
                        } else if name == "deleteCol" {
                            for row in cells.iter_mut() {
                                for _ in 0..n {
                                    if i < row.len() {
                                        row.remove(i);
                                    }
                                }
                            }
                            *cols = cols.saturating_sub(n);
                        } else {
                            for _ in 0..n {
                                cells.insert(i.min(cells.len()), vec![String::new(); *cols]);
                                *rows += 1;
                            }
                        }
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "getRows" | "getCols" => st_call(&st, |s| match s.get(id) {
                Some(Kind::GridView { rows, cols, .. }) => {
                    Ok(Value::num(if name == "getRows" { *rows as f64 } else { *cols as f64 }))
                }
                _ => Ok(Value::num(0.0)),
            }),
            "setEditable" => {
                let flag = args.first().map(|v| v.truth()).unwrap_or(true);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { editable, .. }) => {
                        *editable = flag;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "loadFromMap" => {
                st_call(&st, |s| {
                    if let Some(Kind::GridView { rows, cols, cells, col_labels, .. }) = s.get_mut(id) {
                        if let Some(Value::Map(m)) = args.first() {
                            let mut keys: Vec<String> = Vec::new();
                            let mut data: Vec<Vec<String>> = Vec::new();
                            let borrowed = m.borrow();
                            for (k, v) in borrowed.iter() {
                                keys.push(GuiState::label_of(k));
                                let mut row = Vec::new();
                                if let Value::List(inner) = v {
                                    for item in inner.borrow().iter() {
                                        row.push(GuiState::label_of(item));
                                    }
                                } else {
                                    row.push(GuiState::label_of(v));
                                }
                                data.push(row);
                            }
                            drop(borrowed);
                            let width = data.iter().map(|r| r.len()).max().unwrap_or(0);
                            *cols = width;
                            *rows = data.len();
                            *cells = data;
                            if keys.len() == width {
                                *col_labels = keys;
                            }
                        }
                    }
                    Ok::<Value, Signal>(Value::Null)
                })
            }
            "toMap" => st_call(&st, |s| match s.get(id) {
                Some(Kind::GridView { cells, col_labels, cols, .. }) => {
                    let mut m = MapT::new();
                    for (r, row) in cells.iter().enumerate() {
                        let key = col_labels
                            .get(r)
                            .cloned()
                            .unwrap_or_else(|| format!("row{}", r));
                        let _ = cols;
                        m.insert(
                            Value::str(key),
                            Value::list(row.iter().map(|c| Value::str(c.clone())).collect()),
                        );
                    }
                    Ok(Value::map(m))
                }
                _ => Ok(Value::Null),
            }),
            "onCellChange" | "onCellSelect" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::GridView { on_cell_change, on_cell_select, .. }) => {
                        if name == "onCellChange" {
                            *on_cell_change = Some(f);
                        } else {
                            *on_cell_select = Some(f);
                        }
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            "setCellColour" | "setCellTextColour" | "setColFormatFloat" | "setColFormatNumber"
            | "setGridLineColour" | "showRowLabels" | "showColLabels" => Ok(Value::Null),
            "setRange" => {
                let lo = int_arg(&args, 0, 0);
                let hi = int_arg(&args, 1, 100);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Spin { min, max, val, .. }) => {
                        *min = lo;
                        *max = hi;
                        *val = (*val).clamp(lo, hi);
                        Ok(Value::Null)
                    }
                    Some(Kind::Gauge { max, .. }) => {
                        *max = lo as f64;
                        Ok(Value::Null)
                    }
                    _ => Ok(Value::Null),
                })
            }
            _ => err(MsErr::key(format!("widget has no method '{}'", name))),
        }
    }
}

impl HostObj for WidgetMethod {
    fn type_name(&self) -> &'static str {
        "function"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, _name: &str) -> Res {
        err(MsErr::key("methods have no members"))
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("methods have no members"))
    }

    fn call(&self, interp: &mut Interp, args: Vec<Value>) -> Res {
        self.invoke(interp, args)
    }

    fn display(&self) -> String {
        format!("<function {}>", self.name)
    }
}

// ------------------------------------------------------------ menu bar ----


// ---------------------------------------------------- generic event binder --

enum HandlerSlot {
    Click,
    Change,
    Enter,
    Select,
    Activate,
    ColClick,
    Search,
    Cancel,
    Close,
    Resize,
}

fn slot_for(evname: &str) -> Option<HandlerSlot> {
    Some(match evname {
        "click" | "toggle" => HandlerSlot::Click,
        "change" | "text" | "checkbox" | "radio" | "slider" | "spin"
        | "selectChoice" | "selectCombo" | "notebookChanged" => HandlerSlot::Change,
        "enter" => HandlerSlot::Enter,
        "select" | "listItemSelected" | "treeSelChanged" => HandlerSlot::Select,
        "activate" | "listItemActivated" | "treeItemActivated" => HandlerSlot::Activate,
        "listColClick" => HandlerSlot::ColClick,
        "search" => HandlerSlot::Search,
        "cancel" => HandlerSlot::Cancel,
        "close" => HandlerSlot::Close,
        "size" => HandlerSlot::Resize,
        _ => return None,
    })
}

fn set_event_handler(s: &mut GuiState, id: usize, evname: &str, f: Option<Value>) -> Result<Value, Signal> {
    let slot = match slot_for(evname) {
        Some(sl) => sl,
        None => {
            // MultiText supports extra low-level events via its binds list.
            if let Some(Kind::MultiText { binds, .. }) = s.get_mut(id) {
                if let Some(f) = f {
                    binds.retain(|(n, _)| n != evname);
                    binds.push((evname.to_string(), f));
                }
                return Ok(Value::Null);
            }
            return Err(Signal::Err(MsErr::key(format!(
                "event '{}' is not available in this engine",
                evname
            ))));
        }
    };
    let k = match s.get_mut(id) {
        Some(k) => k,
        None => return Ok(Value::Null),
    };
    match slot {
        HandlerSlot::Click => {
            if let Kind::Button { on_click, .. } = k {
                *on_click = f;
            }
        }
        HandlerSlot::Change => match k {
            Kind::TextField { on_change, .. }
            | Kind::MultiText { on_change, .. }
            | Kind::CheckBox { on_change, .. }
            | Kind::Slider { on_change, .. }
            | Kind::Spin { on_change, .. }
            | Kind::DatePicker { on_change, .. }
            | Kind::TimePicker { on_change, .. }
            | Kind::Tabs { on_change, .. } => *on_change = f,
            _ => {}
        },
        HandlerSlot::Enter => match k {
            Kind::TextField { on_enter, .. } => *on_enter = f,
            _ => {}
        },
        HandlerSlot::Select => match k {
            Kind::ListBox { on_select, .. }
            | Kind::ListCtrl { on_select, .. }
            | Kind::Tree { on_select, .. }
            | Kind::Choice { on_select, .. } => *on_select = f,
            _ => {}
        },
        HandlerSlot::Activate => match k {
            Kind::ListBox { on_activate, .. }
            | Kind::ListCtrl { on_activate, .. }
            | Kind::Tree { on_activate, .. } => *on_activate = f,
            _ => {}
        },
        HandlerSlot::ColClick => match k {
            Kind::ListCtrl { on_col_click, .. } => *on_col_click = f,
            _ => {}
        },
        HandlerSlot::Search => match k {
            Kind::TextField { on_search, .. } => *on_search = f,
            _ => {}
        },
        HandlerSlot::Cancel => match k {
            Kind::TextField { on_cancel, .. } => *on_cancel = f,
            _ => {}
        },
        HandlerSlot::Close => {
            s.on_close = f;
        }
        HandlerSlot::Resize => {
            s.on_resize = f;
        }
    }
    Ok(Value::Null)
}

fn clear_event_handler(s: &mut GuiState, id: usize, evname: &str) -> Result<Value, Signal> {
    let slot = match slot_for(evname) {
        Some(sl) => sl,
        None => {
            if let Some(Kind::MultiText { binds, .. }) = s.get_mut(id) {
                binds.retain(|(n, _)| n != evname);
            }
            return Ok(Value::Null);
        }
    };
    let k = match s.get_mut(id) {
        Some(k) => k,
        None => return Ok(Value::Null),
    };
    match slot {
        HandlerSlot::Click => {
            if let Kind::Button { on_click, .. } = k {
                *on_click = None;
            }
        }
        HandlerSlot::Change => match k {
            Kind::TextField { on_change, .. }
            | Kind::MultiText { on_change, .. }
            | Kind::CheckBox { on_change, .. }
            | Kind::Slider { on_change, .. }
            | Kind::Spin { on_change, .. }
            | Kind::DatePicker { on_change, .. }
            | Kind::TimePicker { on_change, .. }
            | Kind::Tabs { on_change, .. } => *on_change = None,
            _ => {}
        },
        HandlerSlot::Enter => {
            if let Kind::TextField { on_enter, .. } = k {
                *on_enter = None;
            }
        }
        HandlerSlot::Select => match k {
            Kind::ListBox { on_select, .. }
            | Kind::ListCtrl { on_select, .. }
            | Kind::Tree { on_select, .. }
            | Kind::Choice { on_select, .. } => *on_select = None,
            _ => {}
        },
        HandlerSlot::Activate => match k {
            Kind::ListBox { on_activate, .. }
            | Kind::ListCtrl { on_activate, .. }
            | Kind::Tree { on_activate, .. } => *on_activate = None,
            _ => {}
        },
        HandlerSlot::ColClick => {
            if let Kind::ListCtrl { on_col_click, .. } = k {
                *on_col_click = None;
            }
        }
        HandlerSlot::Search => {
            if let Kind::TextField { on_search, .. } = k {
                *on_search = None;
            }
        }
        HandlerSlot::Cancel => {
            if let Kind::TextField { on_cancel, .. } = k {
                *on_cancel = None;
            }
        }
        HandlerSlot::Close => {
            s.on_close = None;
        }
        HandlerSlot::Resize => {
            s.on_resize = None;
        }
    }
    Ok(Value::Null)
}

fn url_host(u: &str) -> String {
    let rest = u.split("://").nth(1).unwrap_or(u);
    rest.split('/').next().unwrap_or("").to_string()
}

// ---------------------------------------------------------------- menus ----

/// Script handle for a single menu (standalone via gui.menu(), or returned
/// by menuBar.addMenu / menu.addSubMenu). Python parity: MSMenu.
pub struct MenuObj {
    pub items: Rc<RefCell<Vec<MenuItemDef>>>,
    pub title: String,
}

fn menu_obj_of(v: &Value) -> Option<MenuObj> {
    match v {
        Value::Foreign(h) => h.as_any().downcast_ref::<MenuObj>().map(|m| MenuObj {
            items: m.items.clone(),
            title: m.title.clone(),
        }),
        _ => None,
    }
}

impl HostObj for MenuObj {
    fn type_name(&self) -> &'static str {
        "menu"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        let items = self.items.clone();
        let title = self.title.clone();
        match name {
            "getTitle" => Ok(Value::str(title)),
            "addItem" => Ok(crate::bridge::method("menu.addItem", move |_i, a| {
                let raw = a.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let cb = a.get(1).cloned().unwrap_or(Value::Null);
                let checkable = matches!(a.get(3), Some(v) if v.truth());
                let (label, accel) = match raw.split_once('\t') {
                    Some((l, c)) => (l.to_string(), Some(c.trim().to_string())),
                    None => (raw, None),
                };
                let mut it = items.borrow_mut();
                it.push(MenuItemDef {
                    label,
                    cb: if matches!(cb, Value::Null) { None } else { Some(cb) },
                    sep: false,
                    accel,
                    checked: if checkable { Some(false) } else { None },
                    enabled: true,
                    sub: None,
                });
                Ok(Value::num((it.len() - 1) as f64))
            })),
            "appendItem" => Ok(crate::bridge::method("menu.appendItem", move |_i, a| {
                let t = a.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let mut it = items.borrow_mut();
                it.push(MenuItemDef {
                    label: t,
                    cb: None,
                    sep: false,
                    accel: None,
                    checked: None,
                    enabled: true,
                    sub: None,
                });
                Ok(Value::num((it.len() - 1) as f64))
            })),
            "appendItems" => Ok(crate::bridge::method("menu.appendItems", move |_i, a| {
                if let Some(Value::List(l)) = a.first() {
                    let mut it = items.borrow_mut();
                    for v in l.borrow().iter() {
                        it.push(MenuItemDef {
                            label: v.display(),
                            cb: None,
                            sep: false,
                            accel: None,
                            checked: None,
                            enabled: true,
                            sub: None,
                        });
                    }
                }
                Ok(Value::Null)
            })),
            "addSeparator" => Ok(crate::bridge::method("menu.addSeparator", move |_i, _a| {
                items.borrow_mut().push(MenuItemDef {
                    label: String::new(),
                    cb: None,
                    sep: true,
                    accel: None,
                    checked: None,
                    enabled: true,
                    sub: None,
                });
                Ok(Value::Null)
            })),
            "addSubMenu" => Ok(crate::bridge::method("menu.addSubMenu", move |_i, a| {
                let t = a.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let sub = Rc::new(RefCell::new(Vec::new()));
                items.borrow_mut().push(MenuItemDef {
                    label: t.clone(),
                    cb: None,
                    sep: false,
                    accel: None,
                    checked: None,
                    enabled: true,
                    sub: Some(sub.clone()),
                });
                Ok(Value::Foreign(Rc::new(MenuObj {
                    items: sub,
                    title: t,
                })))
            })),
            "checkItem" => Ok(crate::bridge::method("menu.checkItem", move |_i, a| {
                let i = a.first().map(|v| v.as_num()).unwrap_or(-1.0).max(0.0) as usize;
                let checked = match a.get(1) {
                    None | Some(Value::Null) => true,
                    Some(v) => v.truth(),
                };
                if let Some(item) = items.borrow_mut().get_mut(i) {
                    item.checked = Some(checked);
                }
                Ok(Value::Null)
            })),
            "enableItem" => Ok(crate::bridge::method("menu.enableItem", move |_i, a| {
                let i = a.first().map(|v| v.as_num()).unwrap_or(-1.0).max(0.0) as usize;
                let enable = match a.get(1) {
                    None | Some(Value::Null) => true,
                    Some(v) => v.truth(),
                };
                if let Some(item) = items.borrow_mut().get_mut(i) {
                    item.enabled = enable;
                }
                Ok(Value::Null)
            })),
            "isChecked" => Ok(crate::bridge::method("menu.isChecked", move |_i, a| {
                let i = a.first().map(|v| v.as_num()).unwrap_or(-1.0).max(0.0) as usize;
                Ok(Value::num(
                    matches!(items.borrow().get(i).and_then(|x| x.checked), Some(true))
                        as i64 as f64,
                ))
            })),
            _ => err(MsErr::key(format!("menu has no member '{}'", name))),
        }
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("menu members are methods"))
    }

    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        err(MsErr::ty("menu is not callable"))
    }

    fn display(&self) -> String {
        format!("<menu {}>", self.title)
    }
}

pub struct MenuBarObj {
    pub menus: Rc<RefCell<Vec<MenuDef>>>,
}

impl HostObj for MenuBarObj {
    fn type_name(&self) -> &'static str {
        "menubar"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        match name {
            "addMenu" => Ok(crate::bridge::method("menuBar.addMenu", {
                let menus = self.menus.clone();
                move |_i, a| {
                    let title = a.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                    // A standalone gui.menu() handle may be passed instead of
                    // a title (Python parity: MSMenuBar.addMenu(title)).
                    if let Some(mo) = a.first().and_then(|v| menu_obj_of(v)) {
                        menus.borrow_mut().push(MenuDef {
                            title: mo.title.clone(),
                            items: mo.items.clone(),
                        });
                        return Ok(Value::Null);
                    }
                    let items = Rc::new(std::cell::RefCell::new(Vec::new()));
                    menus.borrow_mut().push(MenuDef {
                        title: title.clone(),
                        items: items.clone(),
                    });
                    // Return the menu handle (Python parity: returns MSMenu)
                    Ok(Value::Foreign(Rc::new(MenuObj {
                        items,
                        title,
                    })))
                }
            })),
            "addItem" => Ok(crate::bridge::method("menuBar.addItem", {
                let menus = self.menus.clone();
                move |_i, a| {
                    let menu = a.first().map(|v| v.display()).unwrap_or_default();
                    let label = a.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                    let cb = a.get(2).cloned().unwrap_or(Value::Null);
                    let (label, accel) = match label.split_once('\t') {
                        Some((l, combo)) => (l.to_string(), Some(combo.trim().to_string())),
                        None => (label, None),
                    };
                    let mut ms = menus.borrow_mut();
                    if let Some(m) = ms.iter_mut().find(|m| m.title == menu) {
                        m.items.borrow_mut().push(MenuItemDef {
                            label,
                            cb: if matches!(cb, Value::Null) { None } else { Some(cb) },
                            sep: false,
                            accel,
                            checked: None,
                            enabled: true,
                            sub: None,
                        });
                    }
                    Ok(Value::Null)
                }
            })),
            "addSeparator" => Ok(crate::bridge::method("menuBar.addSeparator", {
                let menus = self.menus.clone();
                move |_i, a| {
                    let menu = a.first().map(|v| v.display()).unwrap_or_default();
                    let mut ms = menus.borrow_mut();
                    if let Some(m) = ms.iter_mut().find(|m| m.title == menu) {
                        m.items.borrow_mut().push(MenuItemDef {
                            label: String::new(),
                            cb: None,
                            sep: true,
                            accel: None,
                            checked: None,
                            enabled: true,
                            sub: None,
                        });
                    }
                    Ok(Value::Null)
                }
            })),
            "checkItem" => {
                let menus = self.menus.clone();
                Ok(crate::bridge::method("menuBar.checkItem", move |_i, a| {
                // (menu_title, item_index, checked) -- python parity: wx.Menu.Check
                let menu = a.first().map(|v| v.display()).unwrap_or_default();
                let i = a.get(1).map(|v| v.as_num()).unwrap_or(-1.0).max(0.0) as usize;
                let checked = match a.get(2) {
                    None | Some(Value::Null) => true,
                    Some(v) => v.truth(),
                };
                let mut ms = menus.borrow_mut();
                if let Some(m) = ms.iter_mut().find(|m| m.title == menu) {
                    if let Some(item) = m.items.borrow_mut().get_mut(i) {
                        item.checked = Some(checked);
                    }
                }
                Ok(Value::Null)
            }))
            }
            "enableItem" => {
                let menus = self.menus.clone();
                Ok(crate::bridge::method("menuBar.enableItem", move |_i, a| {
                let menu = a.first().map(|v| v.display()).unwrap_or_default();
                let i = a.get(1).map(|v| v.as_num()).unwrap_or(-1.0).max(0.0) as usize;
                let enable = match a.get(2) {
                    None | Some(Value::Null) => true,
                    Some(v) => v.truth(),
                };
                let mut ms = menus.borrow_mut();
                if let Some(m) = ms.iter_mut().find(|m| m.title == menu) {
                    if let Some(item) = m.items.borrow_mut().get_mut(i) {
                        item.enabled = enable;
                    }
                }
                Ok(Value::Null)
            }))
            }
            "isChecked" => {
                let menus = self.menus.clone();
                Ok(crate::bridge::method("menuBar.isChecked", move |_i, a| {
                let menu = a.first().map(|v| v.display()).unwrap_or_default();
                let i = a.get(1).map(|v| v.as_num()).unwrap_or(-1.0).max(0.0) as usize;
                let ms = menus.borrow();
                Ok(Value::num(
                    matches!(
                        ms.iter().find(|m| m.title == menu)
                            .and_then(|m| m.items.borrow().get(i).and_then(|x| x.checked)),
                        Some(true)
                    ) as i64 as f64,
                ))
            }))
            }
            _ => err(MsErr::key(format!("menuBar has no member '{}'", name))),
        }
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("menuBar members are methods"))
    }

    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        err(MsErr::ty("menuBar is not callable"))
    }

    fn display(&self) -> String {
        "<menu bar>".to_string()
    }
}


// ----------------------------------------------------------- status bar ----

pub struct StatusBarObj {
    pub st: SharedState,
    pub fields: usize,
}

impl HostObj for StatusBarObj {
    fn type_name(&self) -> &'static str {
        "statusbar"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        let st = self.st.clone();
        let fields = self.fields;
        match name {
            "setText" => Ok(crate::bridge::method("statusBar.setText", move |_i, a| {
                let s = a.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                let f = match a.get(1) {
                    None | Some(Value::Null) => 0i64,
                    Some(v) => v.as_num() as i64,
                };
                let mut s2 = st.borrow_mut();
                if s2.status.is_empty() {
                    s2.status_fields = fields;
                    s2.status = vec![String::new(); fields];
                }
                let idx = f.max(0) as usize;
                while s2.status.len() <= idx {
                    s2.status.push(String::new());
                }
                s2.status[idx] = s;
                Ok(Value::Null)
            })),
            "getText" => Ok(crate::bridge::method("statusBar.getText", move |_i, a| {
                let f = match a.first() {
                    None | Some(Value::Null) => 0i64,
                    Some(v) => v.as_num() as i64,
                };
                let s2 = st.borrow();
                Ok(Value::str(
                    s2.status.get(f.max(0) as usize).cloned().unwrap_or_default(),
                ))
            })),
            _ => err(MsErr::key(format!("statusBar has no member '{}'", name))),
        }
    }

    fn set_member(&self, _interp: &mut Interp, _name: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("statusBar members are methods"))
    }

    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        err(MsErr::ty("statusBar is not callable"))
    }

    fn display(&self) -> String {
        "<status bar>".to_string()
    }
}

// ---------------------------------------------------------- file dialogs ---

fn today_ymd() -> (i64, i64, i64) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn now_hms() -> (i64, i64, i64) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let s = secs.rem_euclid(86400);
    (s / 3600, (s % 3600) / 60, s % 60)
}

#[cfg(all(not(target_os = "linux"), feature = "native-dialogs"))]
fn native_dir_dialog(dir: &str) -> Option<String> {
    rfd::FileDialog::new()
        .set_directory(dir)
        .pick_folder()
        .map(|p| p.to_string_lossy().to_string())
}

#[cfg(target_os = "linux")]
fn native_dir_dialog(dir: &str) -> Option<String> {
    for zen in [true, false] {
        let mut cmd = if zen {
            let mut c = std::process::Command::new("zenity");
            c.arg("--file-selection").arg("--directory");
            if !dir.is_empty() {
                c.arg("--filename").arg(format!("{}/", dir));
            }
            c
        } else {
            let mut c = std::process::Command::new("kdialog");
            c.arg("--getexistingdirectory").arg(dir);
            c
        };
        cmd.stdin(std::process::Stdio::null());
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
                return None;
            }
        }
    }
    None
}

#[cfg(all(not(target_os = "linux"), not(feature = "native-dialogs")))]
fn native_dir_dialog(_dir: &str) -> Option<String> {
    eprintln!("dir dialog: native dialogs disabled (build without the native-dialogs feature)");
    None
}

pub fn native_dir_dialog_pub(dir: &str) -> Option<String> {
    native_dir_dialog(dir)
}

pub fn native_file_dialog_pub(dir: &str, wildcard: &str, save: bool) -> Option<String> {
    native_file_dialog(dir, wildcard, save)
}

fn parse_wildcard(wildcard: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for ch in wildcard.split('|').collect::<Vec<&str>>().chunks(2) {
        if ch.len() != 2 {
            continue;
        }
        let exts: Vec<String> = ch[1]
            .split(';')
            .map(|e| e.trim().trim_start_matches("*.").trim().to_string())
            .filter(|e| !e.is_empty() && e != "*")
            .collect();
        if !exts.is_empty() {
            out.push((ch[0].to_string(), exts));
        }
    }
    out
}

#[cfg(all(not(target_os = "linux"), feature = "native-dialogs"))]
fn native_file_dialog(dir: &str, wildcard: &str, save: bool) -> Option<String> {
    let mut dlg = rfd::FileDialog::new().set_directory(dir);
    for (name, exts) in parse_wildcard(wildcard) {
        let refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        dlg = dlg.add_filter(name, &refs);
    }
    let picked = if save { dlg.save_file() } else { dlg.pick_file() };
    picked.map(|p| p.to_string_lossy().to_string())
}

#[cfg(all(not(target_os = "linux"), not(feature = "native-dialogs")))]
fn native_file_dialog(_dir: &str, _wildcard: &str, _save: bool) -> Option<String> {
    eprintln!("file dialog: native dialogs disabled (build without the native-dialogs feature)");
    None
}

#[cfg(target_os = "linux")]
fn native_file_dialog(dir: &str, wildcard: &str, save: bool) -> Option<String> {
    for zen in [true, false] {
        let mut cmd = if zen {
            let mut c = std::process::Command::new("zenity");
            c.arg("--file-selection");
            if save {
                c.arg("--save").arg("--confirm-overwrite");
            }
            if !dir.is_empty() {
                c.arg("--filename").arg(format!("{}/", dir));
            }
            for (name, exts) in parse_wildcard(wildcard) {
                let pats: Vec<String> = exts.iter().map(|e| format!("*.{}", e)).collect();
                c.arg("--file-filter")
                    .arg(format!("{} | {}", name, pats.join(" ")));
            }
            c
        } else {
            let mut c = std::process::Command::new("kdialog");
            if save {
                c.arg("--getsavefilename").arg(dir);
            } else {
                c.arg("--getopenfilename").arg(dir);
            }
            let pats: Vec<String> = parse_wildcard(wildcard)
                .into_iter()
                .flat_map(|(_, e)| e)
                .collect();
            if !pats.is_empty() {
                c.arg(format!("{} (*.{} )", wildcard, pats.join(" *.")));
            }
            c
        };
        cmd.stdin(std::process::Stdio::null());
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
                return None;
            }
        }
    }
    None
}
