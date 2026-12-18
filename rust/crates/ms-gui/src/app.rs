//! eframe host: renders the retained widget tree and drains the event queue
//! back into the interpreter.

use crate::state::*;
use eframe::egui;
use egui::{
    CentralPanel, Color32, Rect, RichText, ScrollArea, Sense, Slider, Ui, Vec2, Window,
};
use egui::text::{CCursor, CCursorRange};
use ms_core::error::Signal;
use ms_core::interp::Interp;
use ms_core::value::Value;

static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
fn tracing() -> bool {
    *TRACE.get_or_init(|| std::env::var("MS_GUI_TRACE").as_deref() == Ok("1"))
}

#[derive(Clone, Copy)]
struct SendPtr(*mut Interp);
unsafe impl Send for SendPtr {}

pub struct MsApp {
    st: SharedState,
    ptr: SendPtr,
    /// `frame.center()` honoured once, on the first rendered frame.
    center_done: bool,
}

pub fn run_app(st: SharedState, ptr: *mut Interp) -> Result<(), String> {
    st.borrow_mut().running = true;
    let (title, size) = {
        let s = st.borrow();
        (s.title.clone(), s.size)
    };
    let vp = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(Vec2::new(size.0, size.1));
    let opts = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };
    // Surface event-loop/window-creation failures (no display, GL/driver
    // problems) instead of exiting silently.
    eframe::run_native(
        "MiniScript",
        opts,
        Box::new(move |_cc| Ok(Box::new(MsApp { st, ptr: SendPtr(ptr), center_done: false }))),
    )
    .map_err(|e| format!("could not open the GUI window: {}", e))
}

fn parse_accel(combo: &str) -> Option<(egui::Key, bool, bool, bool)> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key = None;
    for part in combo.split('+') {
        let p = part.trim();
        let lower = p.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "cmd" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            _ => {
                key = if p.len() == 1 {
                    let c = p.to_ascii_uppercase().as_bytes()[0];
                    if c.is_ascii_uppercase() {
                        Some(match c {
                            b'A' => egui::Key::A,
                            b'B' => egui::Key::B,
                            b'C' => egui::Key::C,
                            b'D' => egui::Key::D,
                            b'E' => egui::Key::E,
                            b'F' => egui::Key::F,
                            b'G' => egui::Key::G,
                            b'H' => egui::Key::H,
                            b'I' => egui::Key::I,
                            b'J' => egui::Key::J,
                            b'K' => egui::Key::K,
                            b'L' => egui::Key::L,
                            b'M' => egui::Key::M,
                            b'N' => egui::Key::N,
                            b'O' => egui::Key::O,
                            b'P' => egui::Key::P,
                            b'Q' => egui::Key::Q,
                            b'R' => egui::Key::R,
                            b'S' => egui::Key::S,
                            b'T' => egui::Key::T,
                            b'U' => egui::Key::U,
                            b'V' => egui::Key::V,
                            b'W' => egui::Key::W,
                            b'X' => egui::Key::X,
                            b'Y' => egui::Key::Y,
                            _ => egui::Key::Z,
                        })
                    } else if c.is_ascii_digit() {
                        Some(match c {
                            b'0' => egui::Key::Num0,
                            b'1' => egui::Key::Num1,
                            b'2' => egui::Key::Num2,
                            b'3' => egui::Key::Num3,
                            b'4' => egui::Key::Num4,
                            b'5' => egui::Key::Num5,
                            b'6' => egui::Key::Num6,
                            b'7' => egui::Key::Num7,
                            b'8' => egui::Key::Num8,
                            _ => egui::Key::Num9,
                        })
                    } else {
                        None
                    }
                } else {
                    match lower.as_str() {
                        "f1" => Some(egui::Key::F1),
                        "f2" => Some(egui::Key::F2),
                        "f3" => Some(egui::Key::F3),
                        "f4" => Some(egui::Key::F4),
                        "f5" => Some(egui::Key::F5),
                        "f6" => Some(egui::Key::F6),
                        "f7" => Some(egui::Key::F7),
                        "f8" => Some(egui::Key::F8),
                        "f9" => Some(egui::Key::F9),
                        "f10" => Some(egui::Key::F10),
                        "f11" => Some(egui::Key::F11),
                        "f12" => Some(egui::Key::F12),
                        "enter" | "return" => Some(egui::Key::Enter),
                        "esc" | "escape" => Some(egui::Key::Escape),
                        "tab" => Some(egui::Key::Tab),
                        "space" => Some(egui::Key::Space),
                        "up" => Some(egui::Key::ArrowUp),
                        "down" => Some(egui::Key::ArrowDown),
                        "left" => Some(egui::Key::ArrowLeft),
                        "right" => Some(egui::Key::ArrowRight),
                        _ => None,
                    }
                };
            }
        }
    }
    key.map(|k| (k, ctrl, shift, alt))
}

impl eframe::App for MsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.do_update(ctx);
    }
}

impl MsApp {
    pub fn do_update(&mut self, ctx: &egui::Context) {
        self.handle_accelerators(ctx);
        let st = self.st.clone();

        // frame.center(): once the monitor is known (first frame), place
        // the window in the centre of its monitor. Both monitor_size and
        // OuterPosition are in logical points. Python parity: wx's
        // frame.Centre(), called by ide.txt / notepad_ide.txt / demogui.txt.
        if !self.center_done && st.borrow().center {
            let (monitor, inner) = ctx
                .input(|i| (i.viewport().monitor_size, i.screen_rect.size()));
            if let Some(monitor) = monitor {
                let pos = egui::Pos2::new(
                    (monitor.x - inner.x).max(0.0) / 2.0,
                    (monitor.y - inner.y).max(0.0) / 2.0,
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                self.center_done = true;
            }
        }

        // frame.iconize()/maximize()/restore(): dispatch the deferred window
        // action (queued by the objects layer) on this frame.
        let act = st.borrow_mut().pending_action.take();
        match act {
            Some(ViewportAction::Minimize) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            Some(ViewportAction::Maximize) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            Some(ViewportAction::Restore) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            None => {}
        }

        // frame.onResize(fn) / frame.onDpiChanged(fn): compare the live client
        // size (logical points) and scale factor with the last seen values.
        let (inner, ppp) = ctx.input(|i| {
            let r = i.viewport().inner_rect.unwrap_or(Rect::NOTHING);
            (r.size(), i.pixels_per_point)
        });
        if inner.x > 0.0 && inner.y > 0.0 {
            let (lw, ls) = {
                let s = st.borrow();
                (s.window_size, s.scale)
            };
            if lw.0 != inner.x || lw.1 != inner.y {
                st.borrow_mut().window_size = (inner.x, inner.y);
                if let Some(f) = st.borrow().on_resize.clone() {
                    st.borrow_mut().queue_call(f, vec![]);
                }
            }
            if (ls - ppp as f64).abs() > 1e-6 {
                st.borrow_mut().scale = ppp as f64;
                if let Some(f) = st.borrow().on_dpi_changed.clone() {
                    st.borrow_mut().queue_call(f, vec![]);
                }
            }
        }

        let close_req = ctx.input(|i| i.viewport().close_requested());
        if close_req {
            let deferred = st.borrow_mut().request_close();
            if deferred {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        self.render_menu_bar(ctx);
        self.render_toolbar(ctx);

        let root = st.borrow().root;
        if let Some(root) = root {
            CentralPanel::default().show(ctx, |ui| {
                render_inner(ui, &st, root);
            });
        }

        let dialog_ids: Vec<usize> = st.borrow().dialogs.clone();
        for id in dialog_ids {
            let info = {
                let mut s = st.borrow_mut();
                match s.get_mut(id) {
                    Some(Kind::Panel { dialog: Some(d), .. }) => {
                        if !d.open {
                            s.dialogs.retain(|&x| x != id);
                            None
                        } else {
                            Some((d.title.clone(), d.size))
                        }
                    }
                    _ => {
                        s.dialogs.retain(|&x| x != id);
                        None
                    }
                }
            };
            let Some((title, size)) = info else { continue };
            let kind = st.borrow().get(id).and_then(|k| match k {
                Kind::Panel { dialog: Some(d), .. } => Some(d.kind.clone()),
                _ => None,
            });
            let Some(kind) = kind else { continue };
            let ok = false;
            let mut win_open = true;
            match kind {
                DialogKind::Custom => {
                    Window::new(RichText::new(title).strong())
                        .open(&mut win_open)
                        .default_size(Vec2::new(size.0, size.1))
                        .resizable(true)
                        .show(ctx, |ui| {
                            render_inner(ui, &st, id);
                        });
                }
                DialogKind::Colour { mut rgb, cb, target } => {
                    let mut cancelled = false;
                    let mut ok = false;
                    Window::new(RichText::new(title).strong())
                        .open(&mut win_open)
                        .default_size(Vec2::new(size.0, size.1))
                        .resizable(false)
                        .show(ctx, |ui| {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label("Colour:");
                                ui.color_edit_button_srgb(&mut rgb);
                            });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.button("OK").clicked() {
                                    ok = true;
                                }
                                if ui.button("Cancel").clicked() {
                                    cancelled = true;
                                }
                            });
                        });
                    if ok {
                        if let Some(t) = target {
                            st.borrow_mut().get_mut(t).map(|k| match k {
                                Kind::ColourPicker { rgb: c } => *c = rgb,
                                _ => {}
                            });
                        }
                        if let Some(f) = &cb {
                            if !matches!(f, Value::Null) {
                                let m = crate::objects::colour_map(&rgb);
                                st.borrow_mut().queue_call(f.clone(), vec![m]);
                            }
                        }
                    }
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::Panel { dialog: Some(d), .. } => {
                            d.kind = DialogKind::Colour { rgb, cb, target };
                        }
                        _ => {}
                    });
                    if cancelled {
                        win_open = false;
                    }
                }
                DialogKind::Font { faces, mut sel, size: mut fsize, mut bold, mut italic, cb, target } => {
                    let mut cancelled = false;
                    let mut ok = false;
                    Window::new(RichText::new(title).strong())
                        .open(&mut win_open)
                        .default_size(Vec2::new(size.0, size.1))
                        .resizable(false)
                        .show(ctx, |ui| {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label("Family:");
                                egui::ComboBox::from_id_salt(("fontdlg", id))
                                    .selected_text(faces.get(sel).cloned().unwrap_or_default())
                                    .show_ui(ui, |ui| {
                                        for (i, f) in faces.iter().enumerate() {
                                            ui.selectable_value(&mut sel, i, f.clone());
                                        }
                                    });
                            });
                            ui.horizontal(|ui| {
                                ui.label("Size:");
                                ui.add(egui::DragValue::new(&mut fsize).speed(0.5).range(6.0..=96.0));
                                ui.checkbox(&mut bold, "Bold");
                                ui.checkbox(&mut italic, "Italic");
                            });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.button("OK").clicked() {
                                    ok = true;
                                }
                                if ui.button("Cancel").clicked() {
                                    cancelled = true;
                                }
                            });
                        });
                    if ok {
                        if let Some(t) = target {
                            st.borrow_mut().get_mut(t).map(|k| match k {
                                Kind::FontPicker { face, size: s, bold: b, italic: i } => {
                                    *face = faces.get(sel).cloned().unwrap_or_default();
                                    *s = fsize;
                                    *b = bold;
                                    *i = italic;
                                }
                                _ => {}
                            });
                        }
                        if let Some(f) = &cb {
                            if !matches!(f, Value::Null) {
                                let mut m = ms_core::value::MapT::new();
                                m.insert(
                                    Value::str("face"),
                                    Value::str(faces.get(sel).cloned().unwrap_or_default()),
                                );
                                m.insert(Value::str("pointSize"), Value::num(fsize as f64));
                                m.insert(Value::str("bold"), Value::num(bold as i64 as f64));
                                m.insert(Value::str("italic"), Value::num(italic as i64 as f64));
                                st.borrow_mut().queue_call(f.clone(), vec![Value::map(m)]);
                            }
                        }
                    }
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::Panel { dialog: Some(d), .. } => {
                            d.kind = DialogKind::Font { faces, sel, size: fsize, bold, italic, cb, target };
                        }
                        _ => {}
                    });
                    if cancelled {
                        win_open = false;
                    }
                }
                DialogKind::Prompt { prompt, mut text, cb } => {
                    let mut cancelled = false;
                    let mut ok = false;
                    Window::new(RichText::new(title).strong())
                        .open(&mut win_open)
                        .default_size(Vec2::new(size.0, size.1))
                        .resizable(false)
                        .show(ctx, |ui| {
                            ui.add_space(6.0);
                            ui.label(prompt.clone());
                            ui.add_space(4.0);
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut text)
                                    .id_salt(("prompt", id))
                                    .desired_width(f32::INFINITY),
                            );
                            if resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                ok = true;
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.button("OK").clicked() {
                                    ok = true;
                                }
                                if ui.button("Cancel").clicked() {
                                    cancelled = true;
                                }
                            });
                        });
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::Panel { dialog: Some(d), .. } => {
                            d.kind = DialogKind::Prompt { prompt: prompt.clone(), text: text.clone(), cb: cb.clone() };
                        }
                        _ => {}
                    });
                    if cancelled || ok {
                        win_open = false;
                    }
                    if let Some(f) = &cb {
                        if !matches!(f, Value::Null) {
                            if ok {
                                st.borrow_mut().queue_call(f.clone(), vec![Value::str(text.clone())]);
                            } else if !win_open {
                                st.borrow_mut().queue_call(f.clone(), vec![Value::Null]);
                            }
                        }
                    }
                }
            }
            if ok {
                win_open = false;
            }
            if !win_open {
                st.borrow_mut().dialogs.retain(|&x| x != id);
            }
        }

        self.render_status_bar(ctx);

        let idle = st.borrow().idle.clone();
        if let Some(f) = idle {
            st.borrow_mut().queue_call(f, vec![]);
        }

        self.drain();

        if !st.borrow().running {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

impl MsApp {
    fn handle_accelerators(&mut self, ctx: &egui::Context) {
        let st = self.st.clone();
        let menus = st.borrow().menu_bar.clone();
        let Some(menus) = menus else { return };
        let snapshot = menus.borrow().clone();
        for m in &snapshot {
            for item in m.items.borrow().iter() {
                let Some(combo) = &item.accel else { continue };
                let Some(f) = &item.cb else { continue };
                let Some((key, ctrl, shift, alt)) = parse_accel(combo) else { continue };
                let hit = ctx.input(|i| {
                    i.key_pressed(key)
                        && i.modifiers.ctrl == ctrl
                        && i.modifiers.shift == shift
                        && i.modifiers.alt == alt
                        && i.modifiers.mac_cmd == false
                });
                if hit {
                    st.borrow_mut().queue_call(f.clone(), vec![]);
                }
            }
        }
    }

    fn drain(&mut self) {
        let st = self.st.clone();
        let pending: Vec<(Value, Vec<Value>, bool)> = st.borrow_mut().queue.drain(..).collect();
        for (f, args, close_check) in pending {
            let interp = unsafe { &mut *self.ptr.0 };
            match interp.call_value(&f, args) {
                Ok(res) => {
                    if close_check {
                        let mut s = st.borrow_mut();
                        s.close_pending = false;
                        if !res.truth() {
                            s.force_close = true;
                            s.running = false;
                        }
                    }
                }
                Err(Signal::Err(e)) => {
                    interp.write_str(&format!("gui callback error: {}\n", e));
                    if close_check {
                        let mut s = st.borrow_mut();
                        s.close_pending = false;
                        s.force_close = true;
                        s.running = false;
                    }
                }
                Err(_) => {
                    if close_check {
                        let mut s = st.borrow_mut();
                        s.close_pending = false;
                        s.force_close = true;
                        s.running = false;
                    }
                }
            }
        }
    }

    fn render_menu_bar(&mut self, ctx: &egui::Context) {
        let st = self.st.clone();
        let menus = st.borrow().menu_bar.clone();
        let Some(menus) = menus else { return };
        let snapshot: Vec<MenuDef> = menus.borrow().clone();
        if snapshot.is_empty() {
            return;
        }
        egui::TopBottomPanel::top("ms_menubar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                for m in snapshot {
                    ui.menu_button(&m.title, |ui| {
                        render_menu_items(ui, &st, &m.items);
                    });
                }
            });
        });
    }

    fn render_toolbar(&mut self, ctx: &egui::Context) {
        let st = self.st.clone();
        let tid = st.borrow().toolbar;
        let Some(tid) = tid else { return };
        let tools: Vec<ToolDef> = {
            let s = st.borrow();
            match s.get(tid) {
                Some(Kind::ToolBar { tools }) => tools.clone(),
                _ => vec![],
            }
        };
        if tools.is_empty() {
            return;
        }
        egui::TopBottomPanel::top("ms_toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (ti, t) in tools.iter().enumerate() {
                    if t.sep {
                        ui.separator();
                        continue;
                    }
                    // addCheckTool(): render the checked state in the label.
                    let label = if t.checkable {
                        format!("{} {}", if t.checked { "\u{2611}" } else { "\u{2610}" }, t.label)
                    } else {
                        t.label.clone()
                    };
                    let btn = egui::Button::new(label);
                    let mut resp = ui.add_enabled(t.enabled, btn);
                    if !t.tip.is_empty() {
                        resp = resp.on_hover_text(t.tip.clone());
                    }
                    if resp.clicked() && t.enabled {
                        if t.checkable {
                            // toggleTool()/clicking flips the stored state.
                            let new_checked = !t.checked;
                            st.borrow_mut().get_mut(tid).map(|k| match k {
                                Kind::ToolBar { tools } => {
                                    if let Some(t) = tools.get_mut(ti) {
                                        t.checked = new_checked;
                                    }
                                },
                                _ => {},
                            });
                        }
                        if let Some(f) = &t.cb {
                            st.borrow_mut().queue_call(f.clone(), vec![]);
                        }
                    }
                }
            });
        });
    }

    fn render_status_bar(&mut self, ctx: &egui::Context) {
        let st = self.st.clone();
        let (status, fields) = {
            let s = st.borrow();
            (s.status.clone(), s.status_fields)
        };
        if fields == 0 || status.is_empty() {
            return;
        }
        egui::TopBottomPanel::bottom("ms_status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (i, f) in status.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.label(f.clone());
                }
            });
        });
    }
}

/// Renders the items of one wx menu (recursive for addSubMenu). `items` is
/// the shared item list, so check-item clicks can write the new state back.
fn render_menu_items(ui: &mut egui::Ui, st: &SharedState, items: &std::rc::Rc<std::cell::RefCell<Vec<MenuItemDef>>>) {
    let snapshot = items.borrow().clone();
    for (i, item) in snapshot.iter().enumerate() {
        if item.sep {
            ui.separator();
            continue;
        }
        let mut label = item.label.replace('\t', "    ");
        if let Some(a) = &item.accel {
            label.push_str("    ");
            label.push_str(a);
        }
        if let Some(sub) = &item.sub {
            ui.menu_button(label, |ui| render_menu_items(ui, st, sub));
            continue;
        }
        if let Some(on) = item.checked {
            // Checkable item (menu.checkItem): a checkbox that toggles the
            // stored state and fires the item callback, keeping the menu open
            // like wx does.
            let mut v = on;
            let resp = ui.add_enabled(item.enabled, egui::Checkbox::new(&mut v, label));
            if resp.changed() {
                items.borrow_mut()[i].checked = Some(v);
                if let Some(f) = &item.cb {
                    st.borrow_mut().queue_call(f.clone(), vec![]);
                }
            }
        } else {
            let resp = ui.add_enabled(item.enabled, egui::Button::new(label));
            if resp.clicked() && item.enabled {
                ui.close_menu();
                if let Some(f) = &item.cb {
                    st.borrow_mut().queue_call(f.clone(), vec![]);
                }
            }
        }
    }
}

fn fire_binds(st: &SharedState, binds: &[(String, Value)], ev: &str) {
    for (n, f) in binds {
        if n == ev {
            st.borrow_mut().queue_call(f.clone(), vec![]);
        }
    }
}

// ------------------------------------------------------------- rendering ---

fn render_inner(ui: &mut Ui, st: &SharedState, id: usize) {
    let meta = st.borrow().meta_get(id);
    if !meta.shown {
        return;
    }
    // gui.scrolledWindow: content scrolls when it exceeds the pane
    // (wx.ScrolledWindow parity; setScrollRate is stored for API parity --
    // egui derives the wheel step from the content itself).
    if meta.scrolled {
        ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let desc: Option<Desc> = st.borrow_mut().get(id).map(describe);
                if let Some(d) = desc {
                    if meta.enabled {
                        render_desc(ui, st, id, d);
                    } else {
                        ui.add_enabled_ui(false, |ui| render_desc(ui, st, id, d));
                    }
                }
            });
        return;
    }
    let desc: Option<Desc> = st.borrow_mut().get(id).map(describe);
    if let Some(d) = desc {
        if meta.enabled {
            render_desc(ui, st, id, d);
        } else {
            // widget.setEnabled(false): render the subtree greyed out
            ui.add_enabled_ui(false, |ui| render_desc(ui, st, id, d));
        }
    }
}

enum Desc {
    Panel(Option<usize>),
    BoxSizer { vertical: bool, items: Vec<SizerItem> },
    GridSizer { cols: usize, items: Vec<SizerItem> },
    Label(String),
    StaticLine,
    Button(String),
    Toggle(String, bool),
    TextField {
        text: String,
        password: bool,
        hint: String,
        on_change: Option<Value>,
        on_enter: Option<Value>,
        pending_focus: bool,
        /// searchCtrl extras (wx.SearchCtrl parity).
        max_len: i64,
        on_search: Option<Value>,
        on_cancel: Option<Value>,
        show_cancel: bool,
        show_search: bool,
    },
    MultiText {
        text: String,
        read_only: bool,
        hint: String,
        on_change: Option<Value>,
        binds: Vec<(String, Value)>,
        sel_start: i64,
        sel_end: i64,
        pending_range: Option<(i64, i64)>,
        pending_scroll: bool,
        pending_focus: bool,
        line_nums: bool,
        wrap: bool,
        syntax: String,
    },
    CheckBox(String, bool),
    Radio(String, bool),
    Slider(f64, f64, f64),
    Gauge(f64, f64),
    ListBox(Vec<String>, Option<i64>),
    ListCtrl(Vec<String>, Vec<Vec<String>>, Option<i64>),
    Choice(Vec<String>, usize),
    Tabs(Vec<String>, Vec<usize>, usize),
    Splitter(bool, f32, Option<usize>, Option<usize>, Option<f64>),
    ToolBar,
    Tree {
        children: Vec<(String, Vec<String>)>,
        sel: Option<String>,
        expanded: Vec<String>,
        on_select: Option<Value>,
        on_activate: Option<Value>,
    },
    Spin(i64, i64, i64, Option<Value>),
    Image(String),
    Hyperlink(String, String),
    DatePicker(i64, i64, i64, Option<Value>),
    TimePicker(i64, i64, i64, Option<Value>),
    Calendar(i64, i64, i64),
    ColourPicker([u8; 3]),
    FontPicker(String, f32, bool, bool),
    DirPicker(String),
    FilePicker(String, bool),
    HtmlView(String, bool),
    Spacer(f32),
    WebView {
        url: String,
    },
    GridView {
        rows: usize,
        cols: usize,
        cells: Vec<Vec<String>>,
        col_labels: Vec<String>,
        row_labels: Vec<String>,
        col_widths: Vec<f32>,
        editable: bool,
        on_cell_change: Option<Value>,
        on_cell_select: Option<Value>,
    },
}

fn describe(k: &Kind) -> Desc {
    match k {
        Kind::Panel { sizer, .. } => Desc::Panel(*sizer),
        Kind::BoxSizer { vertical, items } => Desc::BoxSizer {
            vertical: *vertical,
            items: items.iter().cloned().collect(),
        },
        Kind::GridSizer { cols, items } => Desc::GridSizer {
            cols: *cols,
            items: items.iter().cloned().collect(),
        },
        Kind::Label { text } => Desc::Label(text.clone()),
        Kind::StaticLine { .. } => Desc::StaticLine,
        Kind::Button { text, .. } => Desc::Button(text.clone()),
        Kind::Toggle { text, on } => Desc::Toggle(text.clone(), *on),
        Kind::TextField {
            text,
            password,
            hint,
            on_change,
            on_enter,
            pending_focus,
            max_len,
            on_search,
            on_cancel,
            show_cancel,
            show_search,
            ..
        } => {
            Desc::TextField {
                text: text.clone(),
                password: *password,
                hint: hint.clone(),
                on_change: on_change.clone(),
                on_enter: on_enter.clone(),
                pending_focus: *pending_focus,
                max_len: *max_len,
                on_search: on_search.clone(),
                on_cancel: on_cancel.clone(),
                show_cancel: *show_cancel,
                show_search: *show_search,
            }
        }
        Kind::MultiText {
            text,
            read_only,
            hint,
            on_change,
            binds,
            sel_start,
            sel_end,
            pending_range,
            pending_scroll,
            pending_focus,
            line_nums,
            wrap,
            syntax,
            ..
        } => Desc::MultiText {
            text: text.clone(),
            read_only: *read_only,
            hint: hint.clone(),
            on_change: on_change.clone(),
            binds: binds.clone(),
            sel_start: *sel_start,
            sel_end: *sel_end,
            pending_range: *pending_range,
            pending_scroll: *pending_scroll,
            pending_focus: *pending_focus,
            line_nums: *line_nums,
            wrap: *wrap,
            syntax: syntax.clone(),
        },
        Kind::CheckBox { text, checked, .. } => Desc::CheckBox(text.clone(), *checked),
        Kind::Radio { text, checked } => Desc::Radio(text.clone(), *checked),
        Kind::Slider { min, max, val, .. } => Desc::Slider(*min, *max, *val),
        Kind::Gauge { max, val } => Desc::Gauge(*max, *val),
        Kind::ListBox { items, sel, .. } => Desc::ListBox(items.clone(), *sel),
        Kind::ListCtrl { cols, rows, sel, .. } => Desc::ListCtrl(cols.clone(), rows.clone(), *sel),
        Kind::Choice { items, sel, .. } => Desc::Choice(items.clone(), *sel),
        Kind::Tabs { titles, pages, cur, .. } => Desc::Tabs(titles.clone(), pages.clone(), *cur),
        Kind::Splitter { vertical, sash, first, second, pending_sash } => {
            Desc::Splitter(*vertical, *sash, *first, *second, *pending_sash)
        }
        Kind::ToolBar { .. } => Desc::ToolBar,
        Kind::Tree { children, sel, expanded, on_select, on_activate } => Desc::Tree {
            children: children.clone(),
            sel: sel.clone(),
            expanded: expanded.clone(),
            on_select: on_select.clone(),
            on_activate: on_activate.clone(),
        },
        Kind::Spin { min, max, val, on_change } => Desc::Spin(*min, *max, *val, on_change.clone()),
        Kind::ImageWidget { path, .. } => Desc::Image(path.clone()),
        Kind::Hyperlink { text, url } => Desc::Hyperlink(text.clone(), url.clone()),
        Kind::DatePicker { y, m, d, on_change } => Desc::DatePicker(*y, *m, *d, on_change.clone()),
        Kind::TimePicker { h, m, s, on_change } => Desc::TimePicker(*h, *m, *s, on_change.clone()),
        Kind::Calendar { y, m, day } => Desc::Calendar(*y, *m, *day),
        Kind::ColourPicker { rgb } => Desc::ColourPicker(*rgb),
        Kind::FontPicker { face, size, bold, italic } => {
            Desc::FontPicker(face.clone(), *size, *bold, *italic)
        }
        Kind::DirPicker { path } => Desc::DirPicker(path.clone()),
        Kind::FilePicker { path, save } => Desc::FilePicker(path.clone(), *save),
        Kind::HtmlView { content, markdown } => Desc::HtmlView(content.clone(), *markdown),
        Kind::Spacer { size } => Desc::Spacer(*size),
        Kind::WebView { url, .. } => Desc::WebView { url: url.clone() },
        Kind::GridView {
            rows,
            cols,
            cells,
            col_labels,
            row_labels,
            col_widths,
            editable,
            on_cell_change,
            on_cell_select,
            ..
        } => Desc::GridView {
            rows: *rows,
            cols: *cols,
            cells: cells.clone(),
            col_labels: col_labels.clone(),
            row_labels: row_labels.clone(),
            col_widths: col_widths.clone(),
            editable: *editable,
            on_cell_change: on_cell_change.clone(),
            on_cell_select: on_cell_select.clone(),
        },
    }
}

fn render_desc(ui: &mut Ui, st: &SharedState, id: usize, d: Desc) {
    match d {
        Desc::Panel(sizer) => {
            let bg = st.borrow().meta_get(id).bg;
            match bg {
                Some([r, g, b]) => {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(r, g, b))
                        .show(ui, |ui| {
                            if let Some(sz) = sizer {
                                render_inner(ui, st, sz);
                            }
                        });
                }
                None => {
                    if let Some(sz) = sizer {
                        render_inner(ui, st, sz);
                    }
                }
            }
        }
        Desc::BoxSizer { vertical, items } => render_box(ui, st, vertical, items),
        Desc::GridSizer { cols, items } => {
            egui::Grid::new(egui::Id::new(("msgrid", id))).show(ui, |ui| {
                for chunk in items.chunks(cols.max(1)) {
                    for it in chunk {
                        render_inner(ui, st, it.widget);
                    }
                    ui.end_row();
                }
            });
        }
        Desc::Label(text) => {
            let fg = st.borrow().meta_get(id).fg;
            match fg {
                Some([r, g, b]) => ui.label(
                    egui::RichText::new(text).color(egui::Color32::from_rgb(r, g, b)),
                ),
                None => ui.label(text),
            };
        }
        Desc::StaticLine => {
            ui.separator();
        }
        Desc::Button(text) => {
            if ui.button(text).clicked() {
                let hit = {
                    let s = st.borrow_mut();
                    let hit = s.get(id).map(|k| match k {
                        Kind::Button { on_click, close_dialog, .. } => {
                            (on_click.clone(), *close_dialog)
                        }
                        _ => (None, None),
                    });
                    hit
                };
                if let Some((f, close)) = hit {
                    if let Some(d) = close {
                        if let Some(Kind::Panel { dialog: Some(di), .. }) = st.borrow_mut().get_mut(d) {
                            di.open = false;
                        }
                        st.borrow_mut().dialogs.retain(|&x| x != d);
                    }
                    if let Some(f) = f {
                        st.borrow_mut().queue_call(f, vec![]);
                    }
                }
            }
        }
        Desc::Toggle(text, on) => {
            let mut v = on;
            if ui.toggle_value(&mut v, text).changed() {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Toggle { on, .. } => *on = v,
                    _ => {}
                });
            }
        }
        Desc::TextField { text, password, hint, on_change, on_enter, pending_focus, max_len, on_search, on_cancel, show_cancel, show_search } => {
            // searchCtrl parity: a search field renders a magnifier and a
            // cancel button, honours setMaxLength, and fires onSearch on
            // Enter / magnifier click and onCancel on the cancel button.
            let is_search = on_search.is_some() || show_cancel || show_search;
            let fire = |st: &SharedState, f: &Option<Value>| {
                if let Some(f) = f {
                    st.borrow_mut().queue_call(f.clone(), vec![]);
                }
            };
            let field = |ui: &mut egui::Ui, st: &SharedState, text: &str| -> (egui::Response, String) {
                let mut t = text.to_string();
                let edit = egui::TextEdit::singleline(&mut t)
                    .password(password)
                    .hint_text(hint)
                    .char_limit(if max_len > 0 { max_len as usize } else { usize::MAX });
                let resp = ui.add(edit);
                if pending_focus {
                    resp.request_focus();
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::TextField { pending_focus: pf, .. } => *pf = false,
                        _ => {}
                    });
                }
                (resp, t)
            };
            if is_search {
                let (resp, t) = ui
                    .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if show_search {
                            ui.label("\u{1f50d}");
                        }
                        field(ui, st, &text)
                    })
                    .inner;
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if resp.changed() || enter {
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::TextField { text, .. } => *text = t.clone(),
                        _ => {}
                    });
                }
                if resp.changed() {
                    if let Some(f) = on_change {
                        st.borrow_mut().queue_call(f, vec![]);
                    }
                }
                if enter {
                    if let Some(f) = on_enter {
                        st.borrow_mut().queue_call(f, vec![]);
                    }
                    // wx SearchCtrl: Enter raises the search event.
                    fire(st, &on_search);
                }
                if show_cancel {
                    if ui.small_button("\u{2715}").clicked() {
                        st.borrow_mut().get_mut(id).map(|k| match k {
                            Kind::TextField { text, .. } => *text = String::new(),
                            _ => {}
                        });
                        fire(st, &on_cancel);
                    }
                }
            } else {
                let (resp, t) = field(ui, st, &text);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if resp.changed() || enter {
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::TextField { text, .. } => *text = t.clone(),
                        _ => {}
                    });
                }
                if resp.changed() {
                    if let Some(f) = on_change {
                        st.borrow_mut().queue_call(f, vec![]);
                    }
                }
                if enter {
                    if let Some(f) = on_enter {
                        st.borrow_mut().queue_call(f, vec![]);
                    }
                }
            }
        }
        Desc::MultiText {
            text,
            read_only,
            hint,
            on_change,
            binds,
            sel_start,
            sel_end,
            pending_range,
            pending_scroll,
            pending_focus,
            line_nums,
            wrap,
            syntax,
        } => {
            let mut t = text.clone();
            let highlight = line_nums || (!syntax.is_empty() && syntax != "text");
            ScrollArea::vertical()
                .id_salt(("mstext_area", id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Fill the pane vertically like a wx code editor instead
                    // of collapsing to the height of the content.
                    let avail_h = ui.available_height().max(80.0);
                    let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
                    // Reserve room for the frame margins so the content never
                    // exceeds the scroll area's own size (which would grow
                    // the widget past its pane and spawn a stray scrollbar).
                    let rows = ((avail_h - 12.0) / row_h).floor().max(4.0) as usize;
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::TOP), |ui| {
                    let mut gutter = Rect::NOTHING;
                    let font_id = ui
                        .style()
                        .text_styles
                        .get(&egui::TextStyle::Monospace)
                        .cloned()
                        .unwrap_or_else(|| egui::FontId::monospace(14.0));
                    if line_nums {
                        let n = t.split('\n').count().max(1);
                        let digits = (((n as f32).log10().floor() as usize) + 1).clamp(3, 5);
                        let num_w = ui.fonts(|f| {
                            f.layout_no_wrap("9".repeat(digits), font_id.clone(), Color32::WHITE)
                                .size()
                                .x
                        });
                        let gut_w = num_w.max(12.0) + 14.0;
                        let (gr, _) = ui.allocate_exact_size(
                            Vec2::new(gut_w, rows as f32 * row_h),
                            Sense::hover(),
                        );
                        gutter = gr;
                    }
                    // egui 0.29 disables word wrap via an infinite desired
                    // width (the galley then lays each logical line out on a
                    // single row and the scroll area gains a horizontal bar).
                    let avail_w = if wrap { ui.available_width() } else { f32::INFINITY };
                    // Code editors (line-number gutter, or a non-"text"
                    // syntax hint) get MiniScript syntax highlighting via a
                    // custom layouter; output panes stay plain.
                    let mut layouter =
                        |ui: &egui::Ui, text: &str, wrap_width: f32| -> std::sync::Arc<egui::Galley> {
                            if highlight && text.len() <= 500_000 {
                                crate::highlight::layout(ui, text, wrap_width)
                            } else {
                                let job = egui::text::LayoutJob::simple(
                                    text.to_owned(),
                                    font_id.clone(),
                                    ui.visuals().text_color(),
                                    wrap_width,
                                );
                                ui.fonts(|f| f.layout_job(job))
                            }
                        };
                    let edit = egui::TextEdit::multiline(&mut t)
                        .code_editor()
                        .hint_text(hint)
                        .desired_width(avail_w)
                        .desired_rows(rows)
                        .layouter(&mut layouter);
                    let out = if wrap {
                        edit.show(ui)
                    } else {
                        egui::ScrollArea::both()
                            .id_salt(("mstext_area_h", id))
                            .auto_shrink([false, false])
                            .show(ui, |ui| edit.show(ui))
                            .inner
                    };
                    if line_nums && gutter.width() > 0.0 {
                        let painter = ui.painter();
                        painter.rect_filled(gutter, 0.0, ui.visuals().faint_bg_color);
                        painter.line_segment(
                            [
                                gutter.right_top() + egui::vec2(-1.0, 0.0),
                                gutter.right_bottom() + egui::vec2(-1.0, 0.0),
                            ],
                            egui::Stroke::new(1.0_f32, Color32::from_gray(80)),
                        );
                        // Number logical lines; a wrapped line occupies
                        // several galley rows and gets only one number, so
                        // numbers stay aligned with the code they label.
                        let mut line_no = 1usize;
                        let mut at_line_start = true;
                        for row in out.galley.rows.iter() {
                            if at_line_start {
                                painter.text(
                                    egui::Pos2::new(
                                        gutter.right() - 8.0,
                                        out.galley_pos.y + row.rect.min.y,
                                    ),
                                    egui::Align2::RIGHT_TOP,
                                    line_no.to_string(),
                                    font_id.clone(),
                                    ui.visuals().weak_text_color(),
                                );
                            }
                            at_line_start = row.ends_with_newline;
                            if row.ends_with_newline {
                                line_no += 1;
                            }
                        }
                    }
                    if tracing() {
                        eprintln!("[multitext {}] avail_h={} rows={} resp.rect={:?} scroll_outer={:?}", id, avail_h, rows, out.response.rect, ui.max_rect());
                    }
                    let resp = out.response.clone();
                    if pending_focus {
                        resp.request_focus();
                    }
                    if let Some((a, b)) = pending_range {
                        let mut s2 = out.state.clone();
                        s2.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(a.max(0) as usize),
                            CCursor::new(b.max(0) as usize),
                        )));
                        s2.store(ui.ctx(), resp.id);
                        if pending_scroll {
                            let crect = out.galley.pos_from_ccursor(CCursor::new(a.max(0) as usize));
                            let abs = Rect::from_min_size(
                                out.galley_pos + crect.min.to_vec2(),
                                crect.size(),
                            );
                            ui.scroll_to_rect(abs.expand(24.0), None);
                        }
                    }
                    let (ns, ne) = match &out.cursor_range {
                        Some(r) => {
                            let cc = CCursorRange {
                                primary: r.primary.ccursor,
                                secondary: r.secondary.ccursor,
                            };
                            let s = cc.sorted();
                            (s[0].index as i64, s[1].index as i64)
                        }
                        None => (0, 0),
                    };
                    let changed = resp.changed();
                    let moved = ns != sel_start || ne != sel_end;
                    if changed {
                        fire_binds(st, &binds, "keyUp");
                    }
                    if moved && !changed {
                        fire_binds(st, &binds, "mouseUp");
                    }
                    if resp.double_clicked() {
                        fire_binds(st, &binds, "doubleClick");
                    }
                    let now_t = ui.input(|i| i.time);
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::MultiText {
                            text,
                            sel_start,
                            sel_end,
                            pending_range,
                            pending_scroll,
                            pending_focus,
                            read_only,
                            undo_stack,
                            redo_stack,
                            last_edit,
                            ..
                        } => {
                            if !*read_only {
                                if changed && now_t - *last_edit > 0.7 {
                                    undo_stack.push(text.clone());
                                    if undo_stack.len() > 100 {
                                        undo_stack.remove(0);
                                    }
                                    redo_stack.clear();
                                }
                                *text = t.clone();
                            }
                            *last_edit = now_t;
                            *sel_start = ns;
                            *sel_end = ne;
                            *pending_range = None;
                            *pending_scroll = false;
                            *pending_focus = false;
                        }
                        _ => {}
                    });
                    if changed && !read_only {
                        if let Some(f) = on_change {
                            st.borrow_mut().queue_call(f, vec![]);
                        }
                    }
                    });
                });
        }
        Desc::CheckBox(text, checked) => {
            let mut c = checked;
            if ui.checkbox(&mut c, text).changed() {
                let f = st.borrow_mut().get(id).map(|k| match k {
                    Kind::CheckBox { on_change, .. } => on_change.clone(),
                    _ => None,
                });
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::CheckBox { checked, .. } => *checked = c,
                    _ => {}
                });
                if let Some(Some(f)) = f {
                    st.borrow_mut().queue_call(f, vec![]);
                }
            }
        }
        Desc::Radio(text, checked) => {
            let c = checked;
            if ui.radio(c, text).clicked() {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Radio { checked, .. } => *checked = true,
                    _ => {}
                });
            }
        }
        Desc::Slider(min, max, val) => {
            let mut v = val;
            if ui.add(Slider::new(&mut v, min..=max)).changed() {
                let f = st.borrow_mut().get(id).map(|k| match k {
                    Kind::Slider { on_change, .. } => on_change.clone(),
                    _ => None,
                });
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Slider { val, .. } => *val = v,
                    _ => {}
                });
                if let Some(Some(f)) = f {
                    st.borrow_mut().queue_call(f, vec![]);
                }
            }
        }
        Desc::Gauge(max, val) => {
            if max <= 0.0 {
                // Python parity: progressBar range 0 = indeterminate (Pulse)
                ui.add(egui::Spinner::new().size(18.0));
            } else {
                let frac = (val / max).clamp(0.0, 1.0) as f32;
                ui.add(egui::ProgressBar::new(frac).show_percentage());
            }
        }
        Desc::ListBox(items, sel) => {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                for (i, it) in items.iter().enumerate() {
                    let selected = sel == Some(i as i64);
                    if ui.selectable_label(selected, it).clicked() {
                        let f = st.borrow_mut().get(id).map(|k| match k {
                            Kind::ListBox { on_select, .. } => on_select.clone(),
                            _ => None,
                        });
                        st.borrow_mut().get_mut(id).map(|k| match k {
                            Kind::ListBox { sel, .. } => *sel = Some(i as i64),
                            _ => {}
                        });
                        if let Some(Some(f)) = f {
                            st.borrow_mut().queue_call(f, vec![]);
                        }
                    }
                }
            });
        }
        Desc::ListCtrl(cols, rows, sel) => {
            ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                egui::Grid::new(egui::Id::new(("mslistctrl", id)))
                    .striped(true)
                    .show(ui, |ui| {
                        for c in &cols {
                            ui.label(RichText::new(c).strong());
                        }
                        ui.end_row();
                        for (r, row) in rows.iter().enumerate() {
                            for cell in row {
                                let selected = sel == Some(r as i64);
                                if ui.selectable_label(selected, cell).clicked() {
                                    let f = st.borrow_mut().get(id).map(|k| match k {
                                        Kind::ListCtrl { on_select, .. } => on_select.clone(),
                                        _ => None,
                                    });
                                    st.borrow_mut().get_mut(id).map(|k| match k {
                                        Kind::ListCtrl { sel, .. } => *sel = Some(r as i64),
                                        _ => {}
                                    });
                                    if let Some(Some(f)) = f {
                                        st.borrow_mut().queue_call(f, vec![]);
                                    }
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        }
        Desc::Choice(items, sel) => {
            let selected = items.get(sel).cloned().unwrap_or_default();
            egui::ComboBox::from_id_salt(("mschoice", id))
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for (i, it) in items.iter().enumerate() {
                        if ui.selectable_label(i == sel, it).clicked() {
                            let f = st.borrow_mut().get(id).map(|k| match k {
                                Kind::Choice { on_select, .. } => on_select.clone(),
                                _ => None,
                            });
                            st.borrow_mut().get_mut(id).map(|k| match k {
                                Kind::Choice { sel, .. } => *sel = i,
                                _ => {}
                            });
                            if let Some(Some(f)) = f {
                                st.borrow_mut().queue_call(f, vec![]);
                            }
                        }
                    }
                });
        }
        Desc::Tabs(titles, pages, cur) => {
            ui.horizontal(|ui| {
                for (i, t) in titles.iter().enumerate() {
                    if ui.selectable_label(i == cur, t).clicked() {
                        let f = st.borrow_mut().get(id).map(|k| match k {
                            Kind::Tabs { on_change, .. } => on_change.clone(),
                            _ => None,
                        });
                        st.borrow_mut().get_mut(id).map(|k| match k {
                            Kind::Tabs { cur, .. } => *cur = i,
                            _ => {}
                        });
                        if let Some(Some(f)) = f {
                            st.borrow_mut().queue_call(f, vec![]);
                        }
                    }
                }
            });
            ui.separator();
            if let Some(p) = pages.get(cur) {
                if *p != usize::MAX {
                    render_inner(ui, st, *p);
                }
            }
        }
        Desc::Splitter(vertical, sash_in, first, second, pending_sash) => {
            let avail = ui.available_size();
            let sep = 6.0;
            let mut sash = sash_in;
            {
                let total = if vertical { avail.y - sep } else { avail.x - sep };
                if let Some(px) = pending_sash.clone() {
                    if total > 1.0 {
                        sash = if px >= 0.0 {
                            (px / total as f64) as f32
                        } else {
                            (((total as f64) + px) / (total as f64)) as f32
                        }
                        .clamp(0.05, 0.95);
                        let new_sash = sash;
                        st.borrow_mut().get_mut(id).map(|k| match k {
                            Kind::Splitter { sash, pending_sash, .. } => {
                                *sash = new_sash;
                                *pending_sash = None;
                            }
                            _ => {}
                        });
                    }
                }
            }
            // Budget the egui item-spacing around the separator, otherwise
            // the second pane overflows the parent and gets clipped.
            let sp = if vertical {
                ui.spacing().item_spacing.y
            } else {
                ui.spacing().item_spacing.x
            };
            let (first_size, second_size) = if vertical {
                let usable = (avail.y - sep - 2.0 * sp).max(40.0);
                let fh = usable * sash;
                (Vec2::new(avail.x, fh), Vec2::new(avail.x, usable - fh))
            } else {
                let usable = (avail.x - sep - 2.0 * sp).max(40.0);
                let fw = usable * sash;
                (Vec2::new(fw, avail.y), Vec2::new(usable - fw, avail.y))
            };
            // Render the two panes + separator in the split direction; the
            // surrounding layout may be top-down (wx sizers nest splitters
            // inside vertical boxes), so side-by-side splits must explicitly
            // switch to a horizontal layout or the second pane is placed
            // below the fold instead of beside the first.
            let mut new_sash = sash;
            let render_panes = |ui: &mut Ui, new_sash: &mut f32| {
                if let Some(f) = first {
                    let r = ui.allocate_ui(first_size, |ui| {
                        render_inner(ui, st, f);
                        ui.min_rect()
                    });
                    if tracing() {
                        eprintln!("[splitter {} vert={}] avail={:?} first_size={:?} first_min={:?} cursor_after={:?}", id, vertical, avail, first_size, r.inner, ui.cursor());
                    }
                }
            {
                let (rect, resp) = ui.allocate_exact_size(
                    if vertical { Vec2::new(avail.x, sep) } else { Vec2::new(sep, avail.y) },
                    Sense::drag(),
                );
                let total = if vertical { avail.y - sep } else { avail.x - sep };
                // Only move the sash while the separator itself is dragged;
                // plain pointer movement elsewhere must not resize panes.
                if resp.dragged() && total > 1.0 {
                    let d = if vertical { resp.drag_delta().y } else { resp.drag_delta().x };
                    *new_sash = (sash + d / total).clamp(0.05, 0.95);
                }
                let col = if resp.dragged() {
                    Color32::from_gray(150)
                } else if resp.hovered() {
                    Color32::from_gray(115)
                } else {
                    Color32::from_gray(90)
                };
                ui.painter().rect_filled(rect, 2.0, col);
                if vertical {
                    resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);
                } else {
                    resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                }
                if tracing() {
                    eprintln!("[splitter {} vert={}] sep rect={:?}", id, vertical, rect);
                }
            }
            if let Some(s) = second {
                let r = ui.allocate_ui(second_size, |ui| {
                    render_inner(ui, st, s);
                    ui.min_rect()
                });
                if tracing() {
                    eprintln!("[splitter {} vert={}] second_size={:?} second_min={:?} cursor_after={:?}", id, vertical, second_size, r.inner, ui.cursor());
                }
            }
            };
            if vertical {
                ui.vertical(|ui| render_panes(ui, &mut new_sash));
            } else {
                ui.horizontal(|ui| render_panes(ui, &mut new_sash));
            }
            if (new_sash - sash).abs() > f32::EPSILON {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Splitter { sash, .. } => *sash = new_sash,
                    _ => {}
                });
            }
        }
        Desc::ToolBar => {}
        Desc::Tree { children, sel, expanded, on_select, on_activate } => {
            render_tree(ui, st, id, children, sel, expanded, on_select, on_activate);
        }
        Desc::Spin(min, max, val, on_change) => {
            let mut v = val;
            let mut bumped = false;
            ui.horizontal(|ui| {
                if ui.button("\u{2212}").clicked() {
                    v = (v - 1).max(min);
                    bumped = true;
                }
                ui.add(egui::DragValue::new(&mut v).speed(1.0).range(min..=max));
                if ui.button("+").clicked() {
                    v = (v + 1).min(max);
                    bumped = true;
                }
            });
            if v != val || bumped {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Spin { val, .. } => *val = v,
                    _ => {}
                });
                if let Some(f) = on_change {
                    st.borrow_mut().queue_call(f, vec![Value::num(v as f64)]);
                }
            }
        }
        Desc::Image(path) => {
            if path.is_empty() {
                ui.weak("(no image)");
            } else if let Some(tex) = load_image_texture(ui, id, &path) {
                ui.add(egui::Image::from_texture(&tex).max_size(ui.available_size()));
            } else {
                ui.weak(format!("(cannot load {})", path));
            }
        }
        Desc::Hyperlink(text, url) => {
            if url.is_empty() {
                ui.label(text);
            } else {
                ui.hyperlink_to(text, url);
            }
        }
        Desc::DatePicker(y, m, d, on_change) => {
            let (mut ny, mut nm, mut nd) = (y, m, d);
            let mut changed = false;
            ui.horizontal(|ui| {
                if ui.add(egui::DragValue::new(&mut ny).range(1900..=2100)).changed() {
                    changed = true;
                }
                ui.label("-");
                if ui.add(egui::DragValue::new(&mut nm).range(1..=12)).changed() {
                    changed = true;
                }
                ui.label("-");
                let dim = days_in_month(ny, nm);
                nd = nd.clamp(1, dim);
                if ui.add(egui::DragValue::new(&mut nd).range(1..=dim)).changed() {
                    changed = true;
                }
            });
            if changed {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::DatePicker { y, m, d, .. } => {
                        *y = ny;
                        *m = nm;
                        *d = nd;
                    }
                    _ => {}
                });
                if let Some(f) = on_change {
                    st.borrow_mut().queue_call(f, vec![]);
                }
            }
        }
        Desc::TimePicker(h, m, s, on_change) => {
            let (mut nh, mut nm, mut ns) = (h, m, s);
            let mut changed = false;
            ui.horizontal(|ui| {
                if ui.add(egui::DragValue::new(&mut nh).range(0..=23)).changed() {
                    changed = true;
                }
                ui.label(":");
                if ui.add(egui::DragValue::new(&mut nm).range(0..=59)).changed() {
                    changed = true;
                }
                ui.label(":");
                if ui.add(egui::DragValue::new(&mut ns).range(0..=59)).changed() {
                    changed = true;
                }
            });
            if changed {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::TimePicker { h, m, s, .. } => {
                        *h = nh;
                        *m = nm;
                        *s = ns;
                    }
                    _ => {}
                });
                if let Some(f) = on_change {
                    st.borrow_mut().queue_call(f, vec![]);
                }
            }
        }
        Desc::Calendar(y, m, day) => {
            render_calendar(ui, st, id, y, m, day);
        }
        Desc::ColourPicker(rgb) => {
            let mut c = rgb;
            let resp = ui.color_edit_button_srgb(&mut c);
            if resp.changed() {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::ColourPicker { rgb } => *rgb = c,
                    _ => {}
                });
            }
        }
        Desc::FontPicker(face, size, bold, italic) => {
            let label = format!("Font: {} {}pt{}{}", face, size, if bold { " bold" } else { "" }, if italic { " italic" } else { "" });
            if ui.button(label).clicked() {
                let mut s = st.borrow_mut();
                let dlg = s.add_widget(Kind::Panel {
                    sizer: None,
                    dialog: Some(DialogInfo {
                        title: "Choose a font".to_string(),
                        size: (380.0, 240.0),
                        open: true,
                        kind: DialogKind::Font {
                            faces: [
                                "Ubuntu-Light", "Hack", "serif", "monospace", "proportional",
                            ]
                            .iter()
                            .map(|s| s.to_string())
                            .collect(),
                            sel: 0,
                            size,
                            bold,
                            italic,
                            cb: None,
                            target: Some(id),
                        },
                    }),
                });
                s.dialogs.push(dlg);
            }
        }
        Desc::DirPicker(path) => {
            ui.horizontal(|ui| {
                if ui.button("Browse...").clicked() {
                    let picked = crate::objects::native_dir_dialog_pub(&path);
                    if let Some(p) = picked {
                        st.borrow_mut().get_mut(id).map(|k| match k {
                            Kind::DirPicker { path } => *path = p,
                            _ => {}
                        });
                    }
                }
                ui.label(if path.is_empty() { "(no folder selected)" } else { path.as_str() });
            });
        }
        Desc::FilePicker(path, save) => {
            ui.horizontal(|ui| {
                if ui.button("Browse...").clicked() {
                    let picked = crate::objects::native_file_dialog_pub("", "", save);
                    if let Some(p) = picked {
                        st.borrow_mut().get_mut(id).map(|k| match k {
                            Kind::FilePicker { path, .. } => *path = p,
                            _ => {}
                        });
                    }
                }
                ui.label(if path.is_empty() { "(no file selected)" } else { path.as_str() });
            });
        }
        Desc::HtmlView(content, markdown) => {
            ScrollArea::vertical()
                .id_salt(("htmlview", id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let text = if markdown { content } else { strip_html(&content) };
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new(if text.is_empty() { " ".to_string() } else { text }));
                });
        }
        Desc::Spacer(size) => {
            ui.add_space(size);
        }
        Desc::WebView { url } => {
            ui.horizontal(|ui| {
                ui.label("URL:");
                ui.monospace(url.clone());
            });
            ui.separator();
            ui.label("Native web content is not rendered by the egui engine.");
            ui.label("loadURL/getTitle/runScript operate on the URL state;");
            ui.label("onNavigate/onLoaded callbacks fire from script calls.");
        }
        Desc::GridView { rows, cols, cells, col_labels, row_labels, col_widths, editable, on_cell_change, on_cell_select } => {
            ScrollArea::both()
                .id_salt(("gridview", id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new(("grid", id)).striped(true).show(ui, |ui| {
                        let has_col_labels = col_labels.iter().any(|c| !c.is_empty());
                        let has_row_labels = row_labels.iter().any(|r| !r.is_empty());
                        if has_col_labels {
                            if has_row_labels {
                                ui.weak("");
                            }
                            for c in 0..cols {
                                ui.weak(col_labels.get(c).cloned().unwrap_or_default());
                            }
                            ui.end_row();
                        }
                        for r in 0..rows.min(cells.len()) {
                            if has_row_labels {
                                ui.weak(row_labels.get(r).cloned().unwrap_or_default());
                            }
                            for c in 0..cols {
                                let val = cells
                                    .get(r)
                                    .and_then(|row| row.get(c))
                                    .cloned()
                                    .unwrap_or_default();
                                if editable {
                                    let mut v = val;
                                    let w = col_widths.get(c).copied().filter(|w| *w > 0.0).unwrap_or(70.0);
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut v)
                                            .id_salt(("cell", id, r, c))
                                            .desired_width(w),
                                    );
                                    if resp.changed() {
                                        st.borrow_mut().get_mut(id).map(|k| match k {
                                            Kind::GridView { cells, rows, cols, .. } => {
                                                if r < *rows && c < *cols {
                                                    if let Some(row) = cells.get_mut(r) {
                                                        if let Some(cell) = row.get_mut(c) {
                                                            *cell = v.clone();
                                                        }
                                                    }
                                                }
                                            }
                                            _ => {}
                                        });
                                        if let Some(f) = &on_cell_change {
                                            st.borrow_mut().queue_call(f.clone(), vec![]);
                                        }
                                    }
                                    if resp.clicked() {
                                        if let Some(f) = &on_cell_select {
                                            st.borrow_mut().queue_call(f.clone(), vec![]);
                                        }
                                    }
                                } else {
                                    ui.label(val);
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
        }
    }
}

fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn render_tree(
    ui: &mut Ui,
    st: &SharedState,
    id: usize,
    children: Vec<(String, Vec<String>)>,
    sel: Option<String>,
    expanded: Vec<String>,
    on_select: Option<Value>,
    on_activate: Option<Value>,
) {
    let map: std::collections::HashMap<String, Vec<String>> = children.into_iter().collect();
    let roots = map.get("").cloned().unwrap_or_default();
    ScrollArea::vertical()
        .id_salt(("tree", id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            render_tree_level(ui, st, id, &map, "", &roots, &sel, &expanded, &on_select, &on_activate);
        });
}

#[allow(clippy::too_many_arguments)]
fn render_tree_level(
    ui: &mut Ui,
    st: &SharedState,
    id: usize,
    map: &std::collections::HashMap<String, Vec<String>>,
    parent: &str,
    labels: &[String],
    sel: &Option<String>,
    expanded: &[String],
    on_select: &Option<Value>,
    on_activate: &Option<Value>,
) {
    for label in labels {
        let path = if parent.is_empty() {
            label.clone()
        } else {
            format!("{}/{}", parent, label)
        };
        let kids = map.get(&path).cloned().unwrap_or_default();
        let has_kids = !kids.is_empty();
        let open = expanded.iter().any(|p| p == &path);
        ui.horizontal(|ui| {
            ui.add_space((path.matches('/').count().saturating_sub(if parent.is_empty() { 0 } else { 1 }) * 14) as f32);
            if has_kids {
                let arrow = if open { "\u{25be}" } else { "\u{25b8}" };
                if ui.small_button(arrow).clicked() {
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::Tree { expanded, .. } => {
                            if open {
                                expanded.retain(|p| p != &path);
                            } else {
                                expanded.push(path.clone());
                            }
                        }
                        _ => {}
                    });
                }
            } else {
                ui.add_space(24.0);
            }
            let text = RichText::new(label.clone());
            let text = if sel.as_deref() == Some(path.as_str()) {
                text.strong()
            } else {
                text
            };
            let resp = ui.selectable_label(sel.as_deref() == Some(path.as_str()), text);
            if resp.clicked() {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Tree { sel, .. } => *sel = Some(path.clone()),
                    _ => {}
                });
                if let Some(f) = on_select {
                    st.borrow_mut().queue_call(f.clone(), vec![]);
                }
            }
            if resp.double_clicked() {
                if let Some(f) = on_activate {
                    st.borrow_mut().queue_call(f.clone(), vec![]);
                }
            }
        });
        if has_kids && open {
            render_tree_level(ui, st, id, map, &path, &kids, sel, expanded, on_select, on_activate);
        }
    }
}

fn render_calendar(ui: &mut Ui, st: &SharedState, id: usize, y: i64, m: i64, day: i64) {
    let months = [
        "January", "February", "March", "April", "May", "June", "July", "August",
        "September", "October", "November", "December",
    ];
    ui.horizontal(|ui| {
        if ui.button("<").clicked() {
            let (ny, nm) = if m <= 1 { (y - 1, 12) } else { (y, m - 1) };
            st.borrow_mut().get_mut(id).map(|k| match k {
                Kind::Calendar { y, m, .. } => {
                    *y = ny;
                    *m = nm;
                }
                _ => {}
            });
        }
        ui.label(RichText::new(format!("{} {}", months[(m.clamp(1, 12) - 1) as usize], y)).strong());
        if ui.button(">").clicked() {
            let (ny, nm) = if m >= 12 { (y + 1, 1) } else { (y, m + 1) };
            st.borrow_mut().get_mut(id).map(|k| match k {
                Kind::Calendar { y, m, .. } => {
                    *y = ny;
                    *m = nm;
                }
                _ => {}
            });
        }
    });
    egui::Grid::new(("calgrid", id)).striped(true).show(ui, |ui| {
        for wd in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            ui.weak(wd);
        }
        ui.end_row();
        let dim = days_in_month(y, m);
        // weekday of the 1st (1970-01-01 was a Thursday; MiniScript-era math)
        let a = (14 - m) / 12;
        let yy = y - a;
        let mm = m + 12 * a - 2;
        let first = (1 + yy + yy / 4 - yy / 100 + yy / 400 + (31 * mm) / 12).rem_euclid(7);
        // Zeller-like: 0=Sunday; convert to Monday-first index
        let offset = (first + 6) % 7;
        let mut col = 0usize;
        for _ in 0..offset {
            ui.weak("");
            col += 1;
        }
        for dd in 1..=dim {
            let lbl = format!("{}", dd);
            let btn = if dd == day {
                ui.button(RichText::new(lbl.clone()).strong())
            } else {
                ui.button(lbl.clone())
            };
            if btn.clicked() {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Calendar { day, .. } => *day = dd,
                    _ => {}
                });
            }
            col += 1;
            if col % 7 == 0 {
                ui.end_row();
            }
        }
    });
}

thread_local! {
    static TEX_CACHE: std::cell::RefCell<std::collections::HashMap<(usize, String), egui::TextureHandle>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn load_image_texture(ui: &Ui, id: usize, path: &str) -> Option<egui::TextureHandle> {
    TEX_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(tex) = cache.get(&(id, path.to_string())) {
            return Some(tex.clone());
        }
        let bytes = std::fs::read(path).ok()?;
        let img = image::load_from_memory(&bytes).ok()?;
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        let tex = ui
            .ctx()
            .load_texture(format!("image-{}", id), color, egui::TextureOptions::LINEAR);
        cache.insert((id, path.to_string()), tex.clone());
        Some(tex)
    })
}

fn render_box(ui: &mut Ui, st: &SharedState, vertical: bool, items: Vec<SizerItem>) {
    let n = items.len();
    let wrap: Box<dyn FnOnce(&mut Ui)> = if vertical {
        Box::new(|ui: &mut Ui| {
            for (idx, it) in items.iter().enumerate() {
                // wx sizer semantics: the proportion shares the space along
                // the MAJOR axis (height here); wx.EXPAND stretches the item
                // across the MINOR axis (the full width) -- even with
                // proportion 0, which is how notebook row panels are added.
                let prop_sum: i64 = items[idx..]
                    .iter()
                    .filter(|x| x.proportion > 0)
                    .map(|x| x.proportion)
                    .sum();
                let avail = ui.available_size();
                let sp = ui.spacing().item_spacing.y;
                if it.proportion > 0 && prop_sum > 0 {
                    let h = avail.y / prop_sum as f32 * it.proportion as f32 - sp;
                    let w = if it.flags & EXPAND != 0 { avail.x } else { 0.0 };
                    let r = ui.allocate_ui_with_layout(
                        Vec2::new(w, h.max(20.0)),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            render_inner(ui, st, it.widget);
                            ui.min_rect()
                        },
                    );
                    if tracing() {
                        eprintln!("[vbox {}] item {} avail={:?} h={:?} min={:?} cursor_after={:?}", idx, it.widget, avail, h, r.inner, ui.cursor());
                    }
                } else if it.flags & EXPAND != 0 {
                    // wx.EXPAND with proportion 0: full width, natural height.
                    ui.allocate_ui_with_layout(
                        Vec2::new(avail.x, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT).with_cross_justify(true),
                        |ui| render_inner(ui, st, it.widget),
                    );
                } else {
                    render_inner(ui, st, it.widget);
                }
            }
            let _ = n;
        })
    } else {
        Box::new(|ui: &mut Ui| {
            for (idx, it) in items.iter().enumerate() {
                let prop_sum: i64 = items[idx..]
                    .iter()
                    .filter(|x| x.proportion > 0)
                    .map(|x| x.proportion)
                    .sum();
                if it.proportion > 0 && prop_sum > 0 {
                    // Major direction: width shared by proportion. The height
                    // stays natural: in wx a horizontal row's height is the
                    // max natural height of its items -- NOT the whole page
                    // (allocating avail.y here made single-line fields in a
                    // row swallow the entire remaining page). With wx.EXPAND
                    // the item fills the allocated width; main_justify makes
                    // the leaf widget (e.g. the TextEdit) do the same.
                    let avail = ui.available_size();
                    let sp = ui.spacing().item_spacing.x;
                    let w = avail.x / prop_sum as f32 * it.proportion as f32 - sp;
                    ui.allocate_ui_with_layout(
                        Vec2::new(w.max(20.0), 0.0),
                        egui::Layout::left_to_right(egui::Align::Center)
                            .with_main_justify(it.flags & EXPAND != 0),
                        |ui| render_inner(ui, st, it.widget),
                    );
                } else {
                    render_inner(ui, st, it.widget);
                }
            }
        })
    };
    if vertical {
        ui.vertical(wrap);
    } else {
        ui.horizontal(wrap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn it(widget: usize, prop: i64, flags: i64) -> SizerItem {
        SizerItem { widget, proportion: prop, flags, border: 0 }
    }

    #[test]
    fn ide_layout_panes_present() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        let mut ids = Vec::new();
        {
            let mut s = st.borrow_mut();
            // mainSizer (vertical): [outerSplit EXPAND]
            let main_sizer = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![] });
            ids.push(main_sizer);
            // outerSplit = splitHorizontally(topHost, bottomHost, 520) -> vertical=true
            let outer_split = s.add_widget(Kind::Splitter {
                vertical: true, sash: 0.5, first: None, second: None, pending_sash: Some(520.0),
            });
            let main_panel = s.add_widget(Kind::Panel { sizer: Some(main_sizer), dialog: None });
            // topSizer (vertical): [innerSplit EXPAND]
            let top_sizer = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![] });
            let top_host = s.add_widget(Kind::Panel { sizer: Some(top_sizer), dialog: None });
            // innerSplit = splitVertically(leftHost, rightSide, -380) -> vertical=false
            let inner_split = s.add_widget(Kind::Splitter {
                vertical: false, sash: 0.5, first: None, second: None, pending_sash: Some(-380.0),
            });
            // notebook + editor
            let editor = s.add_widget(Kind::MultiText {
                text: String::new(), read_only: false, line_nums: false, tab_width: 4,
                syntax: String::new(), hint: String::new(), on_change: None, binds: vec![],
                sel_start: 0, sel_end: 0, pending_range: None, pending_scroll: false,
                pending_focus: false, wrap: true, undo_stack: Vec::new(),
                redo_stack: Vec::new(), last_edit: 0.0,
                            style_bold: false,
                            style_italic: false,
                            style_underline: false,
                            style_size: 12.0,
                            text_colour: None,
            });
            let editor_sizer = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![it(editor, 1, EXPAND)] });
            let editor_panel = s.add_widget(Kind::Panel { sizer: Some(editor_sizer), dialog: None });
            let nb = s.add_widget(Kind::Tabs {
                titles: vec!["Untitled 1".to_string()],
                pages: vec![editor_panel], cur: 0, on_change: None,
            });
            let nb_sizer = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![it(nb, 1, EXPAND)] });
            let left_host = s.add_widget(Kind::Panel { sizer: Some(nb_sizer), dialog: None });
            // rightSide: label + search + list
            let label_fn = s.add_widget(Kind::Label { text: "Functions".to_string() });
            let search = s.add_widget(Kind::TextField {
                text: String::new(), password: false, hint: String::new(),
                on_change: None, on_enter: None, pending_focus: false,
                            max_len: 0,
                            on_search: None,
                            on_cancel: None,
                            show_cancel: true,
                            show_search: true,
            });
            let fnlist = s.add_widget(Kind::ListBox {
                items: vec!["fn one".to_string(), "fn two".to_string()],
                sel: None, on_select: None, on_activate: None,
            });
            let side_sizer = s.add_widget(Kind::BoxSizer {
                vertical: true,
                items: vec![it(label_fn, 0, 0), it(search, 0, 0), it(fnlist, 1, EXPAND)],
            });
            let right_side = s.add_widget(Kind::Panel { sizer: Some(side_sizer), dialog: None });
            // bottom: output header + read-only output
            let out_label = s.add_widget(Kind::Label { text: "Output".to_string() });
            let follow = s.add_widget(Kind::CheckBox { text: "Follow".to_string(), checked: true, on_change: None });
            let clear = s.add_widget(Kind::Button { text: "Clear".to_string(), on_click: None, close_dialog: None });
            let head_sizer = s.add_widget(Kind::BoxSizer {
                vertical: false, items: vec![it(out_label, 0, 0), it(follow, 0, 0), it(clear, 0, 0)],
            });
            let out_ed = s.add_widget(Kind::MultiText {
                text: String::new(), read_only: true, line_nums: false, tab_width: 4,
                syntax: String::new(), hint: String::new(), on_change: None, binds: vec![],
                sel_start: 0, sel_end: 0, pending_range: None, pending_scroll: false,
                pending_focus: false, wrap: true, undo_stack: Vec::new(),
                redo_stack: Vec::new(), last_edit: 0.0,
                            style_bold: false,
                            style_italic: false,
                            style_underline: false,
                            style_size: 12.0,
                            text_colour: None,
            });
            let out_sizer = s.add_widget(Kind::BoxSizer {
                vertical: true, items: vec![it(head_sizer, 0, 0), it(out_ed, 1, EXPAND)],
            });
            let bottom_host = s.add_widget(Kind::Panel { sizer: Some(out_sizer), dialog: None });

            if let Some(Kind::BoxSizer { items, .. }) = s.get_mut(top_sizer) {
                items.push(it(inner_split, 1, EXPAND));
            }
            if let Some(Kind::BoxSizer { items, .. }) = s.get_mut(main_sizer) {
                items.push(it(outer_split, 1, EXPAND));
            }
            if let Some(Kind::Splitter { first, second, .. }) = s.get_mut(outer_split) {
                *first = Some(top_host);
                *second = Some(bottom_host);
            }
            if let Some(Kind::Splitter { first, second, .. }) = s.get_mut(inner_split) {
                *first = Some(left_host);
                *second = Some(right_side);
            }
            let root = main_panel;
            s.root = Some(root);
            drop(s);
            let ctx = egui::Context::default();
            for pass in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 650.0))),
                    time: Some(pass as f64),
                    ..Default::default()
                };
                let p = pass;
                ctx.run(input, |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if tracing() {
                            eprintln!("== pass {} == available {:?}", p, ui.available_size());
                        }
                        render_inner(ui, &st, root);
                    });
                });
            }
            let s = st.borrow();
            for (i, w) in s.widgets.iter().enumerate() {
                if let Some(Kind::Splitter { sash, .. }) = w {
                    eprintln!("splitter {} final sash {}", i, sash);
                }
            }
        }
    }

    #[test]
    fn editor_gutter_renders_and_fits() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        let long = "x".repeat(200);
        let mut body = String::new();
        for i in 0..60 {
            body.push_str(&format!("line {} {}\n", i, if i == 5 { long.clone() } else { String::new() }));
        }
        let root;
        {
            let mut s = st.borrow_mut();
            let ed = s.add_widget(Kind::MultiText {
                text: body, read_only: false, line_nums: true, tab_width: 4,
                syntax: String::new(), hint: String::new(), on_change: None, binds: vec![],
                sel_start: 0, sel_end: 0, pending_range: None, pending_scroll: false,
                pending_focus: false, wrap: true, undo_stack: Vec::new(),
                redo_stack: Vec::new(), last_edit: 0.0,
                            style_bold: false,
                            style_italic: false,
                            style_underline: false,
                            style_size: 12.0,
                            text_colour: None,
            });
            let sz = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![it(ed, 1, EXPAND)] });
            root = s.add_widget(Kind::Panel { sizer: Some(sz), dialog: None });
            s.root = Some(root);
        }
        let ctx = egui::Context::default();
        for pass in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 650.0))),
                time: Some(pass as f64),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| render_inner(ui, &st, root));
            });
        }
    }

    #[test]
    fn syntax_highlighted_editor_renders() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        let code = "// comment\nfor i in range(10)\n    s = \"x\" + str(i)\n    n = 1.5e3\nend for\n".repeat(20);
        let root;
        {
            let mut s = st.borrow_mut();
            let ed = s.add_widget(Kind::MultiText {
                text: code, read_only: false, line_nums: true, tab_width: 4,
                syntax: "miniscript".into(), hint: String::new(), on_change: None,
                binds: vec![], sel_start: 0, sel_end: 0, pending_range: None,
                pending_scroll: false, pending_focus: false, wrap: true,
                undo_stack: Vec::new(), redo_stack: Vec::new(), last_edit: 0.0,
                            style_bold: false,
                            style_italic: false,
                            style_underline: false,
                            style_size: 12.0,
                            text_colour: None,
            });
            let sz = s.add_widget(Kind::BoxSizer { vertical: true, items: vec![it(ed, 1, EXPAND)] });
            root = s.add_widget(Kind::Panel { sizer: Some(sz), dialog: None });
            s.root = Some(root);
        }
        let ctx = egui::Context::default();
        for pass in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 650.0))),
                time: Some(pass as f64),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| render_inner(ui, &st, root));
            });
        }
    }

    #[test]
    fn full_frame_update_offscreen() {
        let st: SharedState = Rc::new(RefCell::new(GuiState::new()));
        let mut ids: Vec<usize> = Vec::new();
        let root;
        {
            let mut s = st.borrow_mut();
            let label = s.add_widget(Kind::Label { text: "hi".into() });
            let tree = s.add_widget(Kind::Tree {
                children: vec![(String::new(), vec!["root".into()]), ("root".into(), vec!["a".into(), "b".into()])],
                sel: Some("root/a".into()),
                expanded: vec!["root".into()],
                on_select: None,
                on_activate: None,
            });
            let spin = s.add_widget(Kind::Spin { min: 0, max: 10, val: 5, on_change: None });
            let img = s.add_widget(Kind::ImageWidget { path: "missing.png".into(), scale_mode: "fit".into() });
            let link = s.add_widget(Kind::Hyperlink { text: "egui".into(), url: "https://egui.rs".into() });
            let dp = s.add_widget(Kind::DatePicker { y: 2024, m: 6, d: 15, on_change: None });
            let tp = s.add_widget(Kind::TimePicker { h: 12, m: 30, s: 0, on_change: None });
            let cal = s.add_widget(Kind::Calendar { y: 2024, m: 6, day: 15 });
            let cp = s.add_widget(Kind::ColourPicker { rgb: [1, 2, 3] });
            let fp = s.add_widget(Kind::FontPicker { face: "Hack".into(), size: 12.0, bold: false, italic: false });
            let dir = s.add_widget(Kind::DirPicker { path: ".".into() });
            let file = s.add_widget(Kind::FilePicker { path: "f.txt".into(), save: false });
            let html = s.add_widget(Kind::HtmlView { content: "<b>x</b>".into(), markdown: false });
            let md = s.add_widget(Kind::HtmlView { content: "# md".into(), markdown: true });
            let grid = s.add_widget(Kind::GridView {
                rows: 2, cols: 2,
                cells: vec![vec!["1".into(), "2".into()], vec!["3".into(), "4".into()]],
                col_labels: vec!["C0".into(), "C1".into()],
                row_labels: vec![],
                col_widths: vec![], row_heights: vec![],
                editable: true, on_cell_change: None, on_cell_select: None,
            });
            for w in [label, tree, spin, img, link, dp, tp, cal, cp, fp, dir, file, html, md, grid] {
                ids.push(w);
            }
            let sz = s.add_widget(Kind::BoxSizer {
                vertical: false,
                items: ids.iter().map(|&w| it(w, 1, EXPAND)).collect(),
            });
            root = s.add_widget(Kind::Panel { sizer: Some(sz), dialog: None });
            s.root = Some(root);
            s.status = vec!["ready".into()];
            s.status_fields = 1;
            s.menu_bar = Some(Rc::new(RefCell::new(vec![MenuDef {
                title: "File".into(),
                items: Rc::new(RefCell::new(vec![MenuItemDef {
                    label: "Open\tCtrl+O".into(),
                    cb: None,
                    sep: false,
                    accel: Some("Ctrl+O".into()),
                    checked: None,
                    enabled: true,
                    sub: None,
                }])),
            }])));
            let dlg_panel = |s: &mut GuiState, kind: DialogKind| {
                let p = s.add_widget(Kind::Panel {
                    sizer: None,
                    dialog: Some(DialogInfo {
                        title: "dlg".into(),
                        size: (300.0, 200.0),
                        open: true,
                        kind,
                    }),
                });
                s.dialogs.push(p);
                p
            };
            dlg_panel(&mut s, DialogKind::Custom);
            dlg_panel(&mut s, DialogKind::Colour { rgb: [10, 20, 30], cb: None, target: Some(cp) });
            dlg_panel(&mut s, DialogKind::Font { faces: vec!["Hack".into(), "serif".into()], sel: 0, size: 12.0, bold: false, italic: false, cb: None, target: Some(fp) });
            dlg_panel(&mut s, DialogKind::Prompt { prompt: "n?".into(), text: "1".into(), cb: None });
        }
        let mut app = MsApp { st: st.clone(), ptr: SendPtr(std::ptr::null_mut()), center_done: false };
        st.borrow_mut().running = true;
        let ctx = egui::Context::default();
        for pass in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                time: Some(pass as f64),
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                app.do_update(ctx);
            });
        }
        assert!(st.borrow().running);
        assert_eq!(st.borrow().dialogs.len(), 4, "dialogs stay open without user action");
    }
}
