"""Tests for demogui.txt (the gui widget showcase).

Two tiers:

1.  Mock tier (default, no display needed): loads the real demogui.txt under
    the real interpreter with a mock ``gui`` module, drives EVERY registered
    event handler, and statically checks the demo against gui.py.

2.  Real-wx tier (``python tests_demogui.py --real-wx``, or automatically
    as a subprocess when wxPython is installed): runs the actual wx GUI,
    simulates clicks and widget events on every tab, audits the layout of
    every page for overlapping widgets, and prints a PASS/FAIL report.

Run: python3 tests_demogui.py [--real-wx]
"""
import os
import re
import sys

sys.path.insert(0, ".")
from miniscript import Interpreter, NULL, to_python

with open("demogui.txt") as _f:
    DEMO = _f.read()

FAILS = []

# --- mock gui module -------------------------------------------------------

RECORD = []


class MockWidget:
    """Permissive widget stand-in: records every method call."""

    def __init__(self, kind="widget"):
        object.__setattr__(self, "_kind", kind)

    def __getattr__(self, name):
        kind = object.__getattribute__(self, "_kind")

        def method(*args):
            RECORD.append((kind, name, args))
            b = BEHAVIORS.get((kind, name))
            if b is None:
                b = BEHAVIORS.get(name)
            if b is not None:
                return b(args)
            return None

        return method


GUI = None  # set in make_interp()

BEHAVIORS = {
    "getPageCount": lambda a: 8,
    "getRowCount": lambda a: 3,
    "getSelectedRow": lambda a: 0,
    "getValue": lambda a: "",
    "getSelection": lambda a: 0,
    ("treeCtrl", "getSelection"): lambda a: "Fruits",
    ("datePicker", "getValue"): lambda a: {"year": 2025, "month": 6, "day": 15},
    ("timePicker", "getValue"): lambda a: {"hour": 13, "minute": 45, "second": 0},
    ("calendar", "getDate"): lambda a: {"year": 2025, "month": 6, "day": 15},
    ("colourPicker", "getColour"): lambda a: {"r": 70, "g": 130, "b": 180},
    ("fontPicker", "getSelectedFont"): lambda a: {"face": "Arial", "pointSize": 10},
    ("dirPicker", "getPath"): lambda a: "C:/tmp",
    ("filePicker", "getPath"): lambda a: "C:/tmp/x.txt",
}

_WIDGET_FACTORIES = (
    "app", "frame", "panel", "scrolledWindow", "splitter", "boxSizer",
    "gridSizer", "flexGridSizer", "notebook", "tabs", "label", "staticLine",
    "button", "toggleButton", "textField", "multilineText", "richText",
    "searchCtrl", "listBox", "listCtrl", "treeCtrl", "choice", "comboBox",
    "checkBox", "radioButton", "slider", "spinCtrl", "gauge", "progressBar",
    "image", "bitmap", "htmlWindow", "hyperlink", "calendar", "datePicker",
    "colourPicker", "fontPicker", "dirPicker", "filePicker", "webView",
    "timePicker", "scintillaEditor", "grid", "spreadsheet", "markdownView",
    "menuBar", "menu", "toolBar", "statusBar", "dialog",
)


class MockGui:
    EXPAND = 1
    ALL = 2
    LEFT = 4
    RIGHT = 8
    TOP = 16
    BOTTOM = 32
    ALIGN_CENTER = 64
    ALIGN_CENTER_VERTICAL = 128
    ALIGN_CENTER_HORIZONTAL = 256
    PAD_S = 4
    PAD_M = 8
    PAD_L = 16
    # Sizer proportions (named constants, same in both engines).
    NONE = 0
    STRETCH = 1
    GAP = 12

    def __init__(self):
        self.calls = []
        self.choice_result = None
        self.confirm_result = None

    def _widget(self, name, args):
        self.calls.append((name, args))
        return MockWidget(name)

    def __getattr__(self, name):
        if name in _WIDGET_FACTORIES:
            return lambda *a: self._widget(name, a)
        raise AttributeError("mock gui has no attribute %r" % name)

    def choiceBox(self, *a):
        self.calls.append(("choiceBox", a))
        return self.choice_result

    def confirmBox(self, *a):
        self.calls.append(("confirmBox", a))
        return self.confirm_result

    def messageBox(self, *a):
        self.calls.append(("messageBox", a))
        return None

    def errorBox(self, *a):
        self.calls.append(("errorBox", a))
        return None

    def inputBox(self, *a):
        self.calls.append(("inputBox", a))
        return ""

    def colourDialog(self, *a):
        self.calls.append(("colourDialog", a))
        return None

    def fontDialog(self, *a):
        self.calls.append(("fontDialog", a))
        return None

    def fileOpen(self, *a):
        self.calls.append(("fileOpen", a))
        return ""

    def fileSave(self, *a):
        self.calls.append(("fileSave", a))
        return ""

    def dirOpen(self, *a):
        self.calls.append(("dirOpen", a))
        return ""


# --- harness ---------------------------------------------------------------

def make_interp():
    global GUI, RECORD
    RECORD = []
    GUI = MockGui()
    sys.modules["gui"] = GUI
    interp = Interpreter(output=lambda s: None)
    interp.run(DEMO, filename="demogui.txt")
    return interp


def run_ms(interp, src):
    interp.run(src, filename="<test>")


def glob(interp, name):
    return to_python(interp.global_frame.vars.get(name, NULL))


def status_messages(interp):
    msgs = []
    for kind, name, args in RECORD:
        if kind == "statusBar" and name == "setText":
            msgs.append((args[0], args[1] if len(args) > 1 else 0))
    return [m for m, f in msgs if f == 1]


def calls_named(name):
    return [c for c in GUI.calls if c[0] == name]


def check(name, fn):
    try:
        fn()
        print("PASS", name)
    except AssertionError as e:
        print("FAIL", name, "-", e)
        FAILS.append(name)
    except Exception as e:
        import traceback
        print("ERROR", name, "-", repr(e))
        traceback.print_exc()
        FAILS.append(name)


def eq(a, b):
    assert a == b, "%r != %r" % (a, b)


# --- tests -----------------------------------------------------------------

def t_loads_and_builds_ui():
    interp = make_interp()
    eq([c[0] for c in calls_named("frame")], ["frame"])
    eq([c[0] for c in calls_named("notebook")], ["notebook"])
    assert len(calls_named("panel")) >= 10
    eq([c[0] for c in calls_named("menuBar")], ["menuBar"])
    eq([c[0] for c in calls_named("toolBar")], ["toolBar"])
    eq([c[0] for c in calls_named("statusBar")], ["statusBar"])
    adds = [c for c in RECORD if c[0] == "notebook" and c[1] == "addPage"]
    eq(len(adds), 10)


def t_all_widgets_used():
    used = set(kind for kind, args in GUI.calls)
    for w in ("label", "staticLine", "button", "toggleButton", "checkBox",
              "radioButton", "hyperlink", "textField", "searchCtrl",
              "multilineText", "richText", "choice", "comboBox", "listBox",
              "slider", "spinCtrl", "gauge", "progressBar", "listCtrl",
              "treeCtrl", "datePicker", "timePicker", "calendar",
              "colourPicker", "fontPicker", "dirPicker", "filePicker",
              "htmlWindow", "markdownView", "scintillaEditor",
              "scrolledWindow", "grid", "splitter"):
        assert w in used, "widget never constructed: %s" % w


def t_only_portable_gui_calls():
    """Every gui.X referenced must exist in BOTH engines' public surface."""
    allowed = set("""app frame panel scrolledWindow splitter boxSizer
        gridSizer flexGridSizer notebook tabs label staticLine button
        toggleButton textField multilineText richText searchCtrl listBox
        listCtrl treeCtrl choice comboBox checkBox radioButton slider
        spinCtrl gauge progressBar image bitmap htmlWindow hyperlink
        calendar datePicker colourPicker fontPicker dirPicker filePicker
        menuBar menu toolBar statusBar dialog messageBox errorBox confirmBox
        choiceBox inputBox fileOpen fileSave dirOpen colourDialog fontDialog
        webView timePicker scintillaEditor grid spreadsheet markdownView
        setClipboard getClipboard dpiInfo EXPAND ALL LEFT RIGHT TOP BOTTOM
        ALIGN_CENTER ALIGN_CENTER_VERTICAL ALIGN_CENTER_HORIZONTAL
        NONE STRETCH PAD_S PAD_M PAD_L GAP""".split())
    for m in re.findall(r"(?<![a-zA-Z_.])gui\.([a-zA-Z_]+)", DEMO):
        assert m in allowed, "gui.%s not in the common gui API" % m


def t_menus_and_toolbar_wired():
    interp = make_interp()
    items = [c for c in RECORD if c[0] == "menuBar" and c[1] == "addItem"]
    eq(len(items), 11)
    tools = [c for c in RECORD if c[0] == "toolBar" and c[1] == "addTool"]
    eq(len(tools), 7)


def t_accelerators_declared():
    for combo in ("Ctrl+Q", "Ctrl+M", "Ctrl+I", "Ctrl+O", "Ctrl+Shift+C", "Ctrl+Shift+F"):
        assert combo in DEMO, "missing accelerator %s" % combo


def t_pages_have_sizers():
    """Every notebook page panel and every row panel got a sizer."""
    interp = make_interp()
    panel_sizers = [c for c in RECORD if c[0] == "panel" and c[1] == "setSizer"]
    assert len(panel_sizers) >= 24, "panel setSizer calls: %d" % len(panel_sizers)
    sizer_sets = [c for c in RECORD if c[1] == "setSizer"]
    assert len(sizer_sets) >= 25, "setSizer calls: %d" % len(sizer_sets)
    for kind, name, args in RECORD:
        if name == "add" and kind.endswith("Sizer"):
            assert args, "empty sizer.add()"


def t_every_handler_runs():
    """Drive EVERY registered event handler once; none may raise.

    Regression: the parser used to fuse two consecutive call statements in
    a function literal passed as a call argument into call-of-a-call, so
    handlers like the slider's (g1.setValue(...) then say(...)) crashed
    with E_NULL 'calling null' when fired.
    """
    interp = make_interp()
    handlers = [(kind, name, args[0]) for kind, name, args in RECORD
                if args and callable(args[0])]
    assert len(handlers) >= 30, "handlers registered: %d" % len(handlers)
    for kind, name, fn in handlers:
        try:
            fn()
        except Exception as e:
            raise AssertionError("%s.%s handler raised: %r" % (kind, name, e))
    msgs = status_messages(interp)
    assert msgs, "no status-bar updates from any handler"
    assert "button clicked!" in msgs, msgs


def t_confirm_dialog_handler():
    interp = make_interp()
    GUI.confirm_result = 1
    run_ms(interp, "dlgConfirm()")
    assert status_messages(interp)[-1] == "confirmBox: Yes", status_messages(interp)[-3:]
    GUI.confirm_result = 0
    run_ms(interp, "dlgConfirm()")
    assert status_messages(interp)[-1] == "confirmBox: No"


def t_choice_dialog_handler():
    interp = make_interp()
    for r, expect in ((0, "choiceBox: Save"), (1, "choiceBox: Continue without saving"), (2, "choiceBox: Cancel")):
        GUI.choice_result = r
        run_ms(interp, "dlgChoice()")
        assert status_messages(interp)[-1] == expect, (r, status_messages(interp)[-3:])


def t_input_callback():
    interp = make_interp()
    run_ms(interp, "dlgInput()")
    calls = calls_named("inputBox")
    eq(len(calls), 1)
    cb = calls[0][1][2]
    assert callable(cb), "inputBox callback not passed through"
    cb("Tester")
    assert status_messages(interp)[-1] == "inputBox: hello, Tester!"
    cb(None)
    assert status_messages(interp)[-1] == "inputBox: cancelled"


def t_colour_font_dialog_callbacks():
    interp = make_interp()
    run_ms(interp, "dlgColour()")
    cd = calls_named("colourDialog")
    eq(len(cd), 1)
    assert len(cd[0][1]) == 2, "colourDialog must be called with (initial, cb)"
    assert callable(cd[0][1][1])
    run_ms(interp, "dlgFont()")
    fd = calls_named("fontDialog")
    eq(len(fd), 1)
    assert callable(fd[0][1][1]), "fontDialog callback not passed"


def t_widget_methods_exist():
    """Every X.y(...) widget call in the demo must exist in gui.py.

    The demo targets both engines, so its method names are part of the
    portable GUI API. This static check needs no wx display.
    """
    import ast
    tree = ast.parse(open("gui.py").read())
    known = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.ClassDef):
            for item in node.body:
                if isinstance(item, ast.FunctionDef):
                    known.add(item.name)
        elif isinstance(node, ast.FunctionDef):
            known.add(node.name)
    for recv, meth in re.findall(r"\b([a-zA-Z_]\w*)\.([a-zA-Z_]\w*)\s*\(", DEMO):
        assert meth in known, "%s.%s not implemented in gui.py" % (recv, meth)


def t_quit_handler_closes():
    interp = make_interp()
    run_ms(interp, "quitDemo()")
    closes = [c for c in RECORD if c[0] == "frame" and c[1] == "close"]
    eq(len(closes), 1)



# ===========================================================================
# real-wx tier
# ===========================================================================
#
# Runs the actual wx GUI from demogui.txt, drives real widget events
# (clicks, text changes, selections), audits every tab's layout for
# overlapping sibling widgets, then reports PASS/FAIL per check.
# Modal dialogs (messageBox, file dialogs, ...) are wiring-checked but not
# executed, since they would block on user input.

def _real_wx_suite():
    try:
        import wx
    except ImportError as e:
        print("[SKIP] real-wx: wxPython not installed (%s)" % e)
        return 0
    try:
        app_probe = wx.App(False)
    except Exception as e:
        print("[SKIP] real-wx: no usable display (%s)" % e)
        return 0

    import gui as gui_mod

    results = []

    def report(status, name, detail=""):
        results.append((status, name, detail))
        print("[%s] %s%s" % (status, name, (" -- " + detail) if detail else ""))

    def unwrap(v):
        return getattr(v, "raw", v)

    interp = Interpreter(output=lambda s: None)

    def driver():
        app = wx.GetApp()
        try:
            g = interp.global_frame.vars
            for k in ("app", "f", "nb", "sb"):
                if k not in g:
                    report("FAIL", "demo-built", "global %r missing" % k)
                    return
            f = unwrap(g["f"])._wx
            nb = unwrap(g["nb"])._wx
            sb = f.GetStatusBar()
            f.Show(True)

            def status():
                return sb.GetStatusText(1)

            def expect(name, want):
                got = status()
                if got == want:
                    report("PASS", name)
                else:
                    report("FAIL", name, "status %r != %r" % (got, want))

            def startswith(name, prefix):
                got = status()
                if got.startswith(prefix):
                    report("PASS", name)
                else:
                    report("FAIL", name, "status %r !~ %r" % (got, prefix))

            def truthy(name, cond, detail=""):
                report("PASS" if cond else "FAIL", name, detail)

            def page(i):
                return nb.GetPage(i)

            def visit(i):
                nb.SetSelection(i)
                app.Yield()
                app.Yield()

            def find_all(w, cls):
                out = []

                def walk(x):
                    if isinstance(x, cls):
                        out.append(x)
                    for c in x.GetChildren():
                        walk(c)

                walk(w)
                return out

            def one(items, what):
                if not items:
                    report("FAIL", what, "widget not found")
                    return None
                return items[0]

            def fire(w, type_id):
                evt = wx.CommandEvent(type_id, w.GetId())
                evt.SetEventObject(w)
                w.ProcessEvent(evt)

            def click(w):
                fire(w, wx.EVT_BUTTON.typeId)

            def _label_of(w):
                for getter in ("GetLabelText", "GetLabel"):
                    try:
                        return getattr(w, getter)() or ""
                    except Exception:
                        continue
                return ""

            def audit(i):
                pg = page(i)
                bad = []

                def walk(w):
                    kids = list(w.GetChildren())
                    rects = [(k, k.GetRect()) for k in kids
                             if k.GetRect().width > 1 and k.GetRect().height > 1]
                    for a in range(len(rects)):
                        for b in range(a + 1, len(rects)):
                            wa, ra = rects[a]
                            wb, rb = rects[b]
                            inter = ra.Intersect(rb)
                            if inter.width > 2 and inter.height > 2:
                                bad.append("%s(%s) overlaps %s(%s)" % (
                                    type(wa).__name__,
                                    _label_of(wa)[:20],
                                    type(wb).__name__,
                                    _label_of(wb)[:20]))
                    for k in kids:
                        walk(k)

                walk(pg)
                if bad:
                    report("FAIL", "layout-page%d" % i, "; ".join(bad[:3]))
                else:
                    report("PASS", "layout-page%d" % i)
                # Width audit: every child added with wx.EXPAND must span (most of) the
                # page width; items without wx.EXPAND keep their natural width
                # (left-aligned) by wx design. A narrow EXPAND child means the
                # page sizer never re-ran at the page's real size (the classic
                # hidden-notebook-page stale-layout bug).
                pgw = pg.GetClientRect().width
                vsz = pg.GetSizer()
                narrow = []
                for k in pg.GetChildren():
                    kw = k.GetRect().width
                    if kw > 1 and pgw > 20:
                        # Recursive lookup: demogui pages nest row *panels*
                        # with their own sizers inside the page sizer, so a
                        # page child often lives in a nested sizer. Without
                        # recursive=True GetItem() returns None for those and
                        # every natural-width gui.ALL label would be treated
                        # as an (missing) EXPAND item and flagged.
                        it = vsz.GetItem(k, True) if vsz is not None else None
                        if it is not None and not (it.GetFlag() & wx.EXPAND):
                            continue
                        if kw < pgw * 0.6:
                            narrow.append("%s(%s) width %d of %d" % (type(k).__name__, _label_of(k)[:20], kw, pgw))
                if narrow:
                    report("FAIL", "width-page%d" % i, "; ".join(narrow[:3]))
                else:
                    report("PASS", "width-page%d" % i)

            # ---- 1. Basic
            visit(0)
            audit(0)
            btns = find_all(page(0), wx.Button)
            hello = one([x for x in btns if x.GetLabelText() == "Say hello"],
                        "basic-say-hello-button")
            if hello:
                click(hello)
                expect("click-say-hello", "button clicked!")
            read = one([x for x in btns if x.GetLabelText() == "Read control values"],
                       "basic-read-values-button")
            if read:
                click(read)
                expect("click-read-values", "toggle: off, check: 1, radio: A")

            # ---- 2. Text
            visit(1)
            audit(1)
            txts = find_all(page(1), wx.TextCtrl)
            name = one([x for x in txts if not x.IsMultiLine()], "text-field")
            if name:
                name.SetValue("Bob")
                fire(name, wx.EVT_TEXT.typeId)
                expect("text-change", "textField: Bob")
                fire(name, wx.EVT_TEXT_ENTER.typeId)
                expect("text-enter", "textField Enter: Bob")
            multi = one([x for x in txts if x.IsMultiLine()], "multiline")
            if multi:
                fire(multi, wx.EVT_TEXT.typeId)
                expect("multiline-change",
                       "multiline changed, length %d" % len(multi.GetValue()))
            sc = one(find_all(page(1), wx.SearchCtrl), "search-ctrl")
            if sc:
                sc.SetValue("q")
                fire(sc, wx.EVT_TEXT.typeId)
                expect("search-change", "search: q")

            # ---- 3. Choices
            visit(2)
            audit(2)
            ch = one(find_all(page(2), wx.Choice), "choice")
            if ch:
                ch.SetSelection(1)
                fire(ch, wx.EVT_CHOICE.typeId)
                expect("choice-select", "choice: 1")
            combo = one(find_all(page(2), wx.ComboBox), "combo-box")
            if combo:
                combo.SetSelection(2)
                fire(combo, wx.EVT_COMBOBOX.typeId)
                expect("combo-select", "comboBox: 2")
            lb = one(find_all(page(2), wx.ListBox), "list-box")
            if lb:
                lb.SetSelection(3)
                fire(lb, wx.EVT_LISTBOX.typeId)
                expect("listbox-select", "listBox selected index 3")
                fire(lb, wx.EVT_LISTBOX_DCLICK.typeId)
                expect("listbox-dclick", "listBox double-clicked index 3")

            # ---- 4. Sliders
            visit(3)
            audit(3)
            sld = one(find_all(page(3), wx.Slider), "slider")
            if sld:
                sld.SetValue(66)
                fire(sld, wx.EVT_SLIDER.typeId)
                expect("slider-change", "slider: 66")
                gauges = find_all(page(3), wx.Gauge)
                truthy("slider-drives-gauge",
                       any(g.GetValue() == 66 for g in gauges),
                       "gauge values: %s" % [g.GetValue() for g in gauges])
            spin = one(find_all(page(3), wx.SpinCtrl), "spin-ctrl")
            if spin:
                spin.SetValue(44)
                sevt = wx.SpinEvent(wx.EVT_SPINCTRL.typeId, spin.GetId())
                sevt.SetEventObject(spin)
                spin.ProcessEvent(sevt)
                expect("spin-change", "spin: 44")
            pulse = one([x for x in find_all(page(3), wx.Button)
                         if x.GetLabelText() == "Pulse bar"], "pulse-button")
            if pulse:
                click(pulse)
                expect("click-pulse", "progressBar pulsing")

            # ---- 5. Lists
            visit(4)
            audit(4)
            lc = one(find_all(page(4), wx.ListCtrl), "list-ctrl")
            if lc:
                lc.Select(0)
                lc.Focus(0)
                le = wx.ListEvent(wx.EVT_LIST_ITEM_SELECTED.typeId, lc.GetId())
                le.SetIndex(0)
                lc.ProcessEvent(le)
                expect("list-select", "listCtrl row 0")
            addrow = one([x for x in find_all(page(4), wx.Button)
                          if x.GetLabelText() == "Add row"], "add-row-button")
            if addrow:
                click(addrow)
                expect("click-add-row", "listCtrl now has 4 rows")
            edit = one([x for x in find_all(page(4), wx.Button)
                        if x.GetLabelText() == "Edit cell 0,0"], "edit-cell-button")
            if edit and lc:
                click(edit)
                expect("click-edit-cell", "cell (0,0) set")
                truthy("edit-cell-value",
                       lc.GetItemText(0, 0) == "MiniScript!",
                       "cell(0,0)=%r" % lc.GetItemText(0, 0))
            tr = one(find_all(page(4), wx.TreeCtrl), "tree-ctrl")
            if tr:
                item = tr.GetFirstChild(tr.GetRootItem())[0]
                if item.IsOk():
                    grandchild = tr.GetFirstChild(item)[0]
                    target = grandchild if grandchild.IsOk() else item
                    tr.SelectItem(target)
                    tevt = None
                    for ctor in (lambda: wx.TreeEvent(wx.EVT_TREE_SEL_CHANGED.typeId, tr, target),
                                 lambda: wx.TreeEvent(wx.EVT_TREE_SEL_CHANGED.typeId, tr),
                                 lambda: wx.TreeEvent(wx.EVT_TREE_SEL_CHANGED.typeId, tr.GetId())):
                        try:
                            tevt = ctor()
                            break
                        except TypeError:
                            continue
                    if tevt is not None:
                        tr.ProcessEvent(tevt)
                    expect("tree-select", "tree: Fruits/Apple")
                else:
                    report("FAIL", "tree-select", "no root child")

            # ---- 6. Dates
            visit(5)
            audit(5)
            showd = one([x for x in find_all(page(5), wx.Button)
                         if x.GetLabelText() == "Show values"], "show-dates-button")
            if showd:
                click(showd)
                expect("click-show-dates",
                       "date 2025-6-15, time 13:45:0, calendar 2025-6-15")

            # ---- 7. Pickers
            visit(6)
            audit(6)
            showp = one([x for x in find_all(page(6), wx.Button)
                         if x.GetLabelText() == "Show picker values"],
                        "show-pickers-button")
            if showp:
                click(showp)
                startswith("click-show-pickers", "colour rgb(70,130,180), font ")

            # ---- 8. Views
            visit(7)
            audit(7)
            spl = one(find_all(page(7), wx.SplitterWindow), "splitter")
            if spl:
                truthy("splitter-split", spl.IsSplit())

            # ---- 9. Scroll
            visit(8)
            audit(8)
            gbtns = find_all(page(8), wx.Button)
            truthy("scroll-grid-buttons", len(gbtns) == 12,
                   "found %d" % len(gbtns))
            if gbtns:
                click(gbtns[0])
                expect("click-grid-button", "grid button clicked")

            # ---- 10. Spreadsheet
            visit(9)
            audit(9)

            # ---- chrome
            mb = f.GetMenuBar()
            truthy("menu-count", mb is not None and mb.GetMenuCount() == 2)
            tb = f.GetToolBar()
            truthy("toolbar-tools", tb is not None and tb.GetToolsCount() >= 7,
                   "tools: %s" % (tb.GetToolsCount() if tb else None))
            if mb is not None:
                quit_id = mb.FindMenuItem("File", "Quit")
                truthy("menu-quit-found", quit_id != -1)
                if quit_id != -1:
                    report("PASS", "click-quit", "closing via File > Quit")
                    evt = wx.CommandEvent(wx.EVT_MENU.typeId, quit_id)
                    f.ProcessEvent(evt)
        except Exception as e:
            import traceback
            report("FAIL", "driver-exception", repr(e))
            traceback.print_exc()
        finally:
            wx.CallLater(2000, wx.GetApp().ExitMainLoop)

    orig_run = gui_mod.MSApp.run

    def run_with_driver(self):
        wx.CallLater(600, driver)
        wx.CallLater(60000, wx.GetApp().ExitMainLoop)
        orig_run(self)

    gui_mod.MSApp.run = run_with_driver
    try:
        interp.run(DEMO, filename="demogui.txt")
    except Exception as e:
        report("FAIL", "demo-run", repr(e))

    passed = sum(1 for s, _, _ in results if s == "PASS")
    failed = [(n, d) for s, n, d in results if s == "FAIL"]
    print("\n=== real-wx report: %d passed, %d failed ===" % (passed, len(failed)))
    for n, d in failed:
        print("  FAIL %s -- %s" % (n, d))
    return 1 if failed else 0


if "--real-wx" in sys.argv:
    # The real suite must import the REAL gui.py: run before the mock tier
    # executes (its make_interp() poisons sys.modules["gui"] with the mock)
    # and evict any cached module first.
    sys.modules.pop("gui", None)
    sys.exit(_real_wx_suite())

check("loads-and-builds-ui", t_loads_and_builds_ui)
check("all-widgets-used", t_all_widgets_used)
check("only-portable-gui-calls", t_only_portable_gui_calls)
check("menus-and-toolbar-wired", t_menus_and_toolbar_wired)
check("accelerators", t_accelerators_declared)
check("pages-have-sizers", t_pages_have_sizers)
check("every-handler-runs", t_every_handler_runs)
check("confirm-handler", t_confirm_dialog_handler)
check("choice-handler", t_choice_dialog_handler)
check("input-callback", t_input_callback)
check("colour-font-callbacks", t_colour_font_dialog_callbacks)
check("widget-methods-exist", t_widget_methods_exist)
check("quit-handler", t_quit_handler_closes)

if FAILS:
    print("\n%d FAILED: %s" % (len(FAILS), ", ".join(FAILS)))
    sys.exit(1)

print("\n--- real-wx interactive suite (opens a window briefly) ---")
try:
    import subprocess
    p = subprocess.run(
        [sys.executable, os.path.abspath(__file__), "--real-wx"],
        capture_output=True, text=True, timeout=240)
    out = ((p.stdout or "") + (p.stderr or "")).strip()
    print(out if out else "(no output)")
    if p.returncode != 0 and "[SKIP]" not in out:
        FAILS.append("real-wx-suite")
except subprocess.TimeoutExpired:
    print("FAIL real-wx-suite -- timed out after 240s")
    FAILS.append("real-wx-suite")
except Exception as e:
    print("SKIP real-wx-suite (%s)" % e)

if FAILS:
    print("\n%d FAILED: %s" % (len(FAILS), ", ".join(FAILS)))
    sys.exit(1)
print("\nAll demogui tests passed.")
