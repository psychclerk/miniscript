//! HostObj bridge: the `gui` module object, bound methods, and widget objects.

use crate::state::*;
use crate::app;
use ms_core::error::{HostObj, Intrinsic, MsErr, Res, Signal};
use ms_core::interp::Interp;
use ms_core::value::*;
use std::any::Any;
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
            "ALL" => return Ok(Value::num(ALL as f64)),
            "LEFT" => return Ok(Value::num(LEFT as f64)),
            "RIGHT" => return Ok(Value::num(RIGHT as f64)),
            "TOP" => return Ok(Value::num(TOP as f64)),
            "BOTTOM" => return Ok(Value::num(BOTTOM as f64)),
            "ALIGN_CENTER" => return Ok(Value::num(ALIGN_CENTER as f64)),
            "ALIGN_CENTER_VERTICAL" => return Ok(Value::num(ALIGN_CENTER_VERTICAL as f64)),
            "ALIGN_CENTER_HORIZONTAL" => return Ok(Value::num(ALIGN_CENTER_HORIZONTAL as f64)),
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
            "dpiInfo" => Ok(Value::list(vec![Value::num(96.0), Value::num(96.0), Value::num(1.0)])),
            "widgets" => Ok(Value::list(vec![])),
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
                        dialog: Some(DialogInfo { title, size: (w as f32, h as f32), open: true }),
                    });
                    s.dialogs.push(id);
                    id
                });
                Ok(wrap_widget(st, id))
            }
            "panel" | "scrolledWindow" => {
                let id = st_call(&st, |s| s.add_widget(Kind::Panel { sizer: None, dialog: None }));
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
            "textField" | "passwordField" => {
                let default = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let password = name == "passwordField";
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::TextField { text: default, password, on_change: None })
                });
                Ok(wrap_widget(st, id))
            }
            "multilineText" => {
                let default = args.get(1).map(|v| GuiState::label_of(v)).unwrap_or_default();
                let id = st_call(&st, |s| s.add_widget(Kind::MultiText { text: default }));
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
                    s.add_widget(Kind::ListCtrl { cols, rows: vec![], sel: None, on_select: None, on_activate: None })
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
            "tabs" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Tabs { titles: vec![], pages: vec![], cur: 0, on_change: None })
                });
                Ok(wrap_widget(st, id))
            }
            "splitter" => {
                let id = st_call(&st, |s| {
                    s.add_widget(Kind::Splitter { vertical: false, sash: 0.5, first: None, second: None })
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
                        dialog: Some(DialogInfo { title, size: (360.0, 150.0), open: true }),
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
            "confirmBox" | "inputBox" => Ok(Value::Null),
            _ => err(MsErr::key(format!("gui has no function '{}'", name))),
        }
    }

    fn app_invoke(&self, interp: &mut Interp, name: &str, args: Vec<Value>) -> Res {
        let st = self.st.clone();
        match name {
            "run" => {
                let ptr: *mut Interp = interp;
                app::run_app(st, ptr);
                Ok(Value::Null)
            }
            "quit" | "close" | "exit" => {
                st.borrow_mut().running = false;
                Ok(Value::Null)
            }
            "setTitle" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st.borrow_mut().title = t;
                Ok(Value::Null)
            }
            "refresh" | "yield" | "processEvents" => Ok(Value::Null),
            "after" => {
                let f = args.get(1).cloned().unwrap_or(Value::Null);
                st.borrow_mut().queue_call(f, vec![]);
                Ok(Value::Null)
            }
            "setIdle" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st.borrow_mut().idle = if matches!(f, Value::Null) { None } else { Some(f) };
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
        err(MsErr::ty("app object is not callable"))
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

fn get_text(k: &Kind) -> String {
    match k {
        Kind::Label { text }
        | Kind::Button { text, .. }
        | Kind::Toggle { text, .. }
        | Kind::TextField { text, .. }
        | Kind::MultiText { text }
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
        | Kind::MultiText { text }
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
                Some(Kind::TextField { text, .. }) | Some(Kind::MultiText { text }) => {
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
                Some(k) => Ok(Value::str(get_text(k))),
                None => err(MsErr::null("stale widget reference")),
            }),
            "setValue" | "setText" | "setLabel" => {
                let v = args.first().cloned().unwrap_or(Value::Null);
                let t = GuiState::label_of(&v);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(k) => {
                        set_text(k, &t);
                        match k {
                            Kind::CheckBox { checked, .. } => *checked = v.truth(),
                            Kind::Toggle { on, .. } => *on = v.truth(),
                            Kind::Slider { val, .. } => *val = v.as_num(),
                            Kind::Gauge { val, max } => *val = v.as_num().clamp(0.0, *max),
                            Kind::ListBox { sel, .. } | Kind::ListCtrl { sel, .. } => {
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
            "onClick" | "onChange" | "onSelect" | "onActivate" => {
                let f = args.first().cloned().unwrap_or(Value::Null);
                st_call(&st, |s| {
                    if let Some(k) = s.get_mut(id) {
                        match k {
                            Kind::Button { on_click, .. } if name == "onClick" => *on_click = Some(f),
                            Kind::TextField { on_change, .. }
                            | Kind::CheckBox { on_change, .. }
                            | Kind::Slider { on_change, .. }
                            | Kind::Tabs { on_change, .. }
                                if name == "onChange" =>
                            {
                                *on_change = Some(f)
                            }
                            Kind::ListBox { on_select, on_activate, .. }
                            | Kind::ListCtrl { on_select, on_activate, .. } => {
                                if name == "onSelect" {
                                    *on_select = Some(f);
                                } else if name == "onActivate" {
                                    *on_activate = Some(f);
                                }
                            }
                            Kind::Choice { on_select, .. } if name == "onSelect" => *on_select = Some(f),
                            _ => {}
                        }
                    }
                    Ok(Value::Null)
                })
            }
            "setSizer" => {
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
                let flags = int_arg(&args, 2, 0);
                let border = int_arg(&args, 3, 0);
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::BoxSizer { items, .. }) | Some(Kind::GridSizer { items, .. }) => {
                        items.push(SizerItem { widget: wid, proportion, flags, border });
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("add requires a sizer")),
                })
            }
            "addStretchSpacer" => {
                let proportion = int_arg(&args, 0, 0);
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
            "addItem" => {
                let t = args.first().map(|v| GuiState::label_of(v)).unwrap_or_default();
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::ListBox { items, .. }) => {
                        items.push(t);
                        Ok(Value::Null)
                    }
                    _ => err(MsErr::ty("addItem requires a listBox")),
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
                _ => Ok(Value::Null),
            }),
            "getSelection" | "getSelectedRow" => st_call(&st, |s| match s.get(id) {
                Some(Kind::ListBox { sel, .. }) | Some(Kind::ListCtrl { sel, .. }) => {
                    Ok(Value::num(sel.map(|i| i as f64).unwrap_or(-1.0)))
                }
                Some(Kind::Tabs { cur, .. }) => Ok(Value::num(*cur as f64)),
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
                let v = num_arg(&args, 0, 500.0) as f32;
                st_call(&st, |s| match s.get_mut(id) {
                    Some(Kind::Splitter { sash, .. }) => {
                        *sash = (v / 1000.0).clamp(0.05, 0.95);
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
            "setFocus" | "enable" | "disable" | "refresh" | "setMinSize" | "fit" | "layout"
            | "setFont" | "setTooltip" => Ok(Value::Null),
            "quit" | "close" => {
                st.borrow_mut().running = false;
                Ok(Value::Null)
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
