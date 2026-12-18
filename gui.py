### PATCHGUI_PADDING ###
### PATCHGUI_HEIGHTS_V3 ###
### PATCHGUI_HEIGHTS_V2 ###
### PATCHGUI_HEIGHTS ###
### PATCHGUI_CLOSE_V5 ###
### PATCHGUI_CLOSE_V3:app-run-v3 ###
### PATCHGUI_CLOSE_V2:exit-format ###
### PATCHGUI_CLOSE_V2:run-no-watcher ###
### PATCHGUI_CLOSE_DPI:public-dpi-api ###
### PATCHGUI_CLOSE_DPI:app-hidpi ###
### PATCHGUI_CLOSE_DPI:app-loop-safety ###
### PATCHGUI_CLOSE_DPI:frame-dpi-hook ###
### PATCHGUI_CLOSE_DPI:compute-scale ###
### PATCHGUI_CLOSE_DPI:scale-api ###
### PATCHGUI_CLOSE_DPI:dpi-declare ###
### PATCHGUI_EVENTS:toolbar-safe-bind ###
### PATCHGUI_EVENTS:bind-friendly-error ###
### PATCHGUI_EVENTS:event-map-safe ###
### PATCHGUI_ENTER:search-style ###
### PATCHGUI_ENTER:multiline-style ###
### PATCHGUI_ENTER:textfield-style ###
### PATCHGUI_ENTER:onenter-guard ###
### PATCHGUI:datepicker-adv ###
### PATCHGUI:hyperlink-adv ###
### PATCHGUI:wx-adv-helper ###
### PATCHGUI:advanced-widgets ###
"""gui.py -- DPI-aware wxPython wrapper for MiniScript (wx-optional).

Design guarantees:

  * `import gui` always succeeds, with or without wxPython.
  * No `wx.*` attribute is touched at import time.
  * If `import wx` fails, the first widget-creation call raises a clear
    `E_GUI` error that includes the *real* underlying exception
    (ModuleNotFoundError, DLL load failed, etc.) and the exact Python
    interpreter to install into.  `__ms_init__` itself never raises -- it
    only records the interpreter and computes a scale, so `import gui` is
    safe even on a wx-less host.
  * Missing optional submodules (`wx.html`, `wx.adv`, ...) never disable
    the whole module -- they degrade gracefully at call time.

Generic lifecycle on every widget:

    id() getName() setName(s) getParent()
    show() hide() isShown()
    enable() disable() setEnabled(b) isEnabled()
    focus() refresh() layout()
    setSize(w,h) getSize() setPosition(x,y) getPosition()
    setMinSize(w,h) setTooltip(s)
    setBackground(r,g,b) setForeground(r,g,b) setFont(pt)
    destroy()
    bind(name, fn) on(name, fn) unbind(name)
"""

import sys
import traceback
import functools
import weakref

from miniscript import (
    MSList, MSMap, NULL,
    MiniScriptError, RuntimeErr, from_python, to_python,
    MSFunction, MSIntrinsic, type_name, display,
)


# ===========================================================================
# DPI awareness -- MUST run before `import wx` so Windows treats our
# process as DPI-aware (otherwise Windows stretches the window and
# GetDisplayPPI() lies).
# ===========================================================================

def _declaredpi_windows():
    """Best-effort per-monitor DPI awareness on Windows."""
    if sys.platform != "win32":
        return
    try:
        import ctypes
        user32 = ctypes.windll.user32
        try:
            if user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4)):
                return
        except Exception:
            pass
        try:
            if user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-3)):
                return
        except Exception:
            pass
    except Exception:
        pass
    try:
        import ctypes
        shcore = ctypes.windll.shcore
        if shcore.SetProcessDpiAwareness(2) == 0:
            return
    except Exception:
        pass
    try:
        import ctypes
        ctypes.windll.user32.SetProcessDPIAware()
    except Exception:
        pass


_declaredpi_windows()


# ===========================================================================
# wx detection -- resilient, and never touches wx.* at module scope
# ===========================================================================

_WX_AVAILABLE = False
_WX_IMPORT_ERROR = None

try:
    import wx
    _WX_AVAILABLE = True
except Exception as _e:
    wx = None
    _WX_IMPORT_ERROR = _e

# Font constants moved around in newer wxPython builds (NORMAL_WEIGHT /
# ITALIC were dropped in favour of FONTWEIGHT_NORMAL / FONTSTYLE_ITALIC);
# resolve whichever pair this build provides.
if _WX_AVAILABLE:
    _FONTWEIGHT_NORMAL = getattr(wx, "FONTWEIGHT_NORMAL",
                                 getattr(wx, "NORMAL_WEIGHT", 400))
    _FONTSTYLE_ITALIC = getattr(wx, "FONTSTYLE_ITALIC",
                                getattr(wx, "ITALIC", 93))
else:
    _FONTWEIGHT_NORMAL = 400
    _FONTSTYLE_ITALIC = 93


def _try_import_submodule(name):
    if not _WX_AVAILABLE:
        return
    try:
        __import__("wx." + name)
    except Exception:
        pass


if _WX_AVAILABLE:
    for _sub in ("richtext", "html", "calendar", "adv", "html2", "stc", "grid"):
        _try_import_submodule(_sub)


# ===========================================================================
# errors
# ===========================================================================

class GUIError(RuntimeErr):
    def __init__(self, msg, hint=None):
        super().__init__(msg, error_code="E_GUI", hint=hint)


# ===========================================================================
# module state
# ===========================================================================

_interp = None
SCALE = 1.0
_SCALE_OVERRIDE = None
_CALLBACK_DEBUG = False  # Set to True for verbose callback debugging


def getScale():
    return SCALE


def setScaleOverride(value):
    global _SCALE_OVERRIDE, SCALE
    if value is NULL or value is None:
        _SCALE_OVERRIDE = None
        SCALE = _compute_scale()
    else:
        _SCALE_OVERRIDE = float(as_num(value, 1.0))
        SCALE = _SCALE_OVERRIDE
    return SCALE


def _install_hint():
    return "install with: {} -m pip install wxPython".format(sys.executable)


def _require_wx(what=None):
    if not _WX_AVAILABLE:
        if what is None:
            # Best-effort: name the calling factory from the stack so the
            # error points at the widget the user tried to create.
            try:
                what = sys._getframe(1).f_code.co_name
            except Exception:
                what = None
        detail = ""
        if _WX_IMPORT_ERROR is not None:
            detail = ": {}: {}".format(
                type(_WX_IMPORT_ERROR).__name__, _WX_IMPORT_ERROR)
        ctx = " (while calling gui.{})".format(what) if what else ""
        raise GUIError(
            "gui module requires wxPython, but `import wx` failed{} "
            "(this Python: {}){}".format(detail, sys.executable, ctx),
            hint=_install_hint())


def _require_interp():
    if _interp is None:
        raise GUIError(
            "gui module not initialised",
            hint="use `import gui` in MiniScript (calls __ms_init__)")


def _compute_scale():
    if _SCALE_OVERRIDE is not None:
        return _SCALE_OVERRIDE
    if not _WX_AVAILABLE:
        return 1.0
    try:
        disp = wx.Display(0)
        ppi = disp.GetPPI() if hasattr(disp, "GetPPI") else None
        if ppi is None:
            ppi = wx.GetDisplayPPI()
        return max(0.5, min(ppi[0] / 96.0, 4.0))
    except Exception:
        try:
            ppi = wx.GetDisplayPPI()
            return max(0.5, min(ppi[0] / 96.0, 4.0))
        except Exception:
            return 1.0


def _recompute_scale_for(wx_window):
    global SCALE
    if _SCALE_OVERRIDE is not None:
        return
    if not _WX_AVAILABLE:
        return
    try:
        disp = wx.Display.GetFromWindow(wx_window)
        if disp < 0:
            return
        ppi = wx.Display(disp).GetPPI()
        SCALE = max(0.5, min(ppi[0] / 96.0, 4.0))
    except Exception:
        return


def scaled_px(px):
    return int(round(px * SCALE))


# ===========================================================================
# Per-widget default heights
# ===========================================================================

_DEFAULT_HEIGHTS = {
    "MSButton":            32,
    "MSToggleButton":      32,
    "MSTextField":         28,
    "MSMultilineText":     96,
    "MSRichText":          96,
    "MSSearchCtrl":        28,
    "MSComboBox":          30,
    "MSChoice":            30,
    "MSCheckBox":          26,
    "MSRadioButton":       26,
    "MSSlider":            28,
    "MSSpinCtrl":          28,
    "MSGauge":             20,
    "MSProgressBar":       20,
    "MSLabel":             20,
    "MSStaticLine":         2,
    "MSListBox":          120,
    "MSListCtrl":         140,
    "MSTreeCtrl":         160,
    "MSNoteBook":         200,
    "MSSplitter":         200,
    "MSScrolledWindow":   120,
    "MSImage":            120,
    "MSBitmap":           120,
    "MSCalendar":         200,
    "MSDatePicker":        30,
    "MSColourPicker":      30,
    "MSFontPicker":        30,
    "MSDirPicker":         30,
    "MSFilePicker":        30,
    "MSHyperlinkCtrl":     24,
    "MSHtmlWindow":       200,
    "MSMenuBar":           22,
    "MSToolBar":           28,
    "MSStatusBar":         22,
}

_CONTROL_PADDING = {
    "MSButton":            12,
    "MSToggleButton":      12,
    "MSTextField":         10,
    "MSSearchCtrl":        10,
    "MSComboBox":          12,
    "MSChoice":            12,
    "MSCheckBox":           8,
    "MSRadioButton":        8,
    "MSSlider":            10,
    "MSSpinCtrl":          10,
    "MSLabel":              4,
}


def _apply_default_height(widget, wx_obj):
    h = None
    for cls in type(widget).__mro__:
        if cls.__name__ in _DEFAULT_HEIGHTS:
            h = _DEFAULT_HEIGHTS[cls.__name__]
            break
    if h is None:
        return

    try:
        font = wx_obj.GetFont()
        if font.IsOk():
            dc = wx.ClientDC(wx_obj) if wx_obj else None
            if dc:
                dc.SetFont(font)
                _w, text_h = dc.GetTextExtent("Xg")
            else:
                text_h = font.GetPointSize() * 1.4
            
            pad = 0
            for cls in type(widget).__mro__:
                if cls.__name__ in _CONTROL_PADDING:
                    pad = _CONTROL_PADDING[cls.__name__]
                    break
            
            font_height = int(text_h) + scaled_px(pad)
            h = max(h, font_height)
    except Exception:
        pass

    try:
        cur = wx_obj.GetMinSize()
    except Exception:
        cur = (-1, -1)
    new_w = cur[0] if cur[0] > 0 else -1
    try:
        wx_obj.SetMinSize((new_w, scaled_px(h)))
    except Exception:
        pass
        
    widget._height_lock = True
    widget._default_height_design = h


def __ms_init__(interp):
    # Import always succeeds (with or without wxPython): we just record the
    # interpreter and compute a scale.  wx is required lazily by every widget
    # factory (_require_wx), so a missing wx raises E_GUI only when you
    # actually try to create a widget -- not at `import gui` time.
    global _interp, SCALE
    _interp = interp
    SCALE = _compute_scale()
    if _CALLBACK_DEBUG:
        sys.stderr.write("gui: __ms_init__ called, interp={}\n".format(interp))


# ===========================================================================
# helpers
# ===========================================================================

def truthy(v):
    if v is NULL: return False
    if isinstance(v, bool): return v
    if isinstance(v, (int, float)): return v != 0
    if isinstance(v, str): return len(v) > 0
    return bool(v)


def as_num(v, default=0):
    """Coerce a MiniScript value to a number for a GUI API argument.

    NULL maps to *default*; numbers pass through; numeric strings (e.g.
    from textField values) are converted; int-like values (wx flag enums
    such as ``wx.EXPAND`` subclass ``int``) pass through as ints.  Anything
    else raises a GUIError naming the bad value and its type, instead of
    silently becoming 0 and leaving the widget in a confusing state.
    """
    if v is NULL or v is None:
        return default
    t = type(v)
    if t is int or t is float:
        return v
    if t is bool:
        return int(v)
    if isinstance(v, int):
        # int subclasses: wx.* flag/enums (Stretch, SizerFlags, ...) must
        # keep their numeric value -- e.g. gui.EXPAND == 8192, not 0.
        return int(v)
    if isinstance(v, float):
        return float(v)
    if t is str:
        s = v.strip()
        if not s:
            return default
        try:
            f = float(s)
        except ValueError:
            raise GUIError(
                "expected a number, got the string {!r}".format(v),
                hint="convert with number(...) or val(...) first")
        if f == int(f) and abs(f) < 1e15:
            return int(f)
        return f
    raise GUIError(
        "expected a number, got {} ({})".format(display(v), type(v).__name__))


def as_str(v, default=""):
    if v is NULL: return default
    if isinstance(v, str): return v
    return str(v)


def _wx_parent(p):
    if isinstance(p, MSWidget):
        return p._wx
    raise GUIError(
        "expected a gui widget as parent, got {}".format(type_name(p)),
        hint="pass the wrapper returned by gui.frame()/gui.panel()/etc., "
             "not the raw wx object")


def _top_parent():
    if not _WX_AVAILABLE:
        return None
    try:
        wins = wx.GetTopLevelWindows()
        return wins[0] if wins else None
    except Exception:
        return None


def _wx_adv():
    if not _WX_AVAILABLE:
        raise GUIError("gui module requires wxPython", hint=_install_hint())
    try:
        import wx.adv
        return wx.adv
    except Exception as e:
        raise GUIError(
            "this wxPython build lacks the adv module: {}".format(e),
            hint="controls like HyperlinkCtrl/DatePickerCtrl require wx.adv")


def _wx_html2():
    """Return the ``wx.html2`` module or raise a clear GUIError.

    Used by :func:`webView` for a modern Edge/WebKit-backed browser widget.
    Not every wxPython build ships ``html2`` (notably some headless Linux
    builds and older Windows builds without the Edge runtime), so callers
    must be ready to fall back to the basic :func:`htmlWindow`.
    """
    if not _WX_AVAILABLE:
        raise GUIError("gui module requires wxPython", hint=_install_hint())
    try:
        import wx.html2
        return wx.html2
    except Exception as e:
        raise GUIError(
            "this wxPython build lacks the html2 module: {}".format(e),
            hint="webView needs wx.html2 (Edge on Windows, WebKit on "
                 "macOS/Linux); use htmlWindow() for basic HTML only")


def _wx_stc():
    """Return the ``wx.stc`` (Scintilla) module or raise a clear GUIError."""
    if not _WX_AVAILABLE:
        raise GUIError("gui module requires wxPython", hint=_install_hint())
    try:
        import wx.stc
        return wx.stc
    except Exception as e:
        raise GUIError(
            "this wxPython build lacks the stc (Scintilla) module: {}".format(e),
            hint="scintillaEditor needs the wx.stc extension; install a "
                 "wxPython build that includes StyledTextCtrl")


def _wx_grid():
    """Return the ``wx.grid`` module or raise a clear GUIError."""
    if not _WX_AVAILABLE:
        raise GUIError("gui module requires wxPython", hint=_install_hint())
    try:
        import wx.grid
        return wx.grid
    except Exception as e:
        raise GUIError(
            "this wxPython build lacks the grid module: {}".format(e),
            hint="grid/spreadsheet need the wx.grid extension")


def _load_bitmap(bitmap):
    """Resolve a ``bitmap`` argument into a ``wx.Bitmap`` or ``None``.

    Accepts:
      * ``NULL`` / ``None`` / empty string  -> ``None`` (text-only tool)
      * a file path ``str``                 -> loaded via ``wx.Image``
      * an existing ``wx.Bitmap``           -> returned as-is
      * an ``MSBitmap`` wrapper             -> its underlying ``wx.Bitmap``
    """
    if bitmap is NULL or bitmap is None or bitmap == "":
        return None
    if isinstance(bitmap, MSBitmap):
        return bitmap._wx.GetBitmap() if hasattr(bitmap._wx, "GetBitmap") else None
    if isinstance(bitmap, wx.Bitmap):
        return bitmap
    if isinstance(bitmap, str):
        try:
            img = wx.Image(bitmap, wx.BITMAP_TYPE_ANY)
            if not img.IsOk():
                raise GUIError("could not load bitmap image: {}".format(bitmap))
            return wx.Bitmap(img)
        except GUIError:
            raise
        except Exception as e:
            raise GUIError("could not load bitmap '{}': {}".format(bitmap, e))
    # Anything else: best-effort coercion
    try:
        return wx.Bitmap(bitmap)
    except Exception:
        return None


# ---------------------------------------------------------------------------
# Minimal Markdown -> HTML converter (no external dependency).
# Used by markdownView() to feed the basic htmlWindow renderer. If the
# third-party ``markdown`` package is importable it is preferred; otherwise
# this built-in converter handles the common subset (headings, bold/italic,
# inline & fenced code, links, lists, blockquotes, horizontal rules,
# paragraphs).
# ---------------------------------------------------------------------------

def _md_escape(text):
    return (text.replace("&", "&amp;")
                .replace("<", "&lt;")
                .replace(">", "&gt;"))


def _md_inline(text):
    """Convert inline Markdown to HTML (after escaping)."""
    out = _md_escape(text)
    # inline code first so its contents are not re-processed
    parts = []
    import re
    def _stash(m):
        parts.append(m.group(1))
        return "\x00CODE{}\x00".format(len(parts) - 1)
    out = re.sub(r"`([^`]+)`", _stash, out)
    # images ![alt](url)
    out = re.sub(r"!\[([^\]]*)\]\(([^)]+)\)",
                 r'<img src="\2" alt="\1" style="max-width:100%">', out)
    # links [text](url)
    out = re.sub(r"\[([^\]]+)\]\(([^)]+)\)",
                 r'<a href="\2">\1</a>', out)
    # bold **text** or __text__
    out = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", out)
    out = re.sub(r"__([^_]+)__", r"<strong>\1</strong>", out)
    # italic *text* or _text_
    out = re.sub(r"(?<!\*)\*([^*\n]+)\*(?!\*)", r"<em>\1</em>", out)
    out = re.sub(r"(?<!_)_([^_\n]+)_(?!_)", r"<em>\1</em>", out)
    # restore inline code
    def _restore(m):
        return "<code>{}</code>".format(parts[int(m.group(1))])
    out = re.sub(r"\x00CODE(\d+)\x00", _restore, out)
    return out


def _md_to_html(md):
    """Convert a Markdown string to a self-contained HTML document."""
    if md is NULL or md is None:
        md = ""
    if not isinstance(md, str):
        md = as_str(md)
    try:
        import markdown as _md_lib  # type: ignore
        body = _md_lib.markdown(md, extensions=["fenced_code", "tables"])
    except Exception:
        body = _md_to_html_builtin(md)
    return (
        "<html><head><meta charset='utf-8'>"
        "<style>"
        "body{font-family:sans-serif;font-size:"
        + str(scaled_px(13)) + "px;padding:"
        + str(scaled_px(8)) + "px;color:#222;background:#fff;}"
        "h1,h2,h3,h4,h5,h6{color:#111;margin:0.6em 0 0.3em;}"
        "a{color:#1a5fb4;} code{background:#f4f4f4;padding:1px 4px;"
        "border-radius:3px;font-family:monospace;}"
        "pre{background:#f4f4f4;padding:8px;border-radius:4px;"
        "overflow:auto;} pre code{background:none;padding:0;}"
        "blockquote{border-left:3px solid #ccc;margin:0;padding-left:10px;"
        "color:#555;} hr{border:none;border-top:1px solid #ccc;}"
        "table{border-collapse:collapse;} th,td{border:1px solid #ccc;"
        "padding:4px 8px;}"
        "</style></head><body>" + body + "</body></html>"
    )


def _md_to_html_builtin(md):
    """Fallback Markdown converter (no third-party dependency)."""
    import re
    lines = md.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    html = []
    i = 0
    n = len(lines)
    in_ul = False
    in_ol = False
    in_code = False
    code_buf = []

    def close_lists():
        nonlocal in_ul, in_ol
        if in_ul:
            html.append("</ul>"); in_ul = False
        if in_ol:
            html.append("</ol>"); in_ol = False

    while i < n:
        line = lines[i]
        # fenced code block
        if line.strip().startswith("```"):
            if in_code:
                html.append("<pre><code>{}</code></pre>".format(
                    _md_escape("\n".join(code_buf))))
                code_buf = []
                in_code = False
            else:
                close_lists()
                in_code = True
            i += 1
            continue
        if in_code:
            code_buf.append(line)
            i += 1
            continue
        stripped = line.strip()
        if not stripped:
            close_lists()
            i += 1
            continue
        # horizontal rule
        if re.match(r"^(-{3,}|\*{3,}|_{3,})$", stripped):
            close_lists()
            html.append("<hr>")
            i += 1
            continue
        # headings
        m = re.match(r"^(#{1,6})\s+(.*)$", stripped)
        if m:
            close_lists()
            level = len(m.group(1))
            html.append("<h{0}>{1}</h{0}>".format(level, _md_inline(m.group(2))))
            i += 1
            continue
        # blockquote
        if stripped.startswith(">"):
            close_lists()
            html.append("<blockquote>{}</blockquote>".format(
                _md_inline(stripped[1:].strip())))
            i += 1
            continue
        # unordered list
        if re.match(r"^[-*+]\s+", stripped):
            if in_ol:
                html.append("</ol>"); in_ol = False
            if not in_ul:
                html.append("<ul>"); in_ul = True
            html.append("<li>{}</li>".format(
                _md_inline(re.sub(r"^[-*+]\s+", "", stripped))))
            i += 1
            continue
        # ordered list
        if re.match(r"^\d+\.\s+", stripped):
            if in_ul:
                html.append("</ul>"); in_ul = False
            if not in_ol:
                html.append("<ol>"); in_ol = True
            html.append("<li>{}</li>".format(
                _md_inline(re.sub(r"^\d+\.\s+", "", stripped))))
            i += 1
            continue
        # table (GFM-ish): header | a | b  /  |---|---|
        if "|" in stripped and i + 1 < n and re.match(
                r"^\s*\|?[\s:|-]+\|?\s*$", lines[i + 1]) and "|" in lines[i + 1]:
            close_lists()
            header = [c.strip() for c in stripped.strip("|").split("|")]
            i += 2
            rows = []
            while i < n and "|" in lines[i] and lines[i].strip():
                rows.append([c.strip() for c in lines[i].strip("|").split("|")])
                i += 1
            html.append("<table><tr>" + "".join(
                "<th>{}</th>".format(_md_inline(h)) for h in header) + "</tr>")
            for row in rows:
                html.append("<tr>" + "".join(
                    "<td>{}</td>".format(_md_inline(c)) for c in row) + "</tr>")
            html.append("</table>")
            continue
        # paragraph
        close_lists()
        html.append("<p>{}</p>".format(_md_inline(stripped)))
        i += 1

    if in_code:
        html.append("<pre><code>{}</code></pre>".format(
            _md_escape("\n".join(code_buf))))
    close_lists()
    return "\n".join(html)


def _iter_items(items):
    if isinstance(items, MSList):
        return list(items)
    if isinstance(items, (list, tuple)):
        return list(items)
    if isinstance(items, str):
        return [items]
    if items is NULL:
        return []
    return [items]


# ===========================================================================
# event map -- built lazily
# ===========================================================================

_EVENT_MAP_CACHE = None


def _event_map():
    global _EVENT_MAP_CACHE
    if _EVENT_MAP_CACHE is not None:
        return _EVENT_MAP_CACHE
    if not _WX_AVAILABLE:
        _EVENT_MAP_CACHE = {}
        return _EVENT_MAP_CACHE

    candidates = {
        "click":             "EVT_BUTTON",
        "toggle":            "EVT_TOGGLEBUTTON",
        "close":             "EVT_CLOSE",
        "destroy":           "EVT_WINDOW_DESTROY",
        "size":              "EVT_SIZE",
        "move":              "EVT_MOVE",
        "paint":             "EVT_PAINT",
        "show":              "EVT_SHOW",
        "hide":              "EVT_SHOW",
        "activate":          "EVT_ACTIVATE",
        "focus":             "EVT_SET_FOCUS",
        "blur":              "EVT_KILL_FOCUS",
        "keyDown":           "EVT_KEY_DOWN",
        "keyUp":             "EVT_KEY_UP",
        "char":              "EVT_CHAR",
        "text":              "EVT_TEXT",
        "enter":             "EVT_TEXT_ENTER",
        "select":            "EVT_LISTBOX",
        "selectChoice":      "EVT_CHOICE",
        "selectCombo":       "EVT_COMBOBOX",
        "checkbox":          "EVT_CHECKBOX",
        "radio":             "EVT_RADIOBUTTON",
        "slider":            "EVT_SLIDER",
        "scroll":            "EVT_SCROLL",
        "spin":              "EVT_SPINCTRL",
        "listItemActivated": "EVT_LIST_ITEM_ACTIVATED",
        "listItemSelected":  "EVT_LIST_ITEM_SELECTED",
        "listColClick":      "EVT_LIST_COL_CLICK",
        "treeItemActivated": "EVT_TREE_ITEM_ACTIVATED",
        "treeSelChanged":    "EVT_TREE_SEL_CHANGED",
        "notebookChanged":   "EVT_NOTEBOOK_PAGE_CHANGED",
        "menu":              "EVT_MENU",
        "timer":             "EVT_TIMER",
        "mouseDown":         "EVT_LEFT_DOWN",
        "mouseUp":           "EVT_LEFT_UP",
        "mouseMove":         "EVT_MOTION",
        "rightClick":        "EVT_RIGHT_DOWN",
        "middleClick":       "EVT_MIDDLE_DOWN",
        "middleUp":          "EVT_MIDDLE_UP",
        "doubleClick":       "EVT_LEFT_DCLICK",
        "wheel":             "EVT_MOUSEWHEEL",
        "contextMenu":       "EVT_CONTEXT_MENU",
        "updateUI":          "EVT_UPDATE_UI",
        "maximize":          "EVT_MAXIMIZE",
        "iconize":           "EVT_ICONIZE",
    }
    m = {}
    for name, attr in candidates.items():
        evt = getattr(wx, attr, None)
        if evt is not None:
            m[name] = evt
    _EVENT_MAP_CACHE = m
    return _EVENT_MAP_CACHE


def _event_names():
    return sorted(_event_map().keys())


# ===========================================================================
# Robust callback invocation -- handles ALL callable types
# ===========================================================================

def _debug_callback(fn, stage, *args):
    if _CALLBACK_DEBUG:
        sys.stderr.write("gui callback {}: fn={} type={} args={}\n".format(
            stage, fn, type(fn).__name__, args))


# Bridge-callable classification cache: to_python() wraps MiniScript
# functions as Python closures, and telling them apart from plain Python
# callables requires a closure-cell scan -- keep that off the per-event
# hot path by caching the verdict per callable object (the entry holds a
# strong reference, which also keeps the id() key valid).
_BRIDGE_KIND_CACHE = {}


def _classify_python_callable(fn):
    """Return True if *fn* is a to_python() bridge closure over a
    MiniScript function/intrinsic (cached per callable)."""
    key = id(fn)
    entry = _BRIDGE_KIND_CACHE.get(key)
    if entry is not None:
        return entry[1]
    kind = False
    closure = getattr(fn, "__closure__", None)
    if closure:
        for cell in closure:
            try:
                content = cell.cell_contents
            except ValueError:
                continue
            if isinstance(content, (MSFunction, MSIntrinsic)):
                kind = True
                break
    _BRIDGE_KIND_CACHE[key] = (fn, kind)
    return kind


# Callback error reporting: repeating callbacks (idle especially) would
# otherwise dump a full traceback on every event tick for one script bug.
# Report each distinct error once, concisely; count suppressed repeats.
_CALLBACK_ERROR_STATE = {"key": None, "count": 0}


def _format_callback_error(e):
    if isinstance(e, MiniScriptError):
        bits = []
        line = getattr(e, "line", None)
        if line is not None:
            bits.append("line {}".format(line))
        code = getattr(e, "error_code", None)
        if code:
            bits.append("[{}]".format(code))
        prefix = " ".join(bits)
        msg = getattr(e, "message", e)
        if prefix:
            return "{}: {}".format(prefix, msg)
        return str(msg)
    return "{}: {}".format(type(e).__name__, e)


def _report_callback_error(where, e):
    key = (where, type(e).__name__, str(e)[:200], getattr(e, "line", None))
    st = _CALLBACK_ERROR_STATE
    if key == st["key"]:
        st["count"] += 1
        return
    if st["key"] is not None and st["count"] > 0:
        sys.stderr.write(
            "  (previous callback error repeated {} more times)\n".format(
                st["count"]))
    st["key"] = key
    st["count"] = 0
    sys.stderr.write(
        "{} error: {}\n".format(where, _format_callback_error(e)))
    if isinstance(e, MiniScriptError):
        hint = getattr(e, "hint", None)
        if hint:
            sys.stderr.write("  hint: {}\n".format(hint))
    else:
        traceback.print_exc()


def _invoke_callback(fn, *args):
    """Call a MiniScript or Python callable with the interpreter.

    Handles:
      - MSFunction / MSIntrinsic           -> _interp.call(fn, args)
      - Bridge function (from to_python)   -> call directly (it handles interp.call internally)
      - Python callable                    -> fn(*py_args) with conversion
      - NULL / None                        -> no-op

    The MSFunction path is deliberately first and allocation-free: it is
    what every ``bind "click", fn`` callback hits, and it runs on every
    GUI event.
    """
    tfn = type(fn)
    if tfn is MSFunction or tfn is MSIntrinsic:
        if _CALLBACK_DEBUG:
            _debug_callback(fn, "MSFunction/Intrinsic path", *args)
        if _interp is None:
            raise GUIError("Interpreter not initialized for callback")
        try:
            return _interp.call(fn, list(args))
        except Exception as e:
            sys.stderr.write("gui callback MSFunction error: {}\n".format(e))
            traceback.print_exc()
            raise
    if fn is NULL or fn is None:
        if _CALLBACK_DEBUG:
            sys.stderr.write("gui callback: fn is NULL/None, skipping\n")
        return NULL

    if _CALLBACK_DEBUG:
        _debug_callback(fn, "invoke", *args)

    # 2. Bridge function from to_python() -- a closure over an
    #    MSFunction/MSIntrinsic; verdict is cached per callable.
    if callable(fn):
        is_bridge = _classify_python_callable(fn)
        try:
            if is_bridge:
                if _CALLBACK_DEBUG:
                    _debug_callback(fn, "bridge function path", *args)
                # Bridge functions expect Python args; convert our
                # MiniScript args to Python.
                py_args = [to_python(a, _interp) for a in args]
                result = fn(*py_args)
                if result is not None:
                    return from_python(result)
                return NULL
            # 3. Regular Python callable (not a bridge)
            if _CALLBACK_DEBUG:
                _debug_callback(fn, "Python callable path", *args)
            py_args = [to_python(a, _interp) for a in args]
            result = fn(*py_args)
            if result is not None:
                return from_python(result)
            return NULL
        except GUIError:
            raise
        except MiniScriptError:
            raise
        except Exception as e:
            sys.stderr.write("gui callback {} error: {}\n".format(
                "bridge" if is_bridge else "Python", e))
            traceback.print_exc()
            raise GUIError("{} callback failed: {}".format(
                "Bridge" if is_bridge else "Python", e))

    # 4. Fallback: try interp.call for any other MiniScript callable
    if _CALLBACK_DEBUG:
        _debug_callback(fn, "fallback interp.call path", *args)
    if _interp is not None:
        try:
            return _interp.call(fn, list(args))
        except Exception as e:
            sys.stderr.write("gui callback fallback error: {}\n".format(e))
            traceback.print_exc()
            raise GUIError("gui callback failed: {}".format(e))

    raise GUIError("Cannot invoke callback: unknown callable type {}".format(type(fn)))


# ===========================================================================
# base wrapper
# ===========================================================================

class MSWidget:
    def __init__(self, wx_obj, name=None):
        self._wx = wx_obj
        self._callbacks = {}
        self._name = name or ""
        self._height_lock = False
        self._default_height_design = None
        _apply_default_height(self, wx_obj)

    # ---- identification ----
    def id(self):
        return self._wx.GetId() if hasattr(self._wx, "GetId") else 0

    def getName(self):          return self._name
    def setName(self, s):       self._name = as_str(s); return self

    def getParent(self):
        p = self._wx.GetParent() if hasattr(self._wx, "GetParent") else None
        return _wrap_existing(p) if p is not None else NULL

    # ---- visibility ----
    def show(self):             self._wx.Show(True)
    def hide(self):             self._wx.Show(False)
    def isShown(self):          return 1 if self._wx.IsShown() else 0

    def enable(self):           self._wx.Enable(True)
    def disable(self):          self._wx.Enable(False)
    def setEnabled(self, flag): self._wx.Enable(bool(truthy(flag)))
    def isEnabled(self):        return 1 if self._wx.IsEnabled() else 0

    # ---- focus / redraw ----
    def focus(self):
        try: self._wx.SetFocus()
        except Exception: pass

    def refresh(self):
        try: self._wx.Refresh()
        except Exception: pass

    def layout(self):
        try: self._wx.Layout()
        except Exception: pass

    # ---- geometry ----
    def setSize(self, w, h):
        self._wx.SetSize((scaled_px(int(as_num(w))),
                          scaled_px(int(as_num(h)))))

    def getSize(self):
        s = self._wx.GetSize()
        # setSize takes design px (scaled to physical internally); return
        # design px so the API is symmetric -- feeding getSize() back into
        # setSize() preserves the size instead of growing it on high-DPI.
        return MSMap({"width": int(round(s[0] / SCALE)),
                      "height": int(round(s[1] / SCALE))})

    def setPosition(self, x, y):
        self._wx.SetPosition((scaled_px(int(as_num(x))),
                              scaled_px(int(as_num(y)))))

    def getPosition(self):
        p = self._wx.GetPosition()
        return MSMap({"x": int(round(p[0] / SCALE)),
                      "y": int(round(p[1] / SCALE))})

    def setMinSize(self, w, h):
        self._wx.SetMinSize((scaled_px(int(as_num(w))),
                             scaled_px(int(as_num(h)))))

    def setHeightLock(self, flag):
        enabled = bool(truthy(flag))
        self._height_lock = enabled
        if enabled:
            _apply_default_height(self, self._wx)
        else:
            try:
                self._wx.SetMinSize((-1, -1))
            except Exception:
                pass

    def getHeightLock(self):
        return 1 if self._height_lock else 0

    # ---- appearance ----
    def setTooltip(self, s):
        if hasattr(self._wx, "SetToolTip"):
            self._wx.SetToolTip(as_str(s))

    def setBackground(self, r, g, b):
        try:
            self._wx.SetBackgroundColour(
                wx.Colour(int(as_num(r)), int(as_num(g)), int(as_num(b))))
        except Exception:
            pass

    def setForeground(self, r, g, b):
        try:
            self._wx.SetForegroundColour(
                wx.Colour(int(as_num(r)), int(as_num(g)), int(as_num(b))))
        except Exception:
            pass

    def setFont(self, size):
        # ``size`` is a point size. wx renders points at the real DPI on a
        # DPI-aware process, so do NOT scaled_px() it -- that would double-
        # scale and make text ~SCALE x too large on high-DPI displays.
        s = int(as_num(size))
        f = self._wx.GetFont()
        f.SetPointSize(s)
        self._wx.SetFont(f)
        if getattr(self, "_height_lock", False):
            _apply_default_height(self, self._wx)
        try: self._wx.Refresh()
        except Exception: pass

    # ---- teardown ----
    def destroy(self):
        for key, (evt, _h) in list(self._callbacks.items()):
            try: self._wx.Unbind(evt)
            except Exception: pass
        self._callbacks.clear()
        try: self._wx.Destroy()
        except Exception: pass

    # ---- generic event binding ----
    def bind(self, name, fn):
        emap = _event_map()
        evt = emap.get(name)
        if evt is None:
            known = ", ".join(sorted(emap)) if emap else "(none)"
            raise GUIError(
                "event '{}' is not available in this wxPython build"
                .format(name),
                hint="available events: " + known)
        self._bind_evt(evt, name, fn)
        return self

    def on(self, name, fn):     return self.bind(name, fn)

    def unbind(self, name):
        if name in self._callbacks:
            evt, _ = self._callbacks.pop(name)
            try: self._wx.Unbind(evt)
            except Exception: pass
        return self

    def _bind_evt(self, evt_type, key, fn):
        if fn is NULL or fn is None:
            return
        
        def handler(event):
            try:
                _invoke_callback(fn)
            except MiniScriptError as e:
                sys.stderr.write("gui callback error: {}\n".format(e))
                traceback.print_exc()
            except Exception as e:
                sys.stderr.write("gui callback error: {}\n".format(e))
                traceback.print_exc()
            event.Skip()
        
        self._callbacks[key] = (evt_type, handler)
        self._wx.Bind(evt_type, handler)

    def __repr__(self):
        return "<gui {}>".format(type(self).__name__)


_Widget = MSWidget


def _wrap_existing(wx_obj):
    if wx_obj is None:
        return NULL
    cls_name = type(wx_obj).__name__
    for name, cls in _WRAP_BY_CLASS.items():
        if name in cls_name:
            return cls(wx_obj)
    return MSWidget(wx_obj)


_WRAP_BY_CLASS = {}


# ===========================================================================
# Frames & dialogs
# ===========================================================================

class MSFrame(MSWidget):
    # The panel wired as the frame's content (auto-set by gui.panel(f), or
    # explicitly by setPanel).
    _content_panel = None

    def setTitle(self, t):          self._wx.SetTitle(as_str(t))
    def getTitle(self):             return self._wx.GetTitle()
    def center(self):               self._wx.Center()
    def iconize(self):              self._wx.Iconize(True)
    def maximize(self):             self._wx.Maximize(True)
    def restore(self):              self._wx.Restore()
    def setMaxSize(self, w, h):     self._wx.SetMaxSize(wx.Size(int(as_num(w)), int(as_num(h))))

    def setStatusText(self, s, number=0):
        self._wx.SetStatusText(as_str(s), int(as_num(number, 0)))

    def showModal(self):            return self._wx.ShowModal()

    def setPanel(self, panel):
        if not isinstance(panel, MSPanel):
            raise GUIError("setPanel: expected a gui.panel")
        self._content_panel = panel
        frame_sizer = wx.BoxSizer(wx.VERTICAL)
        frame_sizer.Add(panel._wx, 1, wx.EXPAND)
        self._wx.SetSizer(frame_sizer)
        self._wx.Layout()
        # Force a size event so the frame recomputes its client area (which
        # excludes the menu bar / toolbar / status bar) and the sizer lays out
        # the panel -- and any notebook pages inside it -- at the correct size.
        # Without this the panel can render at its min size (the editor filling
        # only part of the window) until the user manually resizes.
        try:
            self._wx.SendSizeEvent()
        except Exception:
            pass

    def setMenuBar(self, mb):
        if isinstance(mb, MSMenuBar):
            mb._bind_to_frame(self)
            self._wx.SetMenuBar(mb._wx)

    def setToolBar(self, tb):
        if isinstance(tb, MSToolBar):
            self._wx.SetToolBar(tb._wx)

    def createStatusBar(self, panels=1):
        self._wx.CreateStatusBar(int(as_num(panels, 1)))

    def fit(self):
        self._wx.Fit()
        self._wx.SetMinSize(self._wx.GetSize())

    # ---- closing ----

    def _clear_close_handlers(self):
        for key in list(self._callbacks.keys()):
            evt, handler = self._callbacks.get(key, (None, None))
            try:
                is_close = (evt is not None and evt is wx.EVT_CLOSE)
            except Exception:
                is_close = False
            if is_close:
                try:
                    self._wx.Unbind(evt, handler=handler)
                except TypeError:
                    try: self._wx.Unbind(evt)
                    except Exception: pass
                except Exception:
                    pass
                self._callbacks.pop(key, None)
        for _ in range(8):
            try:
                self._wx.Unbind(wx.EVT_CLOSE)
            except Exception:
                break

    def onClose(self, fn):
        self._clear_close_handlers()

        def wrapper(event):
            veto = False
            try:
                r = _invoke_callback(fn)
                if r is not NULL and truthy(r):
                    veto = True
            except Exception as e:
                sys.stderr.write("gui close handler error: {}\n".format(e))
                traceback.print_exc()
            if veto:
                try: event.Veto()
                except Exception: pass
                return
            wx.CallAfter(self._do_close)

        self._callbacks["close"] = (wx.EVT_CLOSE, wrapper)
        self._wx.Bind(wx.EVT_CLOSE, wrapper)

    def _do_close(self):
        try:
            self._wx.Destroy()
        except Exception:
            pass
        try:
            if not wx.GetTopLevelWindows():
                app = wx.GetApp()
                if app is not None:
                    app.ExitMainLoop()
        except Exception:
            pass

    def destroy(self):
        self._do_close()

    def close(self):
        try:
            self._wx.Close()
        except Exception:
            self._do_close()

    def onResize(self, fn):
        self._bind_evt(wx.EVT_SIZE, "size", fn)

    def onDpiChanged(self, fn=NULL):
        evt = getattr(wx, "EVT_DPI_CHANGED", None)
        if evt is None:
            raise GUIError("this wxPython build lacks wxEVT_DPI_CHANGED",
                           hint="upgrade wxPython to 4.1+ for per-monitor DPI")
        def wrapper(event):
            _recompute_scale_for(self._wx)
            if fn is not NULL and fn is not None:
                try:
                    _invoke_callback(fn)
                except Exception as e:
                    sys.stderr.write("dpi-changed handler error: {}\n".format(e))
                    traceback.print_exc()
            event.Skip()
        self._wx.Bind(evt, wrapper)


class MSDialog(MSWidget):
    _content_panel = None

    def setTitle(self, t):      self._wx.SetTitle(as_str(t))
    def endModal(self, ret=0):  self._wx.EndModal(int(as_num(ret, 0)))
    def showModal(self):        return self._wx.ShowModal()

    def setPanel(self, panel):
        self._content_panel = panel
        frame_sizer = wx.BoxSizer(wx.VERTICAL)
        frame_sizer.Add(panel._wx, 1, wx.EXPAND)
        self._wx.SetSizer(frame_sizer)
        self._wx.Layout()

    def fit(self):              self._wx.Fit()


# ===========================================================================
# Panel
# ===========================================================================

class MSPanel(MSWidget):
    def __init__(self, wx_panel):
        super().__init__(wx_panel)
        # Set the system GUI font so child widgets (the editor included) use a
        # consistent typeface. The font returned by SystemSettings is already
        # DPI-correct (wx renders its point size at the real DPI), so do NOT
        # scaled_px() the point size -- that double-scales and makes the
        # editor's text ~SCALE x too tall on high-DPI displays.
        font = wx.SystemSettings.GetFont(wx.SYS_DEFAULT_GUI_FONT)
        if font.IsOk():
            wx_panel.SetFont(font)

    def setSizer(self, sizer):
        if not isinstance(sizer, MSSizer):
            raise GUIError("setSizer: expected a sizer")
        self._wx.SetSizer(sizer._wx)
        # wx.Panel does NOT re-run its sizer on EVT_SIZE by default (only
        # top-level windows like wx.Frame auto-layout). Without this, a panel
        # that is resized by its parent -- notably a notebook page panel --
        # never re-lays-out, so a child added with proportion=1 + EXPAND (e.g.
        # the editor inside a tab) stays at its initial small size instead of
        # filling the panel. SetAutoLayout makes the panel call Layout() on
        # every size event. Harmless if the build already auto-layouts.
        try:
            self._wx.SetAutoLayout(True)
        except Exception:
            pass
        self._wx.Layout()

    def clear(self, delete_children=True):
        for child in list(self._wx.GetChildren()):
            if delete_children: child.Destroy()
            else:               child.Hide()
        self._wx.Layout()

    def setBackgroundColour(self, r, g, b):
        self.setBackground(r, g, b)


# ===========================================================================
# Buttons / toggles
# ===========================================================================

class MSButton(MSWidget):
    def __init__(self, wx_btn):
        super().__init__(wx_btn)

    def setLabel(self, t):  self._wx.SetLabel(as_str(t))
    def getLabel(self):     return self._wx.GetLabel()
    def getValue(self):     return self._wx.GetLabel()
    def onClick(self, fn):  self._bind_evt(wx.EVT_BUTTON, "click", fn)


class MSToggleButton(MSWidget):
    def __init__(self, wx_btn):
        super().__init__(wx_btn)

    def setLabel(self, t):  self._wx.SetLabel(as_str(t))
    def getLabel(self):     return self._wx.GetLabel()
    def getValue(self):     return 1 if self._wx.GetValue() else 0
    def setValue(self, v):  self._wx.SetValue(bool(truthy(v)))
    def onClick(self, fn):  self._bind_evt(wx.EVT_TOGGLEBUTTON, "toggle", fn)


# ===========================================================================
# Labels / text display
# ===========================================================================

class MSLabel(MSWidget):
    def setLabel(self, t):
        self._wx.SetLabel(as_str(t))
        if getattr(self, "_height_lock", False):
            _apply_default_height(self, self._wx)

    def getLabel(self):     return self._wx.GetLabel()
    def getValue(self):     return self._wx.GetLabel()

    def setFont(self, size):
        super().setFont(size)
        if getattr(self, "_height_lock", False):
            _apply_default_height(self, self._wx)

    def setWrap(self, width):
        try: self._wx.Wrap(scaled_px(int(as_num(width))))
        except Exception: pass


class MSStaticLine(MSWidget):
    def __init__(self, wx_sl):
        super().__init__(wx_sl)

    def isVertical(self):
        """Return 1 if vertical line, 0 if horizontal."""
        style = self._wx.GetWindowStyle()
        return 1 if (style & wx.LI_VERTICAL) else 0


# ===========================================================================
# Text entry
# ===========================================================================

class MSTextField(MSWidget):
    def __init__(self, wx_ctrl):
        super().__init__(wx_ctrl)

    def getValue(self):         return self._wx.GetValue()
    def setValue(self, v):      self._wx.SetValue(as_str(v))
    def getText(self):          return self._wx.GetValue()
    def setText(self, v):       self._wx.SetValue(as_str(v))
    def appendText(self, v):    self._wx.AppendText(as_str(v))
    def clear(self):            self._wx.Clear()
    def selectAll(self):        self._wx.SelectAll()
    def setEditable(self, flag): self._wx.SetEditable(bool(truthy(flag)))
    def isEditable(self):       return 1 if self._wx.IsEditable() else 0
    def getInsertionPoint(self): return self._wx.GetInsertionPoint()
    def setInsertionPoint(self, pos): self._wx.SetInsertionPoint(int(as_num(pos)))
    def getSelectionRange(self):
        lo, hi = self._wx.GetSelection()
        return MSList([lo, hi])
    def setSelectionRange(self, start, end):
        self._wx.SetSelection(int(as_num(start)), int(as_num(end)))
    def getRange(self, start, end):
        # Return the substring [start, end] of the control's text without
        # reading the whole document (wx.TextCtrl.GetRange), so callers like
        # a line/col tracker stay O(cursor) instead of O(document).
        return self._wx.GetRange(int(as_num(start)), int(as_num(end)))
    def onChange(self, fn):
        self._bind_evt(wx.EVT_TEXT, "text", fn)

    def onEnter(self, fn):
        try:
            style = self._wx.GetWindowStyle()
        except Exception:
            style = 0
        if not (style & wx.TE_PROCESS_ENTER):
            raise GUIError(
                "onEnter requires the TextCtrl to be created with "
                "wxTE_PROCESS_ENTER",
                hint="gui.textField() now includes this style; if you "
                     "constructed the control yourself, add wx.TE_PROCESS_ENTER")
        self._bind_evt(wx.EVT_TEXT_ENTER, "enter", fn)


class MSMultilineText(MSTextField):
    def __init__(self, wx_tc):
        super().__init__(wx_tc)

    def getLineCount(self):
        return self._wx.GetNumberOfLines()

    def getLineText(self, line):
        return self._wx.GetLineText(int(as_num(line)))

    def setLineText(self, line, text):
        start = self._wx.XYToPosition(0, int(as_num(line)))
        end = self._wx.XYToPosition(0, int(as_num(line)) + 1)
        if end <= start:
            end = start + len(self._wx.GetLineText(int(as_num(line))))
        self._wx.SetSelection(start, end)
        self._wx.Replace(start, end, as_str(text))

    def appendLine(self, text):
        self._wx.AppendText(as_str(text) + "\n")

    def scrollToLine(self, line):
        self._wx.ShowPosition(self._wx.XYToPosition(0, int(as_num(line))))

    def getSelectionRange(self):
        start, end = self._wx.GetSelection()
        return MSMap({"start": start, "end": end})

    def setSelectionRange(self, start, end):
        self._wx.SetSelection(int(as_num(start)), int(as_num(end)))


class MSRichText(MSWidget):
    def __init__(self, wx_rtc):
        super().__init__(wx_rtc)

    def getValue(self):
        return self._wx.GetValue()

    def setValue(self, v):
        self._wx.SetValue(as_str(v))

    def getText(self):
        return self._wx.GetValue()

    def setText(self, v):
        self._wx.SetValue(as_str(v))

    def appendText(self, v):
        self._wx.WriteText(as_str(v))

    def clear(self):
        self._wx.Clear()

    def selectAll(self):
        self._wx.SelectAll()

    def setEditable(self, flag):
        self._wx.SetEditable(bool(truthy(flag)))

    def isEditable(self):
        return 1 if self._wx.IsEditable() else 0

    def getInsertionPoint(self):
        return self._wx.GetInsertionPoint()

    def setInsertionPoint(self, pos):
        self._wx.SetInsertionPoint(int(as_num(pos)))

    def onChange(self, fn):
        self._bind_evt(wx.EVT_TEXT, "text", fn)

    # Rich text specific methods
    def applyBold(self, flag=True):
        self._wx.ApplyBoldToSelection(bool(truthy(flag)))

    def applyItalic(self, flag=True):
        self._wx.ApplyItalicToSelection(bool(truthy(flag)))

    def applyUnderline(self, flag=True):
        self._wx.ApplyUnderlineToSelection(bool(truthy(flag)))

    def setFontSize(self, size):
        # Point size -- wx renders it at the real DPI, so no scaled_px()
        # (that would double-scale on high-DPI).
        self._wx.ApplyFontSizeToSelection(int(as_num(size)))

    def setTextColor(self, r, g, b):
        self._wx.SetTextColour(wx.Colour(int(as_num(r)), int(as_num(g)), int(as_num(b))))

    def getStyle(self):
        """Get style at current insertion point."""
        attr = wx.richtext.RichTextAttr()
        self._wx.GetStyle(self._wx.GetInsertionPoint(), attr)
        return MSMap({
            "bold": 1 if attr.GetFontWeight() == wx.FONTWEIGHT_BOLD else 0,
            "italic": 1 if attr.GetFontStyle() == wx.FONTSTYLE_ITALIC else 0,
            "underline": 1 if attr.GetFontUnderlined() else 0,
            "pointSize": attr.GetFontSize().GetPointSize(),
            "textColor": MSMap({"r": attr.GetTextColour().Red(),
                                "g": attr.GetTextColour().Green(),
                                "b": attr.GetTextColour().Blue()}),
        })


class MSSearchCtrl(MSTextField):
    def __init__(self, wx_sc):
        super().__init__(wx_sc)

    def showSearchButton(self, show=True):
        self._wx.ShowSearchButton(bool(truthy(show)))

    def showCancelButton(self, show=True):
        self._wx.ShowCancelButton(bool(truthy(show)))

    def setDescriptiveText(self, text):
        self._wx.SetDescriptiveText(as_str(text))

    def getDescriptiveText(self):
        return self._wx.GetDescriptiveText()

    def setMaxLength(self, length):
        self._wx.SetMaxLength(int(as_num(length)))

    def onSearch(self, fn):
        """Bind to the search button click (EVT_SEARCHCTRL_SEARCH_BTN)."""
        evt = getattr(wx, "EVT_SEARCHCTRL_SEARCH_BTN", None)
        if evt is None:
            raise GUIError("this wxPython build lacks EVT_SEARCHCTRL_SEARCH_BTN")
        self._bind_evt(evt, "search", fn)

    def onCancel(self, fn):
        """Bind to the cancel button click (EVT_SEARCHCTRL_CANCEL_BTN)."""
        evt = getattr(wx, "EVT_SEARCHCTRL_CANCEL_BTN", None)
        if evt is None:
            raise GUIError("this wxPython build lacks EVT_SEARCHCTRL_CANCEL_BTN")
        self._bind_evt(evt, "cancel", fn)


# ===========================================================================
# List / choice / combo
# ===========================================================================

class MSListBox(MSWidget):
    def __init__(self, wx_lb):
        super().__init__(wx_lb)

    def appendItem(self, s):    self._wx.Append(as_str(s))
    addItem = appendItem
    def appendItems(self, items):
        for s in _iter_items(items): self._wx.Append(as_str(s))
    def clear(self):            self._wx.Clear()
    def delete(self, i):        self._wx.Delete(int(as_num(i)))
    def getCount(self):         return self._wx.GetCount()
    def getString(self, i):     return self._wx.GetString(int(as_num(i)))

    def getSelection(self):
        i = self._wx.GetSelection()
        return i if i != wx.NOT_FOUND else NULL

    def getSelectedValue(self):
        i = self._wx.GetSelection()
        if i == wx.NOT_FOUND: return NULL
        return self._wx.GetString(i)

    def setSelection(self, i):  self._wx.SetSelection(int(as_num(i, -1)))

    def getItems(self):
        return MSList([self._wx.GetString(i) for i in range(self._wx.GetCount())])

    def onSelect(self, fn):
        self._bind_evt(wx.EVT_LISTBOX, "select", fn)

    # Consistent selection vocabulary (same names on every selection
    # widget): getValue/setValue select by value, onChange is onSelect.
    getValue = getSelectedValue

    def setValue(self, v):
        if isinstance(v, int) or (isinstance(v, float) and as_num(v) == int(as_num(v))):
            self.setSelection(int(as_num(v, -1)))
        else:
            self._wx.SetStringSelection(as_str(v))

    onChange = onSelect

    def onDoubleClick(self, fn):
        self._bind_evt(wx.EVT_LISTBOX_DCLICK, "doubleClick", fn)

    onActivate = onDoubleClick


class MSChoice(MSWidget):
    def __init__(self, wx_choice):
        super().__init__(wx_choice)

    def appendItem(self, s):    self._wx.Append(as_str(s))
    def appendItems(self, items):
        for s in _iter_items(items): self._wx.Append(as_str(s))
    def clear(self):            self._wx.Clear()
    def getCount(self):         return self._wx.GetCount()
    def getString(self, i):     return self._wx.GetString(int(as_num(i)))

    def getSelection(self):
        i = self._wx.GetSelection()
        return i if i != wx.NOT_FOUND else NULL

    def getSelectedValue(self):
        i = self._wx.GetSelection()
        if i == wx.NOT_FOUND: return NULL
        return self._wx.GetString(i)

    def setSelection(self, i):  self._wx.SetSelection(int(as_num(i, -1)))

    def getItems(self):
        return MSList([self._wx.GetString(i) for i in range(self._wx.GetCount())])

    # Consistent selection vocabulary (see MSListBox).
    getValue = getSelectedValue

    def setValue(self, v):
        if isinstance(v, int) or (isinstance(v, float) and as_num(v) == int(as_num(v))):
            self.setSelection(int(as_num(v, -1)))
        else:
            self._wx.SetStringSelection(as_str(v))

    onChange = onSelect

    def onSelect(self, fn):     self._bind_evt(wx.EVT_CHOICE, "selectChoice", fn)


class MSComboBox(MSWidget):
    def __init__(self, wx_cb):
        super().__init__(wx_cb)

    def appendItem(self, s):    self._wx.Append(as_str(s))
    def clear(self):            self._wx.Clear()
    def getValue(self):         return self._wx.GetValue()
    def setValue(self, v):      self._wx.SetValue(as_str(v))

    def getSelection(self):
        i = self._wx.GetSelection()
        return i if i != wx.NOT_FOUND else NULL

    def setSelection(self, i):  self._wx.SetSelection(int(as_num(i, -1)))

    def getCount(self):         return self._wx.GetCount()
    def getString(self, i):     return self._wx.GetString(int(as_num(i)))
    def delete(self, i):        self._wx.Delete(int(as_num(i)))
    def appendItems(self, items):
        for s in _iter_items(items):
            self._wx.Append(as_str(s))

    def getItems(self):
        return MSList([self._wx.GetString(i) for i in range(self._wx.GetCount())])

    def onSelect(self, fn):     self._bind_evt(wx.EVT_COMBOBOX, "selectCombo", fn)
    def onChange(self, fn):     self._bind_evt(wx.EVT_TEXT, "text", fn)


# ===========================================================================
# Toggles
# ===========================================================================

class MSCheckBox(MSWidget):
    def getValue(self):     return 1 if self._wx.GetValue() else 0
    def setValue(self, v):  self._wx.SetValue(bool(truthy(v)))
    def getLabel(self):     return self._wx.GetLabel()
    def setLabel(self, t):  self._wx.SetLabel(as_str(t))
    def onClick(self, fn):  self._bind_evt(wx.EVT_CHECKBOX, "checkbox", fn)


class MSRadioButton(MSWidget):
    def getValue(self):     return 1 if self._wx.GetValue() else 0
    def setValue(self, v):  self._wx.SetValue(bool(truthy(v)))
    def getLabel(self):     return self._wx.GetLabel()
    def setLabel(self, t):  self._wx.SetLabel(as_str(t))
    def onClick(self, fn):  self._bind_evt(wx.EVT_RADIOBUTTON, "radio", fn)


# ===========================================================================
# Numeric / progress
# ===========================================================================

class MSSlider(MSWidget):
    def __init__(self, wx_slider):
        super().__init__(wx_slider)

    def getValue(self):         return self._wx.GetValue()
    def setValue(self, v):      self._wx.SetValue(int(as_num(v)))
    def getRange(self):         return MSMap({"min": self._wx.GetMin(),
                                              "max": self._wx.GetMax()})
    def setRange(self, lo, hi): self._wx.SetRange(int(as_num(lo)), int(as_num(hi)))
    def onChange(self, fn):     self._bind_evt(wx.EVT_SLIDER, "slider", fn)


class MSSpinCtrl(MSWidget):
    def __init__(self, wx_spin):
        super().__init__(wx_spin)

    def getValue(self):         return self._wx.GetValue()
    def setValue(self, v):      self._wx.SetValue(int(as_num(v)))
    def setRange(self, lo, hi): self._wx.SetRange(int(as_num(lo)), int(as_num(hi)))
    def onChange(self, fn):     self._bind_evt(wx.EVT_SPINCTRL, "spin", fn)


class MSGauge(MSWidget):
    def getValue(self):         return self._wx.GetValue()
    def setValue(self, v):      self._wx.SetValue(int(as_num(v)))
    def getRange(self):         return self._wx.GetRange()
    def setRange(self, max_):   self._wx.SetRange(int(as_num(max_)))
    def pulse(self):            self._wx.Pulse()


class MSProgressBar(MSWidget):
    def __init__(self, wx_pb):
        super().__init__(wx_pb)

    def getValue(self):
        return self._wx.GetValue()

    def setValue(self, v):
        self._wx.SetValue(int(as_num(v)))

    def getRange(self):
        return self._wx.GetRange()

    def setRange(self, max_):
        self._wx.SetRange(int(as_num(max_)))

    def pulse(self):
        """Indeterminate progress animation."""
        self._wx.Pulse()

    def isIndeterminate(self):
        return 1 if (self._wx.GetRange() <= 0) else 0

    def setIndeterminate(self, flag):
        if truthy(flag):
            self._wx.SetRange(0)
            self._wx.Pulse()
        else:
            self._wx.SetRange(100)


# ===========================================================================
# Lists (report view)
# ===========================================================================

class MSListCtrl(MSWidget):
    def __init__(self, wx_lc, columns=None):
        super().__init__(wx_lc)
        self._columns = []
        if columns:
            for c in _iter_items(columns):
                self.addColumn(as_str(c))

    def addColumn(self, name, width=100):
        idx = len(self._columns)
        self._wx.InsertColumn(idx, as_str(name),
                              width=scaled_px(int(as_num(width, 100))))
        self._columns.append(as_str(name))
        return idx

    def clear(self):            self._wx.DeleteAllItems()

    def addRow(self, values):
        vals = list(_iter_items(values))
        if not vals: return 0
        idx = self._wx.InsertItem(self._wx.GetItemCount(), as_str(vals[0]))
        for j, v in enumerate(vals[1:], 1):
            self._wx.SetItem(idx, j, as_str(v))
        return idx

    def getRowCount(self):      return self._wx.GetItemCount()
    def getCell(self, row, col):
        return self._wx.GetItem(int(as_num(row)), int(as_num(col))).GetText()

    def getSelectedRow(self):   return self._wx.GetFirstSelected()
    def deleteRow(self, row):   self._wx.DeleteItem(int(as_num(row)))
    def getColumnCount(self):   return self._wx.GetColumnCount()
    def setCell(self, row, col, value):
        self._wx.SetItem(int(as_num(row)), int(as_num(col)), as_str(value))
    def selectRow(self, row):
        i = int(as_num(row, -1))
        if i >= 0:
            self._wx.Select(i)
            self._wx.Focus(i)

    def onColumnClick(self, fn):
        self._bind_evt(wx.EVT_LIST_COL_CLICK, "listColClick", fn)

    def onSelect(self, fn):
        self._bind_evt(wx.EVT_LIST_ITEM_SELECTED, "listItemSelected", fn)

    # Consistent selection vocabulary: getSelection/setSelection are the
    # uniform index-based names on every selection widget; onChange is the
    # uniform change event.
    getSelection = getSelectedRow
    setSelection = selectRow
    onChange = onSelect

    def onActivate(self, fn):
        self._bind_evt(wx.EVT_LIST_ITEM_ACTIVATED, "listItemActivated", fn)


# ===========================================================================
# Tree
# ===========================================================================

class _ItemData:
    def __init__(self, data):
        self.data = data


class MSTreeCtrl(MSWidget):
    def __init__(self, wx_tree):
        super().__init__(wx_tree)
        self._wx.AddRoot("root")

    def addItem(self, parent_path, text, data=NULL):
        parent = self._resolve(parent_path)
        item = self._wx.AppendItem(parent, as_str(text))
        if data is not NULL:
            self._wx.SetItemData(item, _ItemData(data))
        return self._path_of(item)

    def clear(self):
        self._wx.DeleteAllItems()
        self._wx.AddRoot("root")

    def getSelection(self):
        item = self._wx.GetSelection()
        return self._path_of(item) if item.IsOk() else NULL

    def expandAll(self):        self._wx.ExpandAll()
    def collapseAll(self):      self._wx.CollapseAll()

    # Consistent selection vocabulary: appendItem is the uniform add-item
    # name (addItem is the wx-historic alias), getCount counts every item
    # (wx TreeCtrl.GetCount, roots included), onSelect/onChange both bind
    # the selection event.
    appendItem = addItem

    def getCount(self):         return self._wx.GetCount()

    def onChange(self, fn):     self.onSelect(fn)

    def _resolve(self, path):
        item = self._wx.GetRootItem()
        if path is NULL or path == "":
            return item
        for part in as_str(path).split("/"):
            child, cookie = self._wx.GetFirstChild(item)
            found = None
            while child.IsOk():
                if self._wx.GetItemText(child) == part:
                    found = child; break
                child, cookie = self._wx.GetNextChild(item, cookie)
            if found is None:
                raise GUIError("tree path not found: {}".format(path))
            item = found
        return item

    def _path_of(self, item):
        # The hidden root item is not part of a path -- addItem("", "Fruits")
        # yields "Fruits" (matching the Rust engine), not "root/Fruits".
        root = self._wx.GetRootItem()
        parts = []
        while item.IsOk() and item != root:
            txt = self._wx.GetItemText(item)
            if not txt and not parts: break
            parts.append(txt)
            item = self._wx.GetItemParent(item)
        return "/".join(reversed(parts))

    def onSelect(self, fn):
        self._bind_evt(wx.EVT_TREE_SEL_CHANGED, "treeSelChanged", fn)

    def onActivate(self, fn):
        self._bind_evt(wx.EVT_TREE_ITEM_ACTIVATED, "treeItemActivated", fn)


# ===========================================================================
# Notebook
# ===========================================================================

# All notebooks created by this module (weak refs). The relayout fixups
# (startup idle pass, app.run relayout) use this registry instead of walking
# wx.GetTopLevelWindows(), which not every Phoenix build exposes.
_ALL_NOTEBOOKS = []


def _force_notebook_pages_layout(nb_wx):
    """Force every page of the notebook to relayout at its live size.

    Sets each page's sizer dimension from the page's *live* client rect
    instead of trusting page.Layout() alone: wxWindow::Layout reads
    GetVirtualSize(), which can be stale for pages that were resized while
    hidden (Windows sends no WM_SIZE to hidden windows), leaving every
    wx.EXPAND child stuck at its natural width -- worst for controls whose
    best width is tiny, like an empty RichTextCtrl (which collapses to a
    sliver).
    """
    try:
        count = nb_wx.GetPageCount()
    except Exception:
        return
    for i in range(count):
        try:
            page = nb_wx.GetPage(i)
            if page is None:
                continue
            s = page.GetSizer()
            if s is not None:
                r = page.GetClientRect()
                s.SetDimension(0, 0, r.width, r.height)
            else:
                page.Layout()
        except Exception:
            pass


class MSNoteBook(MSWidget):
    def __init__(self, wx_nb):
        super().__init__(wx_nb)
        # A wx.Notebook resizes its pages automatically when the notebook is
        # resized, but the page panel still has to re-run its own sizer to fill
        # that new area -- and wx.Panel does not auto-layout by default. Bind
        # the notebook's size event to lay out the current page explicitly, so
        # an editor (or any EXPAND child) added to a page fills the tab on the
        # initial show and on every frame resize. (MSPanel.setSizer also turns
        # on SetAutoLayout as a belt-and-suspenders measure.)
        try:
            wx_nb.Bind(wx.EVT_SIZE, self._on_size)
        except Exception:
            pass
        # Hidden pages never receive EVT_SIZE (Windows does not deliver
        # WM_SIZE to hidden windows), so a page's sizer only runs while that
        # page is selected. Content added after the page was laid out (the
        # demogui pattern: children are added after nb.addPage) then kept
        # stale positions and piled up on every tab except the one selected
        # during startup. Lay out ALL pages on notebook resize, and again
        # after each page switch once wx has positioned the new page.
        try:
            wx_nb.Bind(wx.EVT_NOTEBOOK_PAGE_CHANGED, self._on_page_changed)
        except Exception:
            pass

    def _layout_page(self, page):
        """Force the page's sizer onto the page's *true* current size.

        A plain page.Layout() would be enough if EVT_SIZE were always
        delivered, but hidden notebook pages never receive one on Windows
        (no WM_SIZE), and wxWindow::Layout() reads GetVirtualSize() which
        can be stale for such windows. Setting the sizer dimension
        directly from the live client rect stretches every wx.EXPAND
        child to the page width even on a page that has never been
        selected.
        """
        try:
            s = page.GetSizer()
            if s is not None:
                cl = page.GetClientRect()
                s.SetDimension(0, 0, cl.width, cl.height)
            else:
                page.Layout()
        except Exception:
            pass

    def _layout_all_pages(self):
        _force_notebook_pages_layout(self._wx)

    def _on_page_shown(self, page_wx, event):
        # Windows never sends EVT_SIZE to a hidden window, so a page's
        # sizer can be stale the first time it becomes visible; force one
        # relayout at its live size whenever it is shown (tab switch).
        event.Skip()
        try:
            wx.CallAfter(self._layout_page, page_wx)
        except Exception:
            self._layout_page(page_wx)

    def _on_size(self, event):
        # Handlers bound via Bind() run before the native wxNotebook
        # resize logic (which runs on Skip) -- the logic that actually
        # repositions the page panels. Laying out synchronously here
        # would use stale page geometry. Defer one loop turn so the
        # pages have their new rects first, then force every page
        # (including hidden ones, which get no EVT_SIZE on Windows) to
        # relayout at its true size.
        event.Skip()
        try:
            wx.CallAfter(self._layout_all_pages)
        except Exception:
            self._layout_all_pages()

    def _on_page_changed(self, event):
        event.Skip()
        try:
            wx.CallAfter(self._layout_all_pages)
        except Exception:
            self._layout_all_pages()

    def addPage(self, title, panel):
        if not isinstance(panel, MSPanel):
            raise GUIError("addPage: expected a gui.panel")
        self._wx.AddPage(panel._wx, as_str(title))
        try:
            page_wx = panel._wx
            panel._wx.Bind(wx.EVT_SHOW,
                           lambda evt, pw=page_wx: self._on_page_shown(pw, evt))
        except Exception:
            pass
        # Lay out the new page (and its sizer) immediately.  Without this the
        # first page can render at its best/min size instead of filling the
        # notebook page area, until a size event finally arrives -- which is
        # the "editor fills only half the window" symptom.
        try:
            panel._wx.Layout()
            self._wx.Layout()
        except Exception:
            pass

    def removePage(self, i):        self._wx.DeletePage(int(as_num(i)))
    def getSelection(self):         return self._wx.GetSelection()
    def setSelection(self, i):      self._wx.SetSelection(int(as_num(i)))
    def getPageCount(self):         return self._wx.GetPageCount()
    def getPageTitle(self, i):      return self._wx.GetPageText(int(as_num(i)))
    def setPageTitle(self, i, title):
        self._wx.SetPageText(int(as_num(i)), as_str(title))

    def onChanged(self, fn):
        self._bind_evt(wx.EVT_NOTEBOOK_PAGE_CHANGED, "notebookChanged", fn)

    # Consistent selection vocabulary: every selection widget answers to
    # both onSelect and onChange.
    onChange = onChanged


MSTabs = MSNoteBook


# ===========================================================================
# Menus / toolbar / status
# ===========================================================================

_ACCEL_MODS = {
    "ctrl": "ACCEL_CTRL", "control": "ACCEL_CTRL",
    "shift": "ACCEL_SHIFT", "alt": "ACCEL_ALT",
    "cmd": "ACCEL_CMD", "command": "ACCEL_CMD", "win": "ACCEL_CMD",
}
_ACCEL_KEYS = {
    "enter": "WXK_RETURN", "return": "WXK_RETURN", "esc": "WXK_ESCAPE",
    "escape": "WXK_ESCAPE", "tab": "WXK_TAB", "space": "WXK_SPACE",
    "left": "WXK_LEFT", "right": "WXK_RIGHT", "up": "WXK_UP",
    "down": "WXK_DOWN", "del": "WXK_DELETE", "delete": "WXK_DELETE",
    "home": "WXK_HOME", "end": "WXK_END", "pgup": "WXK_PAGEUP",
    "pgdn": "WXK_PAGEDOWN", "pageup": "WXK_PAGEUP",
    "pagedown": "WXK_PAGEDOWN", "ins": "WXK_INSERT",
    "insert": "WXK_INSERT", "back": "WXK_BACK", "backspace": "WXK_BACK",
}


def _parse_accel(combo):
    """Parse 'Ctrl+Shift+S' into (mods, keycode); returns None on failure."""
    try:
        mods = 0
        key = None
        for part in as_str(combo).split("+"):
            p = part.strip().lower()
            if not p:
                continue
            if p in _ACCEL_MODS:
                mods |= getattr(wx, _ACCEL_MODS[p])
            elif len(p) == 1 and p.isalnum():
                key = ord(p.upper())
            elif p[0] == "f" and p[1:].isdigit():
                key = getattr(wx, "WXK_F" + p[1:])
            elif p in _ACCEL_KEYS:
                key = getattr(wx, _ACCEL_KEYS[p])
            else:
                return None
        if key is None:
            return None
        return (mods, key)
    except Exception:
        return None


class MSMenuBar(MSWidget):
    def __init__(self, wx_mb):
        super().__init__(wx_mb)
        self._menus = {}
        self._frame = None

    def _bind_to_frame(self, frame):
        self._frame = frame
        for title, menu in self._menus.items():
            if isinstance(menu, MSMenu):
                menu._bind_to_frame(frame)

    def addMenu(self, title):
        m = wx.Menu()
        self._wx.Append(m, as_str(title))
        ms_menu = MSMenu(m, title)
        m._ms_wrapper = ms_menu  # back-reference for submenu binding
        self._menus[as_str(title)] = ms_menu
        return ms_menu

    def addItem(self, menu_title, item_text, fn=NULL, id_=None, checkable=False):
        m = self._menus.get(as_str(menu_title))
        if m is None:
            raise GUIError("no such menu: {}".format(menu_title))
        return m.addItem(item_text, fn, id_, checkable)

    def addSeparator(self, menu_title):
        m = self._menus.get(as_str(menu_title))
        if m: m.addSeparator()

    def enableItem(self, id_, enable=True):
        self._wx.Enable(id_, bool(truthy(enable)))

    def checkItem(self, id_, checked=True):
        self._wx.Check(id_, bool(truthy(checked)))

    def isChecked(self, id_):
        return 1 if self._wx.IsChecked(int(as_num(id_))) else 0


class MSMenu(MSWidget):
    """A single menu (popup or submenu), not a menu bar."""
    def __init__(self, wx_menu, title=""):
        super().__init__(wx_menu)
        self._title = as_str(title)
        self._items = []

    def getTitle(self):
        return self._title

    def addItem(self, item_text, fn=NULL, id_=None, checkable=False):
        wx_id = wx.ID_ANY if id_ is None else int(as_num(id_, wx.ID_ANY))
        text = as_str(item_text)
        combo = None
        if "\t" in text:
            text, combo = text.split("\t", 1)
            if not _parse_accel(combo):
                combo = None
        if checkable:
            item = self._wx.AppendCheckItem(wx_id, text)
        else:
            item = self._wx.Append(wx_id, text)
        item_id = item.GetId()

        if combo is not None:
            if not hasattr(self, "_accels"):
                self._accels = []
            parsed = _parse_accel(combo)
            if parsed is not None:
                self._accels.append((parsed[0], parsed[1], item_id))

        if fn is not NULL and fn is not None:
            def handler(event, _fn=fn):
                try:
                    _invoke_callback(_fn)
                except Exception as e:
                    sys.stderr.write("menu callback error: {}\n".format(e))
                    traceback.print_exc()
            self._items.append((item_id, fn, handler))
        return item_id

    def addSeparator(self):
        self._wx.AppendSeparator()

    def addSubMenu(self, title):
        sub = wx.Menu()
        self._wx.AppendSubMenu(sub, as_str(title))
        return MSMenu(sub, title)

    def _bind_to_frame(self, frame):
        """Called when this menu is attached to a frame's menubar."""
        for item_id, fn, handler in self._items:
            frame._wx.Bind(wx.EVT_MENU, handler, id=item_id)
        # Also bind for any submenus
        for item in self._wx.GetMenuItems():
            if item.IsSubMenu():
                sub_menu = item.GetSubMenu()
                if hasattr(sub_menu, '_ms_wrapper'):
                    sub_menu._ms_wrapper._bind_to_frame(frame)
        entries = getattr(frame, "_accel_entries", None)
        if entries is None:
            entries = []
            frame._accel_entries = entries
        entries.extend(getattr(self, "_accels", []))
        try:
            table = wx.AcceleratorTable(
                [wx.AcceleratorEntry(m, k, i) for m, k, i in entries])
            frame._wx.SetAcceleratorTable(table)
        except Exception:
            pass

    def enableItem(self, id_, enable=True):
        self._wx.Enable(id_, bool(truthy(enable)))

    def checkItem(self, id_, checked=True):
        self._wx.Check(id_, bool(truthy(checked)))

    def isChecked(self, id_):
        return 1 if self._wx.IsChecked(int(as_num(id_))) else 0


def _toolbar_bitmap(label, bitmap=NULL):
    """Resolve a toolbar ``bitmap`` argument into a *valid* ``wx.Bitmap``.

    wxMSW's ``wxToolBar::Realize`` raises a C++ assertion ("invalid tool
    button bitmap") if any tool is added without a valid bitmap, so this
    function never returns ``None``: a missing custom bitmap is replaced by
    a native OS icon chosen from the label (New/Open/Save/Close/...), then
    by the ``ART_MISSING_IMAGE`` placeholder, then by a blank 16x16 bitmap.
    """
    bmp = None
    # 1. Custom bitmap supplied?
    if bitmap is not NULL and bitmap is not None and bitmap != "":
        bmp = _load_bitmap(bitmap)

    # 2. Auto-fetch a native OS icon from a label keyword
    if bmp is None:
        art_pairs = [
            ("new",    "ART_NEW"),
            ("open",   "ART_FILE_OPEN"),
            ("save",   "ART_FILE_SAVE"),
            ("close",  "ART_CLOSE"),
            ("find",   "ART_FIND"),
            ("replace","ART_FIND_AND_REPLACE"),
            ("cut",    "ART_CUT"),
            ("copy",   "ART_COPY"),
            ("paste",  "ART_PASTE"),
            ("delete", "ART_DELETE"),
            ("undo",   "ART_UNDO"),
            ("redo",   "ART_REDO"),
            ("help",   "ART_HELP"),
            ("quit",   "ART_QUIT"),
            ("exit",   "ART_QUIT"),
        ]
        lbl_lower = as_str(label).lower()
        art_toolbar = getattr(wx, "ART_TOOLBAR", None)
        for key, art_name in art_pairs:
            if key in lbl_lower:
                art_id = getattr(wx, art_name, None)
                if art_id is None or art_toolbar is None:
                    continue
                try:
                    cand = wx.ArtProvider.GetBitmap(art_id, art_toolbar, (16, 16))
                    if cand is not None and cand.IsOk():
                        bmp = cand
                        break
                except Exception:
                    pass

    # 3. Placeholder fallbacks so Realize never asserts
    if bmp is None or not bmp.IsOk():
        missing_id = getattr(wx, "ART_MISSING_IMAGE", None)
        art_toolbar = getattr(wx, "ART_TOOLBAR", None)
        if missing_id is not None and art_toolbar is not None:
            try:
                bmp = wx.ArtProvider.GetBitmap(missing_id, art_toolbar, (16, 16))
            except Exception:
                bmp = None
    if bmp is None or not bmp.IsOk():
        try:
            bmp = wx.Bitmap(16, 16)
        except Exception:
            bmp = wx.NullBitmap
    return bmp


class MSToolBar(MSWidget):
    def addTool(self, label, fn=NULL, bitmap=NULL, help=NULL):
        """Add a tool button.

        ``label``  -- text label shown on / tooltip for the tool.
        ``fn``     -- callback invoked on click (NULL for no callback).
        ``bitmap`` -- optional icon. Accepts a file path string, a wx.Bitmap,
                      or an MSBitmap wrapper. NULL/empty means a text-only tool.
        ``help``   -- optional short help string used as the tooltip;
                      defaults to ``label``.

        Returns the integer tool id (also usable as the menu/wx event id).
        """
        tb = self._wx
        idx = tb.GetToolsCount()
        # Every tool gets a valid bitmap (an auto-fetched OS icon or a
        # placeholder) -- wxMSW's wxToolBar::Realize asserts on an invalid
        # tool bitmap, which previously crashed text-only tools on Windows.
        bmp = _toolbar_bitmap(label, bitmap)
        short = as_str(help) if help is not NULL and help is not None else as_str(label)
        try:
            tb.AddTool(idx, as_str(label), bmp, short)
        except Exception as e:
            # Last-resort retry with wx.NullBitmap (some Phoenix builds).
            try:
                tb.AddTool(idx, as_str(label), wx.NullBitmap, short)
            except Exception:
                raise GUIError("addTool failed: {}".format(e))
        if fn is not NULL and fn is not None:
            evt = getattr(wx, "EVT_TOOL", None)
            if evt is None:
                raise GUIError(
                    "this wxPython build lacks wx.EVT_TOOL; "
                    "cannot bind toolbar callbacks",
                    hint="upgrade wxPython")
            def handler(event, _fn=fn):
                try:
                    _invoke_callback(_fn)
                except Exception as e:
                    sys.stderr.write("toolbar callback error: {}\n".format(e))
                    traceback.print_exc()
            tb.Bind(evt, handler, id=idx)
        tb.Realize()
        return idx

    def addCheckTool(self, label, fn=NULL, bitmap=NULL, help=NULL):
        """Add a toggle (checkable) tool. See addTool for arg semantics."""
        tb = self._wx
        idx = tb.GetToolsCount()
        bmp = _toolbar_bitmap(label, bitmap)
        short = as_str(help) if help is not NULL and help is not None else as_str(label)
        try:
            kind = getattr(wx, "ITEM_CHECK", None)
            if kind is not None:
                tb.AddTool(idx, as_str(label), bmp, short, kind)
            else:
                tb.AddTool(idx, as_str(label), bmp, short)
        except Exception as e:
            raise GUIError("addCheckTool failed: {}".format(e))
        if fn is not NULL and fn is not None:
            evt = getattr(wx, "EVT_TOOL", None)
            if evt is not None:
                def handler(event, _fn=fn):
                    try:
                        _invoke_callback(_fn)
                    except Exception as ex:
                        sys.stderr.write(
                            "toolbar callback error: {}\n".format(ex))
                        traceback.print_exc()
                tb.Bind(evt, handler, id=idx)
        tb.Realize()
        return idx

    def addSeparator(self):
        """Add a visual separator between tool groups. Returns its tool id."""
        tb = self._wx
        try:
            tb.AddSeparator()
        except Exception as e:
            raise GUIError("addSeparator failed: {}".format(e))
        tb.Realize()
        return tb.GetToolsCount() - 1

    def setToolBitmapSize(self, w, h):
        """Set the size all tool bitmaps are scaled to."""
        try:
            self._wx.SetToolBitmapSize(
                (scaled_px(int(as_num(w))), scaled_px(int(as_num(h)))))
            self._wx.Realize()
        except Exception as e:
            raise GUIError("setToolBitmapSize failed: {}".format(e))

    def toggleTool(self, idx, flag=NULL):
        """Toggle or set the checked state of a check tool."""
        tb = self._wx
        if flag is NULL or flag is None:
            state = tb.GetToolState(int(as_num(idx)))
            tb.ToggleTool(int(as_num(idx)), not state)
        else:
            tb.ToggleTool(int(as_num(idx)), bool(truthy(flag)))
        return self

    def getToolState(self, idx):
        return 1 if self._wx.GetToolState(int(as_num(idx))) else 0

    def enableTool(self, idx, flag):
        self._wx.EnableTool(int(as_num(idx)), bool(truthy(flag)))
        return self


class MSStatusBar(MSWidget):
    def setText(self, s, number=0):
        self._wx.SetStatusText(as_str(s), int(as_num(number, 0)))


# ===========================================================================
# Splitters & scrolling
# ===========================================================================

class MSSplitter(MSWidget):
    def splitVertically(self, left, right, sash=200):
        self._wx.SplitVertically(left._wx, right._wx,
                                 scaled_px(int(as_num(sash, 200))))
        return self

    def splitHorizontally(self, top, bottom, sash=200):
        self._wx.SplitHorizontally(top._wx, bottom._wx,
                                   scaled_px(int(as_num(sash, 200))))
        return self

    def setSashPosition(self, pos): self._wx.SetSashPosition(scaled_px(int(as_num(pos))))
    def getSashPosition(self):      return self._wx.GetSashPosition()


class MSScrolledWindow(MSWidget):
    def setSizer(self, sizer):
        if not isinstance(sizer, MSSizer):
            raise GUIError("setSizer: expected a sizer")
        self._wx.SetSizer(sizer._wx)
        # Like wx.Panel (and every non-toplevel window), a wx.ScrolledWindow
        # does not re-run its sizer on EVT_SIZE by default: only top-level
        # windows auto-layout. Without SetAutoLayout(True) the scrolled
        # content keeps the sizes computed while the window was small.
        try:
            self._wx.SetAutoLayout(True)
        except Exception:
            pass
        self._wx.Layout()
        try: self._wx.FitInside()
        except Exception: pass

    def setScrollRate(self, x, y):
        self._wx.SetScrollRate(scaled_px(int(as_num(x))),
                               scaled_px(int(as_num(y))))


# ===========================================================================
# Media
# ===========================================================================

class MSImage(MSWidget):
    def setBitmap(self, path):
        try:
            img = wx.Image(as_str(path), wx.BITMAP_TYPE_ANY)
            self._wx.SetBitmap(wx.Bitmap(img))
        except Exception as e:
            raise GUIError("setBitmap failed: {}".format(e))


class MSBitmap(MSWidget):
    def __init__(self, wx_sb):
        super().__init__(wx_sb)

    def setBitmap(self, bitmap):
        """Accepts a wx.Bitmap or a file path string."""
        if isinstance(bitmap, str):
            img = wx.Image(bitmap, wx.BITMAP_TYPE_ANY)
            self._wx.SetBitmap(wx.Bitmap(img))
        else:
            self._wx.SetBitmap(bitmap)

    def getBitmap(self):
        return self._wx.GetBitmap()

    def setScaleMode(self, mode):
        """mode: 'normal', 'stretch', 'aspect_fit', 'aspect_fill'"""
        modes = {
            "normal": wx.STATICBITMAP_NORMAL,
            "stretch": wx.STATICBITMAP_STRETCH,
            "aspect_fit": wx.STATICBITMAP_ASPECT_FIT,
            "aspect_fill": wx.STATICBITMAP_ASPECT_FILL,
        }
        if as_str(mode) in modes:
            self._wx.SetScaleMode(modes[as_str(mode)])


class MSHtmlWindow(MSWidget):
    def setPage(self, html):
        try: self._wx.SetPage(as_str(html))
        except Exception: pass

    def appendPage(self, html):
        """Append HTML to the current page (basic renderer only)."""
        try:
            current = self._wx.ToHTML() if hasattr(self._wx, "ToHTML") else ""
            self._wx.SetPage(current + as_str(html))
        except Exception: pass

    def toHtml(self):
        try:
            return self._wx.ToHTML() if hasattr(self._wx, "ToHTML") else ""
        except Exception:
            return ""

    def loadFile(self, path):
        try: self._wx.LoadFile(as_str(path))
        except Exception as e:
            raise GUIError("loadFile failed: {}".format(e))

    def clear(self):
        try: self._wx.SetPage("")
        except Exception: pass


class MSHyperlinkCtrl(MSWidget):
    def getURL(self):   return self._wx.GetURL()


# ===========================================================================
# Advanced widgets -- modern WebView, time picker, Scintilla code editor,
# spreadsheet grid, Markdown view.  Each degrades to a clear GUIError when
# the backing wx submodule is unavailable on this build.
# ===========================================================================

class MSWebView(MSWidget):
    """Modern WebView backed by ``wx.html2.WebView`` (Edge / WebKit).

    Unlike the basic :class:`MSHtmlWindow`, this can render complex CSS,
    run JavaScript and load remote URLs -- when the platform runtime
    supports it.  Call :func:`webView` to construct one.
    """

    def setPage(self, html):
        try:
            self._wx.SetPage(as_str(html), "")
        except Exception as e:
            raise GUIError("webView.setPage failed: {}".format(e))

    def loadURL(self, url):
        try:
            self._wx.LoadURL(as_str(url))
        except Exception as e:
            raise GUIError("webView.loadURL failed: {}".format(e))

    def getURL(self):
        try: return self._wx.GetCurrentURL()
        except Exception: return ""

    def getTitle(self):
        try: return self._wx.GetCurrentTitle()
        except Exception: return ""

    def goBack(self):    self._wx.GoBack()
    def goForward(self): self._wx.GoForward()
    def reload(self):    self._wx.Reload()
    def stop(self):      self._wx.Stop()

    def canGoBack(self):    return 1 if self._wx.CanGoBack() else 0
    def canGoForward(self): return 1 if self._wx.CanGoForward() else 0

    def setEditable(self, flag):
        try: self._wx.EnableEditing(bool(truthy(flag)))
        except Exception: pass

    def runScript(self, script):
        """Execute JavaScript in the page. Returns the script result string."""
        try:
            return self._wx.RunScript(as_str(script))
        except Exception as e:
            raise GUIError("webView.runScript failed: {}".format(e))

    def onNavigate(self, fn):
        """Fires before navigation; callback can return a truthy value to
        allow it (handled via EVT_WEBVIEW_NAVIGATING)."""
        html2 = _wx_html2()
        evt = getattr(html2, "EVT_WEBVIEW_NAVIGATING", None)
        if evt is None:
            raise GUIError("this html2 build lacks EVT_WEBVIEW_NAVIGATING")
        def handler(event):
            try:
                _invoke_callback(fn)
            except Exception as e:
                sys.stderr.write("webView callback error: {}\n".format(e))
                traceback.print_exc()
            event.Skip()
        self._wx.Bind(evt, handler)

    def onLoaded(self, fn):
        """Fires when a page finishes loading (EVT_WEBVIEW_LOADED)."""
        html2 = _wx_html2()
        evt = getattr(html2, "EVT_WEBVIEW_LOADED", None)
        if evt is None:
            raise GUIError("this html2 build lacks EVT_WEBVIEW_LOADED")
        def handler(event):
            try:
                _invoke_callback(fn)
            except Exception as e:
                sys.stderr.write("webView callback error: {}\n".format(e))
                traceback.print_exc()
            event.Skip()
        self._wx.Bind(evt, handler)


class MSTimePicker(MSWidget):
    """Wrapper around ``wx.adv.TimePickerCtrl``.

    Times are exchanged as MiniScript maps: ``{hour, minute, second}``
    (24-hour)."""

    def getValue(self):
        dt = self._wx.GetValue()
        return MSMap({"hour": dt.GetHour(),
                      "minute": dt.GetMinute(),
                      "second": dt.GetSecond()})

    def setValue(self, hour=NULL, minute=NULL, second=NULL):
        dt = self._wx.GetValue()
        h = int(as_num(hour, dt.GetHour()))
        m = int(as_num(minute, dt.GetMinute()))
        s = int(as_num(second, dt.GetSecond()))
        # wx.adv.TimePickerCtrl has no direct SetTime; build a DateTime.
        # DateTime.Set takes these positionally in wxPython Phoenix -- the
        # hour=/minute= keyword form is not accepted.
        try:
            new_dt = wx.DateTime()
            new_dt.Set(1, wx.DateTime.Jan, 2000, h, m, s)
            self._wx.SetValue(new_dt)
        except Exception as e:
            raise GUIError("timePicker.setValue failed: {}".format(e))
        return self

    def onChange(self, fn):
        adv = _wx_adv()
        evt = getattr(adv, "EVT_TIME_CHANGED", None)
        if evt is None:
            evt = getattr(wx, "EVT_TIME_CHANGED", None)
        if evt is None:
            raise GUIError("this wxPython build lacks EVT_TIME_CHANGED")
        self._bind_evt(evt, "change", fn)


# ---- Scintilla code editor ----------------------------------------------

_MINISCRIPT_KEYWORDS = (
    "if then else end for while break continue function return "
    "import as and or not null true false push pop len range slice "
    "str val number char code split join indexOf print"
)


class MSScintilla(MSWidget):
    """Wrapper around ``wx.stc.StyledTextCtrl`` (Scintilla).

    Provides a code editor with optional syntax highlighting.  Call
    :func:`scintillaEditor` to construct one.
    """

    def __init__(self, wx_obj):
        super().__init__(wx_obj)
        self._lexer = "text"

    # ---- text content ----
    def setText(self, text):
        try:
            self._wx.SetText(as_str(text))
            self._wx.Colourise(0, -1)
            self._updateLineNumberWidth()
        except Exception as e:
            raise GUIError("scintilla.setText failed: {}".format(e))

    def getText(self):
        try: return self._wx.GetText()
        except Exception: return ""

    def appendText(self, text):
        try:
            self._wx.AppendText(as_str(text))
            self._updateLineNumberWidth()
        except Exception: pass

    def clearAll(self):
        try:
            self._wx.ClearAll()
            self._updateLineNumberWidth()
        except Exception: pass

    def getLineCount(self):
        try: return self._wx.GetLineCount()
        except Exception: return 0

    def gotoLine(self, line):
        try: self._wx.GotoLine(int(as_num(line)))
        except Exception: pass

    def setReadOnly(self, flag):
        try: self._wx.SetReadOnly(bool(truthy(flag)))
        except Exception: pass

    def getReadOnly(self):
        try: return 1 if self._wx.GetReadOnly() else 0
        except Exception: return 0

    def setTabWidth(self, n):
        try: self._wx.SetTabWidth(int(as_num(n, 4)))
        except Exception: pass

    def _updateLineNumberWidth(self):
        """Size the line-number margin for the current line count.

        Width adapts between 3 and 5 digits so deep files (up to 99999
        lines) keep every line number fully visible.
        """
        try:
            stc = self._wx
            if stc.GetMarginWidth(0) <= 0:
                return
            digits = len(str(max(1, stc.GetLineCount())))
            if digits < 3:
                digits = 3
            elif digits > 5:
                digits = 5
            w = stc.TextWidth(wx.stc.STC_STYLE_LINENUMBER, "9" * digits)
            stc.SetMarginWidth(0, w + scaled_px(10))
        except Exception:
            pass

    def setLineNumbers(self, flag):
        """Toggle a line-number margin on the left edge."""
        try:
            stc = self._wx
            if truthy(flag):
                stc.SetMarginType(0, wx.stc.STC_MARGIN_NUMBER)
                stc.SetMarginWidth(0, scaled_px(36))
                self._updateLineNumberWidth()
            else:
                stc.SetMarginWidth(0, 0)
        except Exception:
            pass

    # ---- multilineText-compatible editor api (drop-in swap) ----
    # These mirror MSTextField / MSMultilineText so a notepad can use
    # gui.scintillaEditor(...) in place of gui.multilineText(...) without
    # changing its getValue / setValue / getRange / selection / onChange calls.
    # Ranges and selection endpoints are exclusive [start, end), matching
    # wx.TextCtrl.GetRange / GetSelection -- the notepad's line/col tracker
    # and find/replace arithmetic (selectedLen = end-start+1 with end-inclusive
    # MiniScript slice) carry over unchanged.
    def getValue(self):
        try: return self._wx.GetText()
        except Exception: return ""

    def setValue(self, text):
        try:
            self._wx.SetText(as_str(text))
            self._wx.Colourise(0, -1)
            self._updateLineNumberWidth()
        except Exception as e:
            raise GUIError("scintilla.setValue failed: {}".format(e))

    def getInsertionPoint(self):
        try: return self._wx.GetInsertionPoint()
        except Exception: return 0

    def setInsertionPoint(self, pos):
        try: self._wx.SetInsertionPoint(int(as_num(pos)))
        except Exception: pass

    def getRange(self, start, end):
        try:
            return self._wx.GetTextRange(int(as_num(start)), int(as_num(end)))
        except Exception:
            return ""

    def getSelectionRange(self):
        try:
            return MSMap({"start": self._wx.GetSelectionStart(),
                          "end": self._wx.GetSelectionEnd()})
        except Exception:
            return MSMap({"start": 0, "end": 0})

    def setSelectionRange(self, start, end):
        try: self._wx.SetSelection(int(as_num(start)), int(as_num(end)))
        except Exception: pass

    def selectAll(self):
        try: self._wx.SelectAll()
        except Exception: pass

    def clear(self):
        try: self._wx.ClearAll()
        except Exception: pass

    def undo(self):
        try: self._wx.Undo()
        except Exception: pass

    def redo(self):
        try: self._wx.Redo()
        except Exception: pass

    def canUndo(self):
        try: return 1 if self._wx.CanUndo() else 0
        except Exception: return 0

    def canRedo(self):
        try: return 1 if self._wx.CanRedo() else 0
        except Exception: return 0

    def cut(self):
        try: self._wx.Cut()
        except Exception: pass

    def copy(self):
        try: self._wx.Copy()
        except Exception: pass

    def paste(self):
        try: self._wx.Paste()
        except Exception: pass

    def setWrapMode(self, flag):
        try:
            mode = (wx.stc.STC_WRAP_WORD if truthy(flag)
                    else wx.stc.STC_WRAP_NONE)
            self._wx.SetWrapMode(mode)
        except Exception:
            pass

    def getCurrentLine(self):
        try:
            return self._wx.LineFromPosition(self._wx.GetCurrentPos())
        except Exception:
            return 0

    def getLineText(self, line):
        try:
            n = self._wx.GetLineCount()
            i = int(as_num(line))
            if i < 0 or i >= n:
                return ""
            return self._wx.GetLineText(i).rstrip("\r\n")
        except Exception:
            return ""

    def onChange(self, fn):
        # Scintilla fires EVT_STC_MODIFIED (not EVT_TEXT).  Call fn only on
        # real insert/delete so styling / Colourise passes don't mark the tab
        # modified or re-enter onTextChange.
        try:
            stc_mod = wx.stc
            mask = (getattr(stc_mod, "SC_MOD_INSERTTEXT", 1) |
                    getattr(stc_mod, "SC_MOD_DELETETEXT", 2))
            def handler(event):
                try:
                    if event.GetModificationType() & mask:
                        _invoke_callback(fn)
                except Exception:
                    _invoke_callback(fn)
                event.Skip()
            self._wx.Bind(stc_mod.EVT_STC_MODIFIED, handler)
            self._callbacks["text"] = (stc_mod.EVT_STC_MODIFIED, handler)
        except Exception as e:
            sys.stderr.write("scintilla.onChange bind failed: {}\n".format(e))

    # ---- syntax highlighting ----
    def setLexer(self, name):
        """Set the Scintilla lexer by name.

        Recognised names: miniscript, python, html, xml, css, javascript,
        json, cpp, sql, text (default).
        """
        stc = self._wx
        table = {
            "miniscript": wx.stc.STC_LEX_PYTHON,
            "python":     wx.stc.STC_LEX_PYTHON,
            "py":         wx.stc.STC_LEX_PYTHON,
            "html":       wx.stc.STC_LEX_HTML,
            "xml":        wx.stc.STC_LEX_XML,
            "css":        wx.stc.STC_LEX_CSS,
            "javascript": wx.stc.STC_LEX_CPP,
            "js":         wx.stc.STC_LEX_CPP,
            "json":       wx.stc.STC_LEX_JSON,
            "cpp":        wx.stc.STC_LEX_CPP,
            "c":          wx.stc.STC_LEX_CPP,
            "sql":        wx.stc.STC_LEX_SQL,
            "text":       wx.stc.STC_LEX_NULL,
            "plain":      wx.stc.STC_LEX_NULL,
        }
        key = as_str(name).lower()
        # MiniScript: drive a container lexer via gui_idehelper, which
        # tokenizes // comments, "" / backslash strings, the stdlib
        # builtins, the gui api and any imported-module api.  Fall back to
        # the Python-lexer path below if the helper isn't importable.
        if key == "miniscript":
            try:
                import os
                _d = os.path.dirname(os.path.abspath(__file__))
                if _d not in sys.path:
                    sys.path.insert(0, _d)
                import gui_idehelper
                self._ide = gui_idehelper.apply_miniscript_highlighting(stc)
                self._lexer = key
                stc.Colourise(0, -1)   # fire EVT_STC_STYLENEEDED for initial styling
                return self
            except Exception as e:
                sys.stderr.write(
                    "gui: gui_idehelper unavailable; falling back to the "
                    "Python lexer for MiniScript: {}\n".format(e))
        lex = table.get(key)
        if lex is None:
            raise GUIError("unknown scintilla lexer: {}".format(name),
                           hint="known: " + ", ".join(sorted(table)))
        stc.SetLexer(lex)
        self._lexer = key
        if lex == wx.stc.STC_LEX_PYTHON:
            self._apply_python_styles()
        else:
            self._apply_default_styles()
        stc.Colourise(0, -1)
        return self

    def applyMiniScriptHighlight(self):
        """Convenience: Python-family lexer tuned for MiniScript syntax."""
        return self.setLexer("miniscript")

    def _apply_default_styles(self):
        stc = self._wx
        try:
            stc.StyleClearAll()
            stc.StyleSetFont(wx.stc.STC_STYLE_DEFAULT, wx.Font(scaled_px(13), wx.FONTFAMILY_MODERN, wx.FONTSTYLE_NORMAL, wx.FONTWEIGHT_NORMAL))
        except Exception:
            pass

    def _apply_python_styles(self):
        stc = self._wx
        try:
            stc.SetProperty("fold", "1")
            stc.SetKeyWords(0, _MINISCRIPT_KEYWORDS)
            mono = wx.Font(scaled_px(13), wx.FONTFAMILY_MODERN, wx.FONTSTYLE_NORMAL, wx.FONTWEIGHT_NORMAL)
            def style(num, fore, back=None, bold=False, italic=False):
                stc.StyleSetFont(num, mono)
                stc.StyleSetForeground(num, wx.Colour(fore))
                if back:
                    stc.StyleSetBackground(num, wx.Colour(back))
                if bold:
                    stc.StyleSetBold(num, True)
                if italic:
                    stc.StyleSetItalic(num, True)
            stc.StyleClearAll()
            style(wx.stc.STC_STYLE_DEFAULT, "#222222", "#ffffff")
            stc.StyleSetFont(wx.stc.STC_STYLE_DEFAULT, mono)
            style(wx.stc.STC_P_DEFAULT, "#222222")
            style(wx.stc.STC_P_COMMENTLINE, "#777777", italic=True)
            style(wx.stc.STC_P_NUMBER, "#0066cc")
            style(wx.stc.STC_P_STRING, "#a31515")
            style(wx.stc.STC_P_CHARACTER, "#a31515")
            style(wx.stc.STC_P_WORD, "#0000ff", bold=True)       # keywords
            style(wx.stc.STC_P_WORD2, "#7a3e9d", bold=True)       # builtins (set via kw set 1 if desired)
            style(wx.stc.STC_P_OPERATOR, "#666666")
            style(wx.stc.STC_P_IDENTIFIER, "#222222")
            style(wx.stc.STC_P_TRIPLE, "#a31515")
            style(wx.stc.STC_P_TRIPLEDOUBLE, "#a31515")
            style(wx.stc.STC_P_DEFNAME, "#267f99", bold=True)
            style(wx.stc.STC_P_CLASSNAME, "#267f99", bold=True)
            style(wx.stc.STC_P_DECORATOR, "#7a3e9d")
        except Exception:
            pass


# ---- Spreadsheet / grid --------------------------------------------------

class MSGrid(MSWidget):
    """Wrapper around ``wx.grid.Grid`` -- a lightweight spreadsheet widget.

    Construct via :func:`grid` (alias :func:`spreadsheet`).  Cells hold
    string values; numeric formatting is left to the caller.
    """

    def __init__(self, wx_obj, rows=10, cols=5):
        super().__init__(wx_obj)
        try:
            self._wx.CreateGrid(int(as_num(rows, 10)), int(as_num(cols, 5)))
        except Exception:
            pass  # already created by factory

    def setCell(self, row, col, value):
        try:
            self._wx.SetCellValue(int(as_num(row)), int(as_num(col)),
                                  as_str(value))
        except Exception as e:
            raise GUIError("grid.setCell failed: {}".format(e))
        return self

    def getCellValue(self, row, col):
        try:
            return self._wx.GetCellValue(int(as_num(row)), int(as_num(col)))
        except Exception:
            return ""

    def setColLabel(self, col, label):
        try: self._wx.SetColLabelValue(int(as_num(col)), as_str(label))
        except Exception: pass
        return self

    def setRowLabel(self, row, label):
        try: self._wx.SetRowLabelValue(int(as_num(row)), as_str(label))
        except Exception: pass
        return self

    def getColLabel(self, col):
        try: return self._wx.GetColLabelValue(int(as_num(col)))
        except Exception: return ""

    def getRowLabel(self, row):
        try: return self._wx.GetRowLabelValue(int(as_num(row)))
        except Exception: return ""

    def setColSize(self, col, w):
        try: self._wx.SetColSize(int(as_num(col)), scaled_px(int(as_num(w))))
        except Exception: pass
        return self

    def setRowSize(self, row, h):
        try: self._wx.SetRowSize(int(as_num(row)), scaled_px(int(as_num(h))))
        except Exception: pass
        return self

    def appendRow(self, n=1):
        try: self._wx.AppendRows(int(as_num(n, 1)))
        except Exception: pass
        return self

    def appendCol(self, n=1):
        try: self._wx.AppendCols(int(as_num(n, 1)))
        except Exception: pass
        return self

    def deleteRow(self, row):
        try: self._wx.DeleteRows(int(as_num(row)))
        except Exception: pass
        return self

    def deleteCol(self, col):
        try: self._wx.DeleteCols(int(as_num(col)))
        except Exception: pass
        return self

    def insertRow(self, row, n=1):
        try: self._wx.InsertRows(int(as_num(row)), int(as_num(n, 1)))
        except Exception: pass
        return self

    def clear(self):
        try: self._wx.ClearGrid()
        except Exception: pass
        return self

    def getRows(self):
        try: return self._wx.GetNumberRows()
        except Exception: return 0

    def getCols(self):
        try: return self._wx.GetNumberCols()
        except Exception: return 0

    def setCellColour(self, row, col, r, g, b):
        try:
            self._wx.SetCellBackgroundColour(
                int(as_num(row)), int(as_num(col)),
                wx.Colour(int(as_num(r)), int(as_num(g)), int(as_num(b))))
        except Exception: pass
        return self

    def setCellTextColour(self, row, col, r, g, b):
        try:
            self._wx.SetCellTextColour(
                int(as_num(row)), int(as_num(col)),
                wx.Colour(int(as_num(r)), int(as_num(g)), int(as_num(b))))
        except Exception: pass
        return self

    def setEditable(self, flag):
        try:
            self._wx.EnableEditing(bool(truthy(flag)))
        except Exception: pass
        return self

    def setColFormatFloat(self, col, width=2):
        try:
            self._wx.SetColFormatFloat(int(as_num(col)), 6, int(as_num(width, 2)))
        except Exception: pass
        return self

    def setColFormatNumber(self, col):
        try:
            self._wx.SetColFormatNumber(int(as_num(col)))
        except Exception: pass
        return self

    def setGridLineColour(self, r, g, b):
        try:
            self._wx.SetGridLineColour(
                wx.Colour(int(as_num(r)), int(as_num(g)), int(as_num(b))))
        except Exception: pass
        return self

    def showRowLabels(self, flag):
        try: self._wx.SetRowLabelSize(scaled_px(40) if truthy(flag) else 0)
        except Exception: pass
        return self

    def showColLabels(self, flag):
        try: self._wx.SetColLabelHeight(scaled_px(24) if truthy(flag) else 0)
        except Exception: pass
        return self

    def loadFromMap(self, data, headers=NULL):
        """Replace the grid contents with a 2-D list of rows.

        ``data`` is a list of rows, each row a list of cell values.
        ``headers`` (optional) sets the column labels.
        """
        try:
            self.clear()
            rows = list(_iter_items(data))
            cur_rows = self.getRows()
            cur_cols = self.getCols()
            need_rows = len(rows)
            need_cols = max((len(list(_iter_items(r))) for r in rows), default=0)
            if need_rows > cur_rows:
                self.appendRow(need_rows - cur_rows)
            elif need_rows < cur_rows:
                for _ in range(cur_rows - need_rows):
                    self.deleteRow(need_rows)
            if need_cols > cur_cols:
                self.appendCol(need_cols - cur_cols)
            elif need_cols < cur_cols:
                for _ in range(cur_cols - need_cols):
                    self.deleteCol(need_cols)
            if headers is not NULL and headers is not None:
                hs = list(_iter_items(headers))
                for j, h in enumerate(hs):
                    self.setColLabel(j, h)
            for i, r in enumerate(rows):
                vals = list(_iter_items(r))
                for j, v in enumerate(vals):
                    self.setCell(i, j, v)
        except Exception as e:
            raise GUIError("grid.loadFromMap failed: {}".format(e))
        return self

    def toMap(self):
        """Return the grid contents as a list of lists of strings."""
        try:
            rows = self.getRows()
            cols = self.getCols()
            out = []
            for i in range(rows):
                row = []
                for j in range(cols):
                    row.append(self.getCellValue(i, j))
                out.append(row)
            return MSList(out)
        except Exception as e:
            raise GUIError("grid.toMap failed: {}".format(e))

    def onCellChange(self, fn):
        grid_mod = _wx_grid()
        evt = getattr(grid_mod, "EVT_GRID_CELL_CHANGED", None)
        if evt is None:
            raise GUIError("this wxPython build lacks EVT_GRID_CELL_CHANGED")
        def handler(event):
            try:
                _invoke_callback(fn)
            except Exception as e:
                sys.stderr.write("grid callback error: {}\n".format(e))
                traceback.print_exc()
            event.Skip()
        self._wx.Bind(evt, handler)

    def onCellSelect(self, fn):
        grid_mod = _wx_grid()
        evt = getattr(grid_mod, "EVT_GRID_SELECT_CELL", None)
        if evt is None:
            raise GUIError("this wxPython build lacks EVT_GRID_SELECT_CELL")
        def handler(event):
            try:
                _invoke_callback(fn)
            except Exception as e:
                sys.stderr.write("grid callback error: {}\n".format(e))
                traceback.print_exc()
            event.Skip()
        self._wx.Bind(evt, handler)


# ---- Markdown view -------------------------------------------------------

class MSMarkdownView(MSWidget):
    """A read-only Markdown renderer built on top of :func:`htmlWindow`.

    Markdown source is converted to HTML (via the ``markdown`` package if
    available, otherwise a built-in subset converter) and shown in a basic
    ``wx.html.HtmlWindow``.  For full CSS/JS rendering, render the HTML in
    a :func:`webView` instead.
    """

    def __init__(self, html_win):
        # Wrap the underlying HtmlWindow so MSWidget lifecycle applies, but
        # keep a back-reference for setMarkdown/getMarkdown.
        super().__init__(html_win._wx)
        self._html_win = html_win
        self._md = ""

    def setMarkdown(self, md):
        self._md = as_str(md) if md is not NULL and md is not None else ""
        self._html_win.setPage(_md_to_html(self._md))
        return self

    def getMarkdown(self):
        return self._md

    def setHtml(self, html):
        """Set raw HTML directly (bypassing the Markdown converter)."""
        self._md = ""
        self._html_win.setPage(html)
        return self

    def appendMarkdown(self, md):
        self._md = self._md + as_str(md)
        self._html_win.setPage(_md_to_html(self._md))
        return self

    def clear(self):
        self._md = ""
        self._html_win.setPage("")
        return self


# ===========================================================================
# Date / color / file pickers
# ===========================================================================

class MSCalendar(MSWidget):
    def getDate(self):
        d = self._wx.GetDate()
        return MSMap({"year": d.GetYear(),
                       "month": d.GetMonth() + 1,
                       "day": d.GetDay()})

    def setDate(self, y, m, d):
        self._wx.SetDate(wx.DateTime.FromDMY(
            int(as_num(d)), int(as_num(m)) - 1, int(as_num(y))))


class MSDatePicker(MSWidget):
    def __init__(self, wx_dp):
        super().__init__(wx_dp)

    def getValue(self):
        """Return date as map: {year, month, day}."""
        dt = self._wx.GetValue()
        return MSMap({"year": dt.GetYear(),
                       "month": dt.GetMonth() + 1,
                       "day": dt.GetDay()})

    def setValue(self, date_map):
        """Set date from map: {year, month, day}."""
        if isinstance(date_map, dict):
            y = int(as_num(date_map.get("year", 2000)))
            m = int(as_num(date_map.get("month", 1))) - 1
            d = int(as_num(date_map.get("day", 1)))
            self._wx.SetValue(wx.DateTime.FromDMY(d, m, y))
        else:
            # Assume it's a wx.DateTime
            self._wx.SetValue(date_map)

    def getRange(self):
        """Return {min, max} as date maps."""
        lo = wx.DateTime()
        hi = wx.DateTime()
        self._wx.GetRange(lo, hi)
        return MSMap({
            "min": MSMap({"year": lo.GetYear(), "month": lo.GetMonth()+1, "day": lo.GetDay()}),
            "max": MSMap({"year": hi.GetYear(), "month": hi.GetMonth()+1, "day": hi.GetDay()}),
        })

    def setRange(self, min_map, max_map):
        lo = wx.DateTime.FromDMY(int(as_num(min_map.get("day", 1))),
                                  int(as_num(min_map.get("month", 1)))-1,
                                  int(as_num(min_map.get("year", 2000))))
        hi = wx.DateTime.FromDMY(int(as_num(max_map.get("day", 1))),
                                  int(as_num(max_map.get("month", 1)))-1,
                                  int(as_num(max_map.get("year", 2099))))
        self._wx.SetRange(lo, hi)

    def onChange(self, fn):
        """Bind to date change event (EVT_DATE_CHANGED)."""
        evt = getattr(wx.adv, "EVT_DATE_CHANGED", None)
        if evt is None:
            evt = getattr(wx, "EVT_DATE_CHANGED", None)
        if evt is None:
            raise GUIError("this wxPython build lacks EVT_DATE_CHANGED")
        self._bind_evt(evt, "change", fn)


class MSColourPicker(MSWidget):
    def getColour(self):
        c = self._wx.GetColour()
        return MSMap({"r": c.Red(), "g": c.Green(), "b": c.Blue()})

    def setColour(self, r, g, b):
        self._wx.SetColour(wx.Colour(int(as_num(r)),
                                     int(as_num(g)),
                                     int(as_num(b))))


class MSFontPicker(MSWidget):
    def getSelectedFont(self):
        f = self._wx.GetSelectedFont()
        return MSMap({"face": f.GetFaceName(),
                       "pointSize": f.GetPointSize(),
                       "bold": 1 if f.GetWeight() > _FONTWEIGHT_NORMAL else 0,
                       "italic": 1 if f.GetStyle() == _FONTSTYLE_ITALIC else 0})


class MSDirPicker(MSWidget):
    def getPath(self):  return self._wx.GetPath()


class MSFilePicker(MSWidget):
    def getPath(self):  return self._wx.GetPath()


# ===========================================================================
# Sizers
# ===========================================================================

class MSSizer:
    def __init__(self, wx_sizer):
        self._wx = wx_sizer

    def add(self, widget, proportion=0, flag=0, border=0):
        if isinstance(widget, MSWidget):
            w = widget._wx
        elif isinstance(widget, MSSizer):
            w = widget._wx
        else:
            w = widget
        flag = int(as_num(flag))
        border = int(as_num(border))
        # Ergonomic default: a border with no explicit side flags applies to
        # all four sides, so scripts write add(w, 1, gui.EXPAND, 4) instead
        # of add(w, 1, gui.EXPAND + gui.ALL, 4).
        if border > 0 and not (flag & _SIDE_FLAGS):
            flag |= ALL
        self._wx.Add(w, proportion, flag, scaled_px(border))
        # Re-run the layout after every add: children added after their
        # container was laid out (the common script pattern -- e.g. notebook
        # pages filled after nb.addPage, buttons added after
        # scrolledWindow.setSizer) would otherwise keep the stale sizes
        # computed while the sizer was empty/tiny. Layout() repositions the
        # siblings; FitInside() (scrolled windows only) grows the virtual
        # size so scrollbars appear.
        cw = self._wx.GetContainingWindow()
        if cw is not None:
            try:
                cw.Layout()
            except Exception:
                pass
            if hasattr(cw, "SetScrollRate") and hasattr(cw, "FitInside"):
                try:
                    cw.FitInside()
                except Exception:
                    pass

    def addSpacer(self, size):
        self._wx.AddSpacer(scaled_px(int(as_num(size))))

    def addStretchSpacer(self, prop=1):
        self._wx.AddStretchSpacer(int(as_num(prop, 1)))

    def layout(self):       self._wx.Layout()
    def clear(self, delete_windows=False):
        self._wx.Clear(bool(truthy(delete_windows)))


# ===========================================================================
# App
# ===========================================================================

class MSApp:
    def __init__(self, wx_app):
        self._wx = wx_app

    def run(self):
        try:
            for _ in range(8):
                self._wx.Unbind(wx.EVT_CLOSE)
        except Exception:
            pass
        # NOTE: do not unbind EVT_CLOSE from top-level windows here --
        # frames with a script-registered onClose handler (frame.onClose)
        # must keep it so the close guard can veto unsaved changes.
        # Re-run the layout chain once the script has finished building its
        # UI.  Construction-time Layout() calls ran while the panels were at
        # their default (tiny) sizes, and a frame created with its final size
        # gets no further EVT_SIZE from Show() -- so content added after its
        # container was laid out (e.g. notebook pages filled after
        # nb.addPage) kept the stale positions and piled up.  CallAfter runs
        # once the main loop starts and the frame has its real size;
        # SendSizeEvent cascades EVT_SIZE through every child sizer.
        try:
            for w in list(wx.GetTopLevelWindows()):
                wx.CallAfter(self._relayout_toplevel, w)
        except Exception:
            pass
        self._wx.MainLoop()

    @staticmethod
    def _relayout_toplevel(w):
        try:
            w.Layout()
        except Exception:
            pass
        try:
            w.SendSizeEvent()
        except Exception:
            pass
        # Notebook pages: hidden pages never receive EVT_SIZE on Windows,
        # so their sizers can still hold dimensions computed while the page
        # was small -- every wx.EXPAND child stays stuck at its natural
        # width. Force one relayout of every tracked notebook now that the
        # toplevel has settled.
        try:
            for ref in list(_ALL_NOTEBOOKS):
                nb = ref()
                if nb is not None:
                    _force_notebook_pages_layout(nb)
        except Exception:
            pass

    def exit(self):
        wx.CallAfter(self._wx.ExitMainLoop)

    def quit(self):
        self.exit()

    def yield_(self):
        wx.Yield()

    def onIdle(self, fn):
        if fn is NULL or fn is None: return
        def handler(event):
            try:
                _invoke_callback(fn)
            except Exception as e:
                _report_callback_error("idle callback", e)
        self._wx.Bind(wx.EVT_IDLE, handler)

    def callAfter(self, fn):
        if fn is NULL or fn is None: return
        def wrapper():
            try:
                _invoke_callback(fn)
            except Exception as e:
                _report_callback_error("callAfter", e)
        wx.CallAfter(wrapper)


# ===========================================================================
# factories
# ===========================================================================

def _install_startup_relayout(app_wx):
    """One-shot idle fixup for notebook pages.

    Fires once, when the main loop has drained every pending event (show,
    initial size cascade, paints). Hidden notebook pages never receive
    EVT_SIZE on Windows, so pages whose notebook was still small when they
    were filled keep degenerate layouts (children packed at natural size in
    the top-left corner, an empty RichTextCtrl collapsing to a sliver).
    After the settle point, force one relayout of every tracked notebook:
    first its own size event (resizes all page panels), then each page's
    sizer onto the page's live client rect.
    """
    fired = []

    def on_idle(evt):
        if fired:
            return
        fired.append(True)
        try:
            app_wx.Unbind(wx.EVT_IDLE, handler=on_idle)
        except Exception:
            pass
        for ref in list(_ALL_NOTEBOOKS):
            nb = ref()
            if nb is None:
                continue
            try:
                nb.SendSizeEvent()
            except Exception:
                pass
            try:
                wx.CallAfter(_force_notebook_pages_layout, nb)
            except Exception:
                _force_notebook_pages_layout(nb)

    try:
        app_wx.Bind(wx.EVT_IDLE, on_idle)
    except Exception:
        pass


def app():
    _require_interp(); _require_wx()
    a = wx.GetApp() or wx.App(False)
    try:
        a.SetAppName("MiniScript")
    except Exception:
        pass

    _install_startup_relayout(a)
    try:
        enable = getattr(a, "EnableHighDpiSupport", None)
        if callable(enable):
            enable()
    except Exception:
        pass
    return MSApp(a)


def frame(title="MiniScript", w=400, h=300):
    _require_interp(); _require_wx()
    f = wx.Frame(None, title=as_str(title),
                 size=(scaled_px(int(as_num(w, 400))),
                       scaled_px(int(as_num(h, 300)))))

    evt = getattr(wx, "EVT_DPI_CHANGED", None)
    if evt is not None:
        def _on_dpi_changed(event):
            _recompute_scale_for(f)
            try:
                f.Layout()
            except Exception:
                pass
            event.Skip()
        f.Bind(evt, _on_dpi_changed)

    return MSFrame(f)


def dialog(title="Dialog", w=400, h=300):
    _require_interp(); _require_wx()
    d = wx.Dialog(_top_parent(), title=as_str(title),
                  size=(scaled_px(int(as_num(w, 400))),
                        scaled_px(int(as_num(h, 300)))))
    return MSDialog(d)


def _auto_content_panel(parent, panel):
    """gui.panel(f) / gui.scrolledWindow(f): a panel created directly on a
    frame or dialog becomes that window's content panel automatically, so
    scripts do not need the redundant f.setPanel(p) call. An explicit
    setPanel still wins (it overrides the auto choice)."""
    try:
        if isinstance(parent, (MSFrame, MSDialog)) and parent._content_panel is None:
            parent.setPanel(panel)
    except Exception:
        pass


def panel(parent):
    _require_interp(); _require_wx()
    p = MSPanel(wx.Panel(_wx_parent(parent)))
    _auto_content_panel(parent, p)
    return p


def scrolledWindow(parent):
    _require_interp(); _require_wx()
    p = MSScrolledWindow(wx.ScrolledWindow(_wx_parent(parent)))
    _auto_content_panel(parent, p)
    return p


def label(parent, text=""):
    _require_interp(); _require_wx()
    return MSLabel(wx.StaticText(_wx_parent(parent), label=as_str(text)))


def staticLine(parent, vertical=False):
    _require_interp(); _require_wx()
    style = wx.LI_VERTICAL if truthy(vertical) else wx.LI_HORIZONTAL
    return MSStaticLine(wx.StaticLine(_wx_parent(parent), style=style))


def button(parent, label_text="Button"):
    _require_interp(); _require_wx()
    return MSButton(wx.Button(_wx_parent(parent), label=as_str(label_text)))


def toggleButton(parent, label_text="Toggle"):
    _require_interp(); _require_wx()
    return MSToggleButton(wx.ToggleButton(_wx_parent(parent),
                                          label=as_str(label_text)))


def textField(parent, default=""):
    _require_interp(); _require_wx()
    ctrl = wx.TextCtrl(_wx_parent(parent),
                       value=as_str(default),
                       style=wx.TE_PROCESS_ENTER)
    return MSTextField(ctrl)


def multilineText(parent, default=""):
    _require_interp(); _require_wx()
    ctrl = wx.TextCtrl(_wx_parent(parent),
                       value=as_str(default),
                       style=wx.TE_MULTILINE | wx.TE_PROCESS_ENTER)
    return MSMultilineText(ctrl)


def richText(parent, default=""):
    _require_interp(); _require_wx()
    try:
        import wx.richtext
    except Exception as e:
        raise GUIError("richText unavailable: {}".format(e),
                       hint="wxPython build may lack the richtext module")
    ctrl = wx.richtext.RichTextCtrl(_wx_parent(parent), value=as_str(default))
    return MSRichText(ctrl)


def searchCtrl(parent, default=""):
    _require_interp(); _require_wx()
    ctrl = wx.SearchCtrl(_wx_parent(parent),
                         value=as_str(default),
                         style=wx.TE_PROCESS_ENTER)
    return MSSearchCtrl(ctrl)


def listBox(parent):
    _require_interp(); _require_wx()
    return MSListBox(wx.ListBox(_wx_parent(parent), style=wx.LB_SINGLE))


def listCtrl(parent, columns=None):
    _require_interp(); _require_wx()
    lc = wx.ListCtrl(_wx_parent(parent), style=wx.LC_REPORT | wx.BORDER_SUNKEN)
    return MSListCtrl(lc, columns=columns)


def treeCtrl(parent):
    _require_interp(); _require_wx()
    return MSTreeCtrl(wx.TreeCtrl(_wx_parent(parent),
                                  style=wx.TR_HAS_BUTTONS | wx.TR_LINES_AT_ROOT))


def choice(parent, items=None):
    _require_interp(); _require_wx()
    py_items = [as_str(x) for x in _iter_items(items)] if items else []
    return MSChoice(wx.Choice(_wx_parent(parent), choices=py_items))


def comboBox(parent, items=None):
    _require_interp(); _require_wx()
    py_items = [as_str(x) for x in _iter_items(items)] if items else []
    return MSComboBox(wx.ComboBox(_wx_parent(parent), choices=py_items))


def checkBox(parent, label_text="", checked=0):
    _require_interp(); _require_wx()
    cb = wx.CheckBox(_wx_parent(parent), label=as_str(label_text))
    cb.SetValue(bool(truthy(checked)))
    return MSCheckBox(cb)


def radioButton(parent, label_text="", checked=0):
    _require_interp(); _require_wx()
    rb = wx.RadioButton(_wx_parent(parent), label=as_str(label_text))
    rb.SetValue(bool(truthy(checked)))
    return MSRadioButton(rb)


def slider(parent, min_=0, max_=100, value=50):
    _require_interp(); _require_wx()
    return MSSlider(wx.Slider(_wx_parent(parent),
                              value=int(as_num(value, 50)),
                              minValue=int(as_num(min_, 0)),
                              maxValue=int(as_num(max_, 100))))


def spinCtrl(parent, min_=0, max_=100, value=0):
    _require_interp(); _require_wx()
    sc = wx.SpinCtrl(_wx_parent(parent), value=str(int(as_num(value, 0))),
                     min=int(as_num(min_, 0)), max=int(as_num(max_, 100)))
    return MSSpinCtrl(sc)


def gauge(parent, max_=100):
    _require_interp(); _require_wx()
    return MSGauge(wx.Gauge(_wx_parent(parent), range=int(as_num(max_, 100))))


def progressBar(parent, max_=100):
    _require_interp(); _require_wx()
    return MSProgressBar(wx.Gauge(_wx_parent(parent), range=int(as_num(max_, 100))))


def notebook(parent):
    _require_interp(); _require_wx()
    nb_wx = wx.Notebook(_wx_parent(parent))
    _ALL_NOTEBOOKS.append(weakref.ref(nb_wx))
    return MSNoteBook(nb_wx)


def tabs(parent):
    return notebook(parent)


def splitter(parent):
    _require_interp(); _require_wx()
    return MSSplitter(wx.SplitterWindow(_wx_parent(parent)))


def image(parent, path=NULL):
    _require_interp(); _require_wx()
    img = MSImage(wx.StaticBitmap(_wx_parent(parent)))
    if path is not NULL and path != "":
        img.setBitmap(path)
    return img


def bitmap(parent, path=NULL):
    _require_interp(); _require_wx()
    bmp = MSBitmap(wx.StaticBitmap(_wx_parent(parent)))
    if path is not NULL and path != "":
        bmp.setBitmap(path)
    return bmp


def htmlWindow(parent, html=""):
    _require_interp(); _require_wx()
    try:
        import wx.html
        h = MSHtmlWindow(wx.html.HtmlWindow(_wx_parent(parent)))
    except Exception as e:
        raise GUIError("htmlWindow unavailable: {}".format(e),
                       hint="wxPython build may lack the html module")
    if html: h.setPage(html)
    return h


def hyperlink(parent, text="", url=""):
    _require_interp(); _require_wx()
    adv = _wx_adv()
    ctrl_cls = getattr(adv, "HyperlinkCtrl", None)
    if ctrl_cls is None:
        ctrl_cls = getattr(wx, "HyperlinkCtrl", None)
    if ctrl_cls is None:
        raise GUIError(
            "this wxPython build has no HyperlinkCtrl "
            "(checked wx.adv and wx)",
            hint="upgrade wxPython to 4.0+ for hyperlink support")
    return MSHyperlinkCtrl(ctrl_cls(_wx_parent(parent),
                                    label=as_str(text),
                                    url=as_str(url)))


def calendar(parent):
    _require_interp(); _require_wx()
    # CalendarCtrl lives in the wx.calendar submodule on some wxPython
    # builds and in wx.adv on others (e.g. Phoenix on Windows).
    ctrl = None
    try:
        import wx.calendar
        ctrl = wx.calendar.CalendarCtrl(_wx_parent(parent))
    except ImportError:
        try:
            import wx.adv
            ctrl = wx.adv.CalendarCtrl(_wx_parent(parent))
        except Exception as e:
            raise GUIError("calendar unavailable: {}".format(e),
                           hint="wxPython build may lack the calendar module")
    except Exception as e:
        raise GUIError("calendar unavailable: {}".format(e),
                       hint="wxPython build may lack the calendar module")
    return MSCalendar(ctrl)


def datePicker(parent):
    _require_interp(); _require_wx()
    adv = _wx_adv()
    ctrl_cls = getattr(adv, "DatePickerCtrl", None)
    if ctrl_cls is None:
        raise GUIError("this wxPython build has no DatePickerCtrl in wx.adv",
                       hint="upgrade wxPython to 4.0+")
    return MSDatePicker(ctrl_cls(_wx_parent(parent)))


def colourPicker(parent):
    _require_interp(); _require_wx()
    return MSColourPicker(wx.ColourPickerCtrl(_wx_parent(parent)))


def fontPicker(parent):
    _require_interp(); _require_wx()
    return MSFontPicker(wx.FontPickerCtrl(_wx_parent(parent)))


def dirPicker(parent):
    _require_interp(); _require_wx()
    return MSDirPicker(wx.DirPickerCtrl(_wx_parent(parent)))


def filePicker(parent):
    _require_interp(); _require_wx()
    return MSFilePicker(wx.FilePickerCtrl(_wx_parent(parent)))


# ---------------------------------------------------------------------------
# Advanced widget factories: modern WebView, time picker, Scintilla code
# editor, spreadsheet grid, Markdown view.  Each raises a clear GUIError when
# the backing wx submodule is missing from this build.
# ---------------------------------------------------------------------------

def webView(parent, url=NULL, html=NULL):
    """Create a modern WebView (``wx.html2.WebView``).

    If neither ``url`` nor ``html`` is given the page starts blank.  When
    ``html2`` is unavailable on this build, this raises ``E_GUI`` -- use
    :func:`htmlWindow` for a basic-HTML-only fallback that always works.
    """
    _require_interp(); _require_wx()
    html2 = _wx_html2()
    backend_cls = getattr(html2, "WebView", None)
    if backend_cls is None:
        raise GUIError("wx.html2 has no WebView backend on this build",
                       hint="use htmlWindow() for basic HTML only")
    try:
        backend = getattr(html2, "WebViewBackendDefault", None)
        if backend is not None:
            wv = backend_cls.New(_wx_parent(parent), backend=backend)
        else:
            wv = backend_cls.New(_wx_parent(parent))
    except Exception:
        try:
            wv = backend_cls(_wx_parent(parent))
        except Exception as e:
            raise GUIError("webView creation failed: {}".format(e))
    wrap = MSWebView(wv)
    if url is not NULL and url is not None and url != "":
        wrap.loadURL(url)
    elif html is not NULL and html is not None and html != "":
        wrap.setPage(html)
    return wrap


def timePicker(parent):
    """Create a ``wx.adv.TimePickerCtrl``.  Times are {hour,minute,second}."""
    _require_interp(); _require_wx()
    adv = _wx_adv()
    ctrl_cls = getattr(adv, "TimePickerCtrl", None)
    if ctrl_cls is None:
        raise GUIError("this wxPython build has no TimePickerCtrl in wx.adv",
                       hint="upgrade wxPython to 4.0+ for time picker support")
    return MSTimePicker(ctrl_cls(_wx_parent(parent)))


def scintillaEditor(parent, text=NULL, lexer=NULL):
    """Create a Scintilla code editor (``wx.stc.StyledTextCtrl``).

    ``text``  -- optional initial content.
    ``lexer`` -- optional lexer name (see MSScintilla.setLexer).
    """
    _require_interp(); _require_wx()
    stc_mod = _wx_stc()
    stc_cls = getattr(stc_mod, "StyledTextCtrl", None)
    if stc_cls is None:
        raise GUIError("wx.stc has no StyledTextCtrl on this build")
    editor = MSScintilla(stc_cls(_wx_parent(parent)))
    if text is not NULL and text is not None and text != "":
        editor.setText(text)
    if lexer is not NULL and lexer is not None and lexer != "":
        editor.setLexer(lexer)
    return editor


def grid(parent, rows=10, cols=5):
    """Create a spreadsheet-like ``wx.grid.Grid`` widget."""
    _require_interp(); _require_wx()
    grid_mod = _wx_grid()
    g = grid_mod.Grid(_wx_parent(parent))
    wrap = MSGrid(g, rows=rows, cols=cols)
    try:
        wrap._wx.CreateGrid(int(as_num(rows, 10)), int(as_num(cols, 5)))
    except Exception:
        pass
    return wrap


# `spreadsheet` is a friendlier alias for `grid`.
spreadsheet = grid


def markdownView(parent, md=NULL):
    """Create a read-only Markdown renderer (built on :func:`htmlWindow`).

    Markdown is converted to HTML and shown in a basic ``wx.html.HtmlWindow``.
    Call ``setMarkdown`` later to update the content.
    """
    _require_interp(); _require_wx()
    try:
        import wx.html
        hw = MSHtmlWindow(wx.html.HtmlWindow(_wx_parent(parent)))
    except Exception as e:
        raise GUIError("markdownView unavailable: {}".format(e),
                       hint="wxPython build may lack the html module")
    view = MSMarkdownView(hw)
    if md is not NULL and md is not None and md != "":
        view.setMarkdown(md)
    else:
        view.setMarkdown("")
    return view


def menuBar():
    _require_interp(); _require_wx()
    return MSMenuBar(wx.MenuBar())


def menu():
    """Create a standalone menu (for use as submenu or popup)."""
    _require_interp(); _require_wx()
    return MSMenu(wx.Menu())


def toolBar(frame):
    _require_interp(); _require_wx()
    if not isinstance(frame, MSFrame):
        raise GUIError("toolBar: expected a gui.frame")
    # Show each tool's text label beside its icon: TB_TEXT turns labels on and
    # TB_HORZ_LAYOUT places them next to (rather than under) the bitmap, so a
    # button reads e.g. [icon] "New".  The style must be set at creation time
    # for wxMSW/wxGTK to honour it, so pass it to CreateToolBar; fall back to
    # SetWindowStyleFlag for a build or mock whose CreateToolBar takes no arg.
    style = (getattr(wx, "TB_HORIZONTAL", 0)
             | getattr(wx, "TB_TEXT", 0)
             | getattr(wx, "TB_HORZ_LAYOUT", 0))
    try:
        tb_wx = frame._wx.CreateToolBar(style)
    except TypeError:
        tb_wx = frame._wx.CreateToolBar()
        if style:
            try:
                tb_wx.SetWindowStyleFlag(style)
            except Exception:
                pass
    return MSToolBar(tb_wx)


def statusBar(frame, panels=1):
    _require_interp(); _require_wx()
    if not isinstance(frame, MSFrame):
        raise GUIError("statusBar: expected a gui.frame")
    return MSStatusBar(frame._wx.CreateStatusBar(int(as_num(panels, 1))))


def boxSizer(orientation="vertical"):
    _require_interp(); _require_wx()
    o = as_str(orientation).lower()
    direction = wx.VERTICAL if o in ("vertical", "v") else wx.HORIZONTAL
    return MSSizer(wx.BoxSizer(direction))


def gridSizer(rows, cols):
    _require_interp(); _require_wx()
    return MSSizer(wx.GridSizer(int(as_num(rows)), int(as_num(cols)),
                                scaled_px(4), scaled_px(4)))


def flexGridSizer(cols):
    _require_interp(); _require_wx()
    return MSSizer(wx.FlexGridSizer(int(as_num(cols)),
                                    scaled_px(4), scaled_px(4)))


# ===========================================================================
# Dialogs (blocking)
# ===========================================================================

def messageBox(msg, title="Info"):
    _require_interp(); _require_wx()
    wx.MessageBox(as_str(msg), as_str(title),
                  wx.OK | wx.ICON_INFORMATION, _top_parent())
    return NULL


def errorBox(msg, title="Error"):
    _require_interp(); _require_wx()
    wx.MessageBox(as_str(msg), as_str(title),
                  wx.OK | wx.ICON_ERROR, _top_parent())
    return NULL


def confirmBox(msg, title="Confirm"):
    _require_interp(); _require_wx()
    r = wx.MessageBox(as_str(msg), as_str(title),
                      wx.YES_NO | wx.ICON_QUESTION, _top_parent())
    return 1 if r == wx.YES else 0


def choiceBox(msg, title="Choose", buttons="OK,Cancel"):
    _require_interp(); _require_wx()
    labels = [s.strip() for s in as_str(buttons).split(",") if s.strip()]
    if len(labels) < 2:
        labels = ["OK", "Cancel"]
    dlg = wx.Dialog(_top_parent(), title=as_str(title))
    try:
        top = wx.BoxSizer(wx.VERTICAL)
        top.Add(wx.StaticText(dlg, label=as_str(msg)), 0, wx.ALL, 12)
        row = wx.BoxSizer(wx.HORIZONTAL)
        for i, lab in enumerate(labels):
            b = wx.Button(dlg, wx.ID_ANY, lab)
            b.Bind(wx.EVT_BUTTON, lambda evt, rc=i: dlg.EndModal(rc))
            row.Add(b, 0, wx.ALL, 5)
        top.Add(row, 0, wx.ALIGN_CENTRE | wx.ALL, 8)
        dlg.SetSizerAndFit(top)
        dlg.CentreOnScreen()
        rc = dlg.ShowModal()
    finally:
        try:
            dlg.Destroy()
        except Exception:
            pass
    return rc if isinstance(rc, int) and 0 <= rc < len(labels) else -1


def setClipboard(text):
    _require_interp(); _require_wx()
    try:
        if not wx.TheClipboard.Open():
            return 0
        try:
            wx.TheClipboard.SetData(wx.TextDataObject(as_str(text)))
        finally:
            wx.TheClipboard.Close()
        return 1
    except Exception:
        return 0


def getClipboard():
    _require_interp(); _require_wx()
    try:
        if not wx.TheClipboard.Open():
            return ""
        try:
            do = wx.TextDataObject()
            if wx.TheClipboard.IsSupported(do.GetSupportedFormat()) \
                    and wx.TheClipboard.GetData(do):
                return do.GetText()
            return ""
        finally:
            wx.TheClipboard.Close()
    except Exception:
        return ""


def inputBox(prompt, default="", cb=NULL):
    _require_interp(); _require_wx()
    dlg = wx.TextEntryDialog(_top_parent(), as_str(prompt),
                             "Input", as_str(default))
    ok = dlg.ShowModal() == wx.ID_OK
    val = dlg.GetValue() if ok else ""
    dlg.Destroy()
    if cb is not NULL and cb is not None:
        _invoke_callback(cb, val if ok else NULL)
    return val


def fileOpen(default_dir="", wildcard="All files|*.*"):
    _require_interp(); _require_wx()
    dlg = wx.FileDialog(_top_parent(), "Open",
                        defaultDir=as_str(default_dir),
                        wildcard=as_str(wildcard),
                        style=wx.FD_OPEN | wx.FD_FILE_MUST_EXIST)
    p = dlg.GetPath() if dlg.ShowModal() == wx.ID_OK else ""
    dlg.Destroy()
    return p


def fileSave(default_dir="", wildcard="All files|*.*"):
    _require_interp(); _require_wx()
    dlg = wx.FileDialog(_top_parent(), "Save",
                        defaultDir=as_str(default_dir),
                        wildcard=as_str(wildcard),
                        style=wx.FD_SAVE | wx.FD_OVERWRITE_PROMPT)
    p = dlg.GetPath() if dlg.ShowModal() == wx.ID_OK else ""
    dlg.Destroy()
    return p


def dirOpen(default_dir=""):
    _require_interp(); _require_wx()
    dlg = wx.DirDialog(_top_parent(), "Choose directory",
                       defaultPath=as_str(default_dir))
    p = dlg.GetPath() if dlg.ShowModal() == wx.ID_OK else ""
    dlg.Destroy()
    return p


def colourDialog(initial=(0, 0, 0), cb=NULL):
    _require_interp(); _require_wx()
    try:
        c = wx.Colour(int(initial[0]), int(initial[1]), int(initial[2])) \
            if isinstance(initial, (list, tuple)) else wx.Colour(0, 0, 0)
    except Exception:
        c = wx.Colour(0, 0, 0)
    data = wx.ColourData()
    data.SetColour(c)
    dlg = wx.ColourDialog(_top_parent(), data)
    if dlg.ShowModal() == wx.ID_OK:
        col = dlg.GetColourData().GetColour()
        dlg.Destroy()
        result = MSMap({"r": col.Red(), "g": col.Green(), "b": col.Blue()})
        if cb is not NULL and cb is not None:
            _invoke_callback(cb, result)
        return result
    dlg.Destroy()
    return NULL


def fontDialog(initial=NULL, cb=NULL):
    _require_interp(); _require_wx()
    dlg = wx.FontDialog(_top_parent(), wx.FontData())
    if dlg.ShowModal() == wx.ID_OK:
        f = dlg.GetFontData().GetChosenFont()
        dlg.Destroy()
        result = MSMap({"face": f.GetFaceName(),
                        "pointSize": f.GetPointSize(),
                        "bold": 1 if f.GetWeight() > _FONTWEIGHT_NORMAL else 0,
                        "italic": 1 if f.GetStyle() == _FONTSTYLE_ITALIC else 0})
        if cb is not NULL and cb is not None:
            _invoke_callback(cb, result)
        return result
    dlg.Destroy()
    return NULL


# ===========================================================================
# Introspection
# ===========================================================================

def widgets():
    return MSList([
        "frame", "dialog", "panel", "scrolledWindow",
        "label", "staticLine", "button", "toggleButton",
        "textField", "multilineText", "richText", "searchCtrl",
        "listBox", "listCtrl", "treeCtrl", "choice", "comboBox",
        "checkBox", "radioButton", "slider", "spinCtrl",
        "gauge", "progressBar", "notebook", "tabs", "splitter",
        "image", "bitmap", "htmlWindow", "hyperlink",
        "calendar", "datePicker", "colourPicker", "fontPicker",
        "dirPicker", "filePicker",
        "menuBar", "menu", "toolBar", "statusBar",
        "boxSizer", "gridSizer", "flexGridSizer",
        "webView", "timePicker", "scintillaEditor",
        "grid", "spreadsheet", "markdownView",
    ])


# ---------------------------------------------------------------------------
# Public DPI helpers
# ---------------------------------------------------------------------------

def dpiInfo():
    info = MSMap()
    info["scale"] = getScale()
    info["dpi"] = int(round(96 * getScale()))
    if _WX_AVAILABLE:
        try:
            w, h = wx.GetDisplaySize()
            info["width"] = w
            info["height"] = h
        except Exception:
            pass
    return info


# ===========================================================================
# Factory error wrapping
# ===========================================================================
#
# Every widget/sizer/dialog factory is wrapped so that:
#   * a missing wxPython raises a uniform E_GUI that names the widget the user
#     tried to create (gui.frame() -> "...while calling gui.frame...");
#   * any other exception raised while building the widget (a wx-level fault,
#     a bad argument, ...) is re-raised as a GUIError with the factory name as
#     context, instead of bubbling up as a raw Python traceback.
#
# ``widgets`` and ``dpiInfo`` are intentionally NOT wrapped: they are
# wx-optional and must stay callable on a wx-less host.


def _wrap_factory(name, fn):
    """Return a wrapper around ``fn`` that gives uniform GUI errors."""
    @functools.wraps(fn)
    def wrapper(*args, **kw):
        _require_interp()
        _require_wx(name)
        try:
            return fn(*args, **kw)
        except GUIError:
            raise
        except MiniScriptError:
            raise
        except Exception as e:
            raise GUIError("{}: {}".format(name, e), hint=_install_hint())
    return wrapper


for _fname in (
    "app", "frame", "dialog", "panel", "scrolledWindow", "label",
    "staticLine", "button", "toggleButton", "textField", "multilineText",
    "richText", "searchCtrl", "listBox", "listCtrl", "treeCtrl", "choice",
    "comboBox", "checkBox", "radioButton", "slider", "spinCtrl", "gauge",
    "progressBar", "notebook", "tabs", "splitter", "image", "bitmap",
    "htmlWindow", "hyperlink", "calendar", "datePicker", "colourPicker",
    "fontPicker", "dirPicker", "filePicker", "menuBar", "menu", "toolBar",
    "statusBar", "boxSizer", "gridSizer", "flexGridSizer", "messageBox",
    "errorBox", "confirmBox", "choiceBox", "inputBox", "fileOpen", "fileSave", "dirOpen",
    "colourDialog", "fontDialog",
    "webView", "timePicker", "scintillaEditor",
    "grid", "spreadsheet", "markdownView",
):
    if _fname in globals():
        globals()[_fname] = _wrap_factory(_fname, globals()[_fname])


# ===========================================================================
# Spacing constants (DPI-scaled)
# ===========================================================================

PAD_S = 4
PAD_M = 8
PAD_L = 16
GAP   = 12


# ===========================================================================
# Sizer flag constants
# ===========================================================================

# Sizer proportion (not a wx flag -- the same in every engine):
# gui.NONE keeps the widget at its natural size along the sizer's major
# axis; gui.STRETCH shares the remaining space (proportion 1).
NONE                  = 0
STRETCH               = 1

EXPAND                = 0x0001
ALL                   = 0x0004 | 0x0008 | 0x0010 | 0x0020
LEFT                  = 0x0004
RIGHT                 = 0x0008
TOP                   = 0x0010
BOTTOM                = 0x0020
CENTER                = 0x0200
ALIGN_CENTER          = 0x0200
ALIGN_CENTER_VERTICAL = 0x0100
ALIGN_LEFT            = 0x0400
ALIGN_RIGHT           = 0x0800
ALIGN_TOP             = 0x1000
ALIGN_BOTTOM          = 0x2000
GROW                  = 0x1000 | 0x2000
SHAPED                = 0x4000
FIXED                 = 0x8000
BORDER_DEFAULT        = 0x0000
BORDER_NONE           = 0x0040


# Side-bit mask used by MSSizer.add's border default (see above).
_SIDE_FLAGS = LEFT | RIGHT | TOP | BOTTOM


if _WX_AVAILABLE:
    try:
        EXPAND                = wx.EXPAND
        ALL                   = wx.ALL
        LEFT                  = wx.LEFT
        RIGHT                 = wx.RIGHT
        TOP                   = wx.TOP
        BOTTOM                = wx.BOTTOM
        CENTER                = wx.CENTER
        ALIGN_CENTER          = wx.ALIGN_CENTER
        ALIGN_CENTER_VERTICAL = wx.ALIGN_CENTER_VERTICAL
        ALIGN_LEFT            = wx.ALIGN_LEFT
        ALIGN_RIGHT           = wx.ALIGN_RIGHT
        ALIGN_TOP             = wx.ALIGN_TOP
        ALIGN_BOTTOM          = wx.ALIGN_BOTTOM
        GROW                  = wx.GROW
        SHAPED                = wx.SHAPED
        FIXED                 = wx.FIXED
        BORDER_DEFAULT        = wx.BORDER_DEFAULT
        BORDER_NONE           = wx.BORDER_NONE
    except Exception:
        pass


# ===========================================================================
# Populate the wrapper class map
# ===========================================================================

_WRAP_BY_CLASS = {
    "Frame":        MSFrame,
    "Dialog":       MSDialog,
    "Panel":        MSPanel,
    "Button":       MSButton,
    "ToggleButton": MSToggleButton,
    "StaticText":   MSLabel,
    "TextCtrl":     MSTextField,
    "ListBox":      MSListBox,
    "ListCtrl":     MSListCtrl,
    "Choice":       MSChoice,
    "ComboBox":     MSComboBox,
    "CheckBox":     MSCheckBox,
    "RadioButton":  MSRadioButton,
    "Slider":       MSSlider,
    "SpinCtrl":     MSSpinCtrl,
    "Gauge":        MSGauge,
    "TreeCtrl":     MSTreeCtrl,
    "Notebook":     MSNoteBook,
    "SplitterWindow": MSSplitter,
    "ScrolledWindow": MSScrolledWindow,
    "StaticBitmap": MSBitmap,
    "StaticLine":   MSStaticLine,
    "Menu":         MSMenu,
    "RichTextCtrl": MSRichText,
    "SearchCtrl":   MSSearchCtrl,
    "DatePickerCtrl": MSDatePicker,
    "WebView":      MSWebView,
    "TimePickerCtrl": MSTimePicker,
    "StyledTextCtrl": MSScintilla,
    "Grid":         MSGrid,
}