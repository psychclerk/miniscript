"""Smoke tests for demogui.txt (the gui widget showcase).

Loads the real demogui.txt under the real interpreter with a mock ``gui``
module injected into sys.modules, then drives a few handlers.

Run: python3 tests_demogui.py
"""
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
        ALIGN_CENTER ALIGN_CENTER_VERTICAL ALIGN_CENTER_HORIZONTAL""".split())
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


check("loads-and-builds-ui", t_loads_and_builds_ui)
check("all-widgets-used", t_all_widgets_used)
check("only-portable-gui-calls", t_only_portable_gui_calls)
check("menus-and-toolbar-wired", t_menus_and_toolbar_wired)
check("accelerators", t_accelerators_declared)
check("confirm-handler", t_confirm_dialog_handler)
check("choice-handler", t_choice_dialog_handler)
check("input-callback", t_input_callback)
check("colour-font-callbacks", t_colour_font_dialog_callbacks)
check("quit-handler", t_quit_handler_closes)
check("widget-methods-exist", t_widget_methods_exist)

if FAILS:
    print("\n%d FAILED: %s" % (len(FAILS), ", ".join(FAILS)))
    sys.exit(1)
print("\nAll demogui smoke tests passed.")
