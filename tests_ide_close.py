"""Regression tests for the IDE close guard and accelerators in ide.txt.

Loads the real ide.txt under the real interpreter with a mock ``gui``
module injected into sys.modules, then drives the close paths.

Run: python3 tests_ide_close.py
"""
import os
import sys
import tempfile

sys.path.insert(0, ".")
from miniscript import Interpreter, NULL, to_python

with open("ide.txt") as _f:
    IDE = _f.read()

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
            b = BEHAVIORS.get(name)
            if b is not None:
                return b(args)
            return None

        return method


GUI = None  # set in make_interp()

BEHAVIORS = {
    "getSelection": lambda a: 0,
    "getValue": lambda a: "",
    "getText": lambda a: "",
    "getInsertionPoint": lambda a: 0,
    "getRange": lambda a: "",
    "getPageCount": lambda a: 1,
    "getPageTitle": lambda a: "Untitled 1",
    "onClose": lambda a: GUI.close_handlers.append(a[0] if a else None),
    "onIdle": lambda a: GUI.idle_handlers.append(a[0] if a else None),
    "setIdle": lambda a: GUI.idle_handlers.append(a[0] if a else None),
}

_WIDGET_FACTORIES = (
    "app", "frame", "panel", "scrolledWindow", "splitter", "boxSizer",
    "gridSizer", "flexGridSizer", "notebook", "tabs", "label", "staticLine",
    "button", "toggleButton", "textField", "multilineText", "richText",
    "searchCtrl", "listBox", "listCtrl", "treeCtrl", "choice", "comboBox",
    "checkBox", "radioButton", "slider", "spinCtrl", "gauge", "progressBar",
    "image", "htmlWindow", "hyperlink", "calendar", "datePicker",
    "colourPicker", "fontPicker", "dirPicker", "filePicker", "webView",
    "timePicker", "scintillaEditor", "grid", "spreadsheet", "markdownView",
    "menuBar", "menu", "toolBar", "statusBar", "dialog",
)


class MockGui:
    EXPAND = 1
    ALL = 2
    # Sizer proportions (named constants, same in both engines).
    NONE = 0
    STRETCH = 1
    GAP = 12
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

    def __init__(self):
        self.calls = []
        self.close_handlers = []
        self.idle_handlers = []
        self.choice_result = None
        self.confirm_result = None
        self.file_save_result = ""
        self.file_open_result = ""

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
        return None

    def inputBox(self, *a):
        return ""

    def fileSave(self, *a):
        self.calls.append(("fileSave", a))
        return self.file_save_result

    def fileOpen(self, *a):
        self.calls.append(("fileOpen", a))
        return self.file_open_result

    def dirOpen(self, *a):
        return ""

    def setClipboard(self, *a):
        return None

    def getClipboard(self):
        return ""


# --- harness ---------------------------------------------------------------

def make_interp():
    global GUI, RECORD
    RECORD = []
    GUI = MockGui()
    sys.modules["gui"] = GUI
    interp = Interpreter(output=lambda s: None)
    interp.run(IDE, filename="ide.txt")
    return interp


def run_ms(interp, src):
    interp.run(src, filename="<test>")


def glob(interp, name):
    return to_python(interp.global_frame.vars.get(name, NULL))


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

def t_onclose_registered():
    interp = make_interp()
    eq(len(GUI.close_handlers), 1)
    eq(GUI.close_handlers[0] is None, False)


def t_appclose_clean_closes_without_dialog():
    interp = make_interp()
    run_ms(interp, "__v = appClose()")
    eq(glob(interp, "__v"), 0)
    eq(len(calls_named("choiceBox")), 0)


def t_appclose_cancel_vetoes():
    interp = make_interp()
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 2
    run_ms(interp, "__v = appClose()")
    eq(glob(interp, "__v"), 1)
    run_ms(interp, "__m = tabs[0].modified")
    eq(glob(interp, "__m"), 1)


def t_appclose_continue_closes():
    interp = make_interp()
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 1
    run_ms(interp, "__v = appClose()")
    eq(glob(interp, "__v"), 0)


def t_appclose_save_writes_and_closes():
    interp = make_interp()
    tmpdir = tempfile.mkdtemp(prefix="ms_ide_close_")
    path = os.path.join(tmpdir, "saved.txt")
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 0
    GUI.file_save_result = path
    run_ms(interp, "__v = appClose()")
    eq(glob(interp, "__v"), 0)
    run_ms(interp, "__m = tabs[0].modified")
    eq(glob(interp, "__m"), 0)
    with open(path) as f:
        eq(f.read(), "")


def t_appclose_save_aborted_vetoes():
    interp = make_interp()
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 0
    GUI.file_save_result = ""  # user cancels the Save As dialog
    run_ms(interp, "__v = appClose()")
    eq(glob(interp, "__v"), 1)
    run_ms(interp, "__m = tabs[0].modified")
    eq(glob(interp, "__m"), 1)


def t_close_tab_cancel_keeps_tab():
    interp = make_interp()
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 2
    run_ms(interp, "closeCurrentTab()")
    run_ms(interp, "__n = tabs.len")
    eq(glob(interp, "__n"), 1)


def t_close_tab_continue_removes():
    interp = make_interp()
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 1
    run_ms(interp, "closeCurrentTab()")
    run_ms(interp, "__n = tabs.len")
    eq(glob(interp, "__n"), 0)


def t_close_tab_save_saves_then_removes():
    interp = make_interp()
    tmpdir = tempfile.mkdtemp(prefix="ms_ide_close_")
    path = os.path.join(tmpdir, "tab.txt")
    run_ms(interp, "tabs[0].modified = 1")
    GUI.choice_result = 0
    GUI.file_save_result = path
    run_ms(interp, "closeCurrentTab()")
    run_ms(interp, "__n = tabs.len")
    eq(glob(interp, "__n"), 0)
    assert os.path.exists(path), "file not written"


def t_close_tab_clean_no_dialog():
    interp = make_interp()
    run_ms(interp, "closeCurrentTab()")
    eq(len(calls_named("choiceBox")), 0)
    run_ms(interp, "__n = tabs.len")
    eq(glob(interp, "__n"), 0)


def t_exit_uses_close_guard():
    interp = make_interp()
    run_ms(interp, "exitApp()")
    eq([c for c in RECORD if c[0] == "frame" and c[1] == "close"], [("frame", "close", ())])


def t_accelerators_declared():
    for label in ("Save As...\\tCtrl+Shift+S", "Close Tab\\tCtrl+W", "Exit\\tCtrl+Q",
                  "Save\\tCtrl+S", "Open...\\tCtrl+O", "New\\tCtrl+N",
                  "Find...\\tCtrl+F", "Replace...\\tCtrl+H", "Go to Line...\\tCtrl+G",
                  "Run\\tF5", "Run\\tCtrl+R"):
        assert label in IDE, "missing accelerator: %r" % label


def t_dialog_is_three_button_choice():
    assert 'gui.choiceBox("Save changes to' in IDE
    assert '"Save,Continue without saving,Cancel"' in IDE


def t_python_app_run_preserves_onclose():
    """MSApp.run must not strip EVT_CLOSE from frames registered via onClose."""
    with open("gui.py") as f:
        src = f.read()
    start = src.index("def run(self):", src.index("class MSApp"))
    end = src.index("def exit(self):", start)
    body = src[start:end]
    # The only Unbind allowed in run() is on the wx.App object itself
    # (self._wx.Unbind).  Iterating top-level windows (e.g. for the
    # relayout pass) must never unbind their event handlers.
    for line in body.splitlines():
        if "Unbind" in line:
            assert "self._wx.Unbind" in line, (
                "MSApp.run unbinds EVT_CLOSE from something other than the "
                "wx.App object, wiping frame.onClose handlers: " + line.strip())


check("onclose-registered", t_onclose_registered)
check("appclose-clean", t_appclose_clean_closes_without_dialog)
check("appclose-cancel-vetoes", t_appclose_cancel_vetoes)
check("appclose-continue", t_appclose_continue_closes)
check("appclose-save", t_appclose_save_writes_and_closes)
check("appclose-save-aborted", t_appclose_save_aborted_vetoes)
check("closetab-cancel", t_close_tab_cancel_keeps_tab)
check("closetab-continue", t_close_tab_continue_removes)
check("closetab-save", t_close_tab_save_saves_then_removes)
check("closetab-clean", t_close_tab_clean_no_dialog)
check("exit-uses-guard", t_exit_uses_close_guard)
check("accelerators", t_accelerators_declared)
check("three-button-dialog", t_dialog_is_three_button_choice)
check("app-run-preserves-onclose", t_python_app_run_preserves_onclose)

if FAILS:
    print("\n%d FAILED: %s" % (len(FAILS), ", ".join(FAILS)))
    sys.exit(1)
print("\nAll ide close-guard tests passed.")
