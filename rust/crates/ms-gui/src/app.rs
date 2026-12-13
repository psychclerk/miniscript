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

#[derive(Clone, Copy)]
struct SendPtr(*mut Interp);
unsafe impl Send for SendPtr {}

pub struct MsApp {
    st: SharedState,
    ptr: SendPtr,
}

pub fn run_app(st: SharedState, ptr: *mut Interp) {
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
    let _ = eframe::run_native(
        "MiniScript",
        opts,
        Box::new(move |_cc| Ok(Box::new(MsApp { st, ptr: SendPtr(ptr) }))),
    );
}

impl eframe::App for MsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let st = self.st.clone();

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
            let mut win_open = true;
            Window::new(RichText::new(title).strong())
                .open(&mut win_open)
                .default_size(Vec2::new(size.0, size.1))
                .resizable(true)
                .show(ctx, |ui| {
                    render_inner(ui, &st, id);
                });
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
    fn drain(&mut self) {
        let st = self.st.clone();
        let pending: Vec<(Value, Vec<Value>)> = st.borrow_mut().queue.drain(..).collect();
        for (f, args) in pending {
            let interp = unsafe { &mut *self.ptr.0 };
            match interp.call_value(&f, args) {
                Ok(_) => {}
                Err(Signal::Err(e)) => {
                    interp.write_str(&format!("gui callback error: {}\n", e));
                }
                Err(_) => {}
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
                        for item in &m.items {
                            if item.sep {
                                ui.separator();
                                continue;
                            }
                            let label = item.label.replace('\t', "    ");
                            if ui.button(label).clicked() {
                                ui.close_menu();
                                if let Some(f) = &item.cb {
                                    st.borrow_mut().queue_call(f.clone(), vec![]);
                                }
                            }
                        }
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
                for t in tools {
                    if t.sep {
                        ui.separator();
                        continue;
                    }
                    let btn = egui::Button::new(t.label.clone());
                    let mut resp = ui.add_enabled(t.enabled, btn);
                    if !t.tip.is_empty() {
                        resp = resp.on_hover_text(t.tip.clone());
                    }
                    if resp.clicked() && t.enabled {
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

fn fire_binds(st: &SharedState, binds: &[(String, Value)], ev: &str) {
    for (n, f) in binds {
        if n == ev {
            st.borrow_mut().queue_call(f.clone(), vec![]);
        }
    }
}

// ------------------------------------------------------------- rendering ---

fn render_inner(ui: &mut Ui, st: &SharedState, id: usize) {
    let desc: Option<Desc> = st.borrow_mut().get(id).map(describe);
    if let Some(d) = desc {
        render_desc(ui, st, id, d);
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
        Kind::TextField { text, password, hint, on_change, on_enter } => Desc::TextField {
            text: text.clone(),
            password: *password,
            hint: hint.clone(),
            on_change: on_change.clone(),
            on_enter: on_enter.clone(),
        },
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
    }
}

fn render_desc(ui: &mut Ui, st: &SharedState, id: usize, d: Desc) {
    match d {
        Desc::Panel(sizer) => {
            if let Some(sz) = sizer {
                render_inner(ui, st, sz);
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
            ui.label(text);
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
        Desc::TextField { text, password, hint, on_change, on_enter } => {
            let mut t = text;
            let edit = egui::TextEdit::singleline(&mut t)
                .password(password)
                .hint_text(hint);
            let resp = ui.add(edit);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if resp.changed() || enter {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::TextField { text, .. } => *text = t.clone(),
                    _ => {}
                });
            }
            if resp.changed() {
                if let Some(f) = on_change {
                    st.borrow_mut().queue_call(f, vec![Value::str(t.clone())]);
                }
            }
            if enter {
                if let Some(f) = on_enter {
                    st.borrow_mut().queue_call(f, vec![]);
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
        } => {
            let mut t = text.clone();
            let avail_w = ui.available_width();
            ScrollArea::vertical()
                .id_salt(("mstext_area", id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Fill the pane vertically like a wx code editor instead
                    // of collapsing to the height of the content.
                    let avail_h = ui.available_height().max(80.0);
                    let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
                    let rows = (avail_h / row_h).ceil().max(4.0) as usize;
                    let edit = egui::TextEdit::multiline(&mut t)
                        .code_editor()
                        .hint_text(hint)
                        .desired_width(avail_w)
                        .desired_rows(rows);
                    let out = edit.show(ui);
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
                    st.borrow_mut().get_mut(id).map(|k| match k {
                        Kind::MultiText {
                            text,
                            sel_start,
                            sel_end,
                            pending_range,
                            pending_scroll,
                            pending_focus,
                            read_only,
                            ..
                        } => {
                            if !*read_only {
                                *text = t.clone();
                            }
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
                            st.borrow_mut().queue_call(f, vec![Value::str(t.clone())]);
                        }
                    }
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
                    st.borrow_mut().queue_call(f, vec![Value::num(c as i64 as f64)]);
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
                    st.borrow_mut().queue_call(f, vec![Value::num(v)]);
                }
            }
        }
        Desc::Gauge(max, val) => {
            let frac = if max > 0.0 { (val / max).clamp(0.0, 1.0) as f32 } else { 0.0 };
            ui.add(egui::ProgressBar::new(frac).show_percentage());
        }
        Desc::ListBox(items, sel) => {
            ScrollArea::vertical().show(ui, |ui| {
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
                            st.borrow_mut().queue_call(f, vec![Value::num(i as f64)]);
                        }
                    }
                }
            });
        }
        Desc::ListCtrl(cols, rows, sel) => {
            ScrollArea::both().show(ui, |ui| {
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
                                        st.borrow_mut().queue_call(f, vec![Value::num(r as f64)]);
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
                                st.borrow_mut().queue_call(f, vec![Value::num(i as f64)]);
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
                            st.borrow_mut().queue_call(f, vec![Value::num(i as f64)]);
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
            let mut new_sash = sash;
            if let Some(f) = first {
                ui.allocate_ui(first_size, |ui| render_inner(ui, st, f));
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
                    new_sash = (sash + d / total).clamp(0.05, 0.95);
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
            }
            if let Some(s) = second {
                ui.allocate_ui(second_size, |ui| render_inner(ui, st, s));
            }
            if (new_sash - sash).abs() > f32::EPSILON {
                st.borrow_mut().get_mut(id).map(|k| match k {
                    Kind::Splitter { sash, .. } => *sash = new_sash,
                    _ => {}
                });
            }
        }
        Desc::ToolBar => {}
    }
}

fn render_box(ui: &mut Ui, st: &SharedState, vertical: bool, items: Vec<SizerItem>) {
    let n = items.len();
    let wrap: Box<dyn FnOnce(&mut Ui)> = if vertical {
        Box::new(|ui: &mut Ui| {
            for (idx, it) in items.iter().enumerate() {
                let prop_sum: i64 = items[idx..]
                    .iter()
                    .filter(|x| x.flags & EXPAND != 0 && x.proportion > 0)
                    .map(|x| x.proportion)
                    .sum();
                if it.flags & EXPAND != 0 && it.proportion > 0 && prop_sum > 0 {
                    let avail = ui.available_size();
                    let sp = ui.spacing().item_spacing.y;
                    let h = avail.y / prop_sum as f32 * it.proportion as f32 - sp;
                    ui.allocate_ui(Vec2::new(avail.x, h.max(20.0)), |ui| {
                        render_inner(ui, st, it.widget)
                    });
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
                    .filter(|x| x.flags & EXPAND != 0 && x.proportion > 0)
                    .map(|x| x.proportion)
                    .sum();
                if it.flags & EXPAND != 0 && it.proportion > 0 && prop_sum > 0 {
                    let avail = ui.available_size();
                    let sp = ui.spacing().item_spacing.x;
                    let w = avail.x / prop_sum as f32 * it.proportion as f32 - sp;
                    ui.allocate_ui(Vec2::new(w.max(20.0), avail.y), |ui| {
                        render_inner(ui, st, it.widget)
                    });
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
