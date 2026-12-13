"""gui_idehelper.py -- Scintilla code editor with MiniScript syntax highlighting.

Provides :class:`ScintillaCodeEditor`, a thin wrapper around
``wx.stc.StyledTextCtrl`` that colours MiniScript source using a *container
lexer* (``STC_LEX_CONTAINER``) driven by a hand-written tokenizer.  Unlike the
stock Python Scintilla lexer (which the old ``MSScintilla`` used), it handles
MiniScript's ``//`` line comments and ``"..."`` strings (with ``""`` doubling
and backslash escapes), and distinguishes four identifier classes:

  * **core syntax**   -- keywords (``if``/``else``/``for``/...) and operators
  * **inbuilts**      -- the 100+ MiniScript stdlib functions (``print``/``len``/``range``/...)
  * **gui api**       -- ``gui`` module factories (``frame``/``button``/...) and
                         widget methods (``setTitle``/``addTool``/...).  Methods
                         are coloured only *after a dot*, so plain variables
                         named like common methods (``add``/``clear``/``count``)
                         are not tinted.
  * **imported-module api** -- public names of modules brought in by
                         ``import "X"`` / ``from "X" import ...`` / ``pyimport("X")``,
                         introspected at runtime and cached per module.

Usage from Python::

    import wx.stc, gui_idehelper
    stc = wx.stc.StyledTextCtrl(parent)
    editor = gui_idehelper.ScintillaCodeEditor(stc)
    editor.setText('print "hello"')

or retrofit an existing control::

    gui_idehelper.apply_miniscript_highlighting(stc)

The tokenizer (:func:`tokenize_miniscript`) and the module-API collector
(:func:`collect_module_api`) are pure functions and work without wxPython --
they are unit-tested in ``scripts/test_idehelper.py``.
"""

import re
import sys

# wx / wx.stc are imported lazily so the tokenizer and collector (pure
# functions) can be imported and tested on a host without wxPython.
_WX = None


def _wx_mod():
    """Return (wx, wx.stc), importing them on first use."""
    global _WX
    if _WX is None:
        import wx as _w
        import wx.stc as _s
        _WX = (_w, _s)
    return _WX


# ---------------------------------------------------------------------------
# Style bytes -- indices into the Scintilla style table (0..31 are user styles
# for the container lexer).
# ---------------------------------------------------------------------------
STYLE_DEFAULT     = 0
STYLE_COMMENT     = 1
STYLE_STRING      = 2
STYLE_NUMBER      = 3
STYLE_KEYWORD     = 4   # core syntax
STYLE_BUILTIN     = 5   # stdlib functions
STYLE_GUI_API     = 6   # gui factories + widget methods
STYLE_MODULE_API  = 7   # names from imported modules
STYLE_OPERATOR    = 8
STYLE_IDENTIFIER  = 9

# Foreground / background / bold / italic for each style byte.
_STYLE_SPECS = [
    # (style,        fore,     back,      bold,  italic)
    (STYLE_DEFAULT,    "#222222", "#ffffff", False, False),
    (STYLE_COMMENT,    "#808080", None,      False, True),
    (STYLE_STRING,     "#a31515", None,      False, False),
    (STYLE_NUMBER,     "#0066cc", None,      False, False),
    (STYLE_KEYWORD,    "#0000ff", None,      True,  False),
    (STYLE_BUILTIN,    "#7a3e9d", None,      True,  False),
    (STYLE_GUI_API,    "#267f99", None,      True,  False),
    (STYLE_MODULE_API, "#09885a", None,      True,  False),
    (STYLE_OPERATOR,   "#666666", None,      False, False),
    (STYLE_IDENTIFIER, "#222222", None,      False, False),
]


# ---------------------------------------------------------------------------
# Core syntax -- keywords and operators, taken straight from miniscript.py.
# ---------------------------------------------------------------------------
MINISCRIPT_KEYWORDS = frozenset({
    "break", "continue", "else", "end", "for", "function", "if", "in",
    "isa", "new", "null", "then", "repeat", "return", "while",
    "and", "or", "not", "true", "false",
    "import", "from", "as",
})

TWO_CHAR_OPS = frozenset({
    "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "^=",
})
ONE_CHAR_OPS = frozenset("+-*/%^()[]{},:.=<>@;")


# ---------------------------------------------------------------------------
# Inbuilts -- the MiniScript stdlib functions registered in miniscript.py.
# ---------------------------------------------------------------------------
MINISCRIPT_BUILTINS = frozenset("""
abs acos asin bitAnd bitOr bitXor ceil char code
colorBgBlack colorBgBlue colorBgBrightBlack colorBgBrightBlue colorBgBrightCyan
colorBgBrightGreen colorBgBrightMagenta colorBgBrightRed colorBgBrightWhite
colorBgBrightYellow colorBgCyan colorBgGreen colorBgMagenta colorBgRed
colorBgRgb colorBgWhite colorBgYellow colorBlack colorBlink colorBlue colorBold
colorBrightBlack colorBrightBlue colorBrightCyan colorBrightGreen
colorBrightMagenta colorBrightRed colorBrightWhite colorBrightYellow colorCyan
colorDim colorFgRgb colorGreen colorHidden colorMagenta colorRed colorReset
colorReverse colorUnderline colorWhite colorYellow cos fileRead fileWrite floor
funcRef hasIndex hash indexOf indexes input insert intrinsics join len list log
lower map number pi pop pow print pull push pyimport range refEquals remove
replace rnd round shuffle sign sin slice sort split sqrt stackTrace str string
sum tan time toString upper val values version wait yield
""".split())


# ---------------------------------------------------------------------------
# gui API -- factories (called as bare names after `import gui`) and widget
# methods (called after a dot).  Derived from gui.py's public surface.
# ---------------------------------------------------------------------------
GUI_FACTORIES = frozenset("""
 ALIGN_BOTTOM ALIGN_CENTER ALIGN_CENTER_VERTICAL ALIGN_LEFT ALIGN_RIGHT
 ALIGN_TOP ALL BORDER_DEFAULT BORDER_NONE BOTTOM CENTER EXPAND FIXED GAP GROW
 LEFT PAD_L PAD_M PAD_S RIGHT SCALE SHAPED TOP app bitmap boxSizer button
 calendar checkBox choice choiceBox colourDialog colourPicker comboBox confirmBox
 datePicker dialog dirOpen dirPicker dpiInfo errorBox fileOpen filePicker
 fileSave flexGridSizer fontDialog fontPicker frame gauge getScale grid
 gridSizer htmlWindow hyperlink image inputBox label listBox listCtrl
 markdownView menu menuBar messageBox multilineText notebook panel
 progressBar radioButton richText scaled_px scintillaEditor scrolledWindow
 searchCtrl setScaleOverride slider spinCtrl splitter spreadsheet staticLine
 statusBar tabs textField timePicker toggleButton toolBar treeCtrl webView
 widgets
""".split())

GUI_METHODS = frozenset("""
 add addCheckTool addColumn addItem addMenu addPage addRow addSeparator
 addSpacer addStretchSpacer addSubMenu addTool appendCol appendItem
 appendItems appendLine appendMarkdown appendPage appendRow appendText
 applyBold applyItalic applyMiniScriptHighlight applyUnderline bind callAfter
 canGoBack canGoForward center checkItem clear clearAll close collapseAll
 createStatusBar delete deleteCol deleteRow destroy disable enable enableItem
 enableTool endModal exit expandAll fit focus getBitmap getCell getCellValue
 getColLabel getColour getCols getColumnCount getCount getDate
 getDescriptiveText getHeightLock getInsertionPoint getItems getLabel
 getLineCount getLineText getMarkdown getName getPageCount getPageTitle
 getParent getPath getPosition getRange getReadOnly getRowCount getRowLabel
 getRows getSashPosition getSelectedFont getSelectedRow getSelectedValue
 getSelection getSelectionRange getSize getString getStyle getText getTitle
 getToolState getURL getValue goBack goForward gotoLine hide iconize id
 insertRow isChecked isEditable isEnabled isIndeterminate isShown isVertical
 layout loadFile loadFromMap loadURL maximize on onActivate onCancel
 onCellChange onCellSelect onChange onChanged onClick onClose onColumnClick
 onDoubleClick onDpiChanged onEnter onIdle onLoaded onNavigate onResize
 onSearch onSelect pulse quit refresh reload removePage restore run runScript
 scrollToLine selectAll selectRow setBackground setBackgroundColour setBitmap
 setCell setCellColour setCellTextColour setColFormatFloat setColFormatNumber
 setColLabel setColSize setColour setDate setDescriptiveText setEditable
 setEnabled setFont setFontSize setForeground setGridLineColour setHeightLock
 setHtml setIndeterminate setInsertionPoint setLabel setLexer setLineNumbers
 setLineText setMarkdown setMaxLength setMaxSize setMenuBar setMinSize
 setName setPage setPageTitle setPanel setPosition setRange setReadOnly
 setRowLabel setRowSize setSashPosition setScaleMode setScrollRate
 setSelection setSelectionRange setSize setSizer setStatusText setTabWidth
 setText setTextColor setTitle setToolBar setToolBitmapSize setTooltip
 setValue setWrap show showCancelButton showColLabels showModal showRowLabels
 showSearchButton splitHorizontally splitVertically stop toHtml toMap
 toggleTool unbind yield_
""".split())


# ---------------------------------------------------------------------------
# Module-API collector -- scan import / from...import / pyimport statements.
# ---------------------------------------------------------------------------
_MODULE_CACHE = {}


def _module_public_names(modname):
    """Return the public (non-underscore) attribute names of a Python module,
    imported by dotted name.  Cached per module; failures return an empty set
    (e.g. a ``.ms`` MiniScript module that isn't a Python import)."""
    if modname in _MODULE_CACHE:
        return _MODULE_CACHE[modname]
    names = set()
    try:
        import importlib
        mod = importlib.import_module(modname)
        for n in dir(mod):
            if not n.startswith("_"):
                names.add(n)
    except Exception:
        pass
    _MODULE_CACHE[modname] = names
    return names


def _parse_imported_names(spec):
    """``'a, b as c, d'`` -> ``{'a','b','c','d'}``; strip ``//`` comments."""
    out = set()
    for part in spec.split(","):
        part = part.split("//", 1)[0].strip()
        if not part:
            continue
        if " as " in part:
            bits = part.split(" as ")
            out.add(bits[0].strip())
            out.add(bits[-1].strip())
        else:
            out.add(part)
    return out


_IMPORT_RE = re.compile(r'import\s+(?:"([^"]+)"|([A-Za-z_][\w.]*))')
_FROM_RE = re.compile(
    r'from\s+(?:"([^"]+)"|([A-Za-z_][\w.]*))\s+import\s+(.+)')
_PYIMPORT_RE = re.compile(r'\bpyimport\s*\(\s*"([^"]+)"\s*\)')
_IMPORT_LINE_RE = re.compile(
    r'^.*(?:\bimport\b|\bpyimport\b).*$', re.MULTILINE)


def collect_module_api(text):
    """Return the set of names an IDE should treat as imported-module API.

    Covers ``import "X"``, ``import X``, ``from "X" import a, b as c`` and
    ``pyimport("X")``.  ``gui`` is skipped here -- its names come from the
    static :data:`GUI_FACTORIES` / :data:`GUI_METHODS` sets.  Module imports
    are cached, so repeated calls are cheap.
    """
    names = set()
    for line in text.splitlines():
        s = line.split("//", 1)[0].strip()
        if not s:
            continue
        m = _FROM_RE.match(s)
        if m:
            mod = m.group(1) or m.group(2)
            names |= _parse_imported_names(m.group(3))
            if mod and mod != "gui":
                names |= _module_public_names(mod)
            continue
        m = _IMPORT_RE.match(s)
        if m:
            mod = m.group(1) or m.group(2)
            if mod:
                # the namespace name itself is bound bare (e.g. `gui`, `math`)
                names.add(mod.split(".")[-1])
                if mod != "gui":  # gui's members come from the static sets
                    names |= _module_public_names(mod)
            continue
        m = _PYIMPORT_RE.search(s)
        if m:
            names |= _module_public_names(m.group(1))
    return names


# ---------------------------------------------------------------------------
# Tokenizer -- pure function, no wx.  Yields (start, length, style_byte).
# ---------------------------------------------------------------------------
def _is_ident_start(c):
    return c == "_" or (c.isalpha() and c.isascii())


def _is_ident_part(c):
    return c == "_" or (c.isalnum() and c.isascii())


# Master token pattern.  Alternatives are ordered so the first match wins,
# mirroring the original character-by-character scanner exactly:
#   whitespace -> // comment -> "..." string -> number -> identifier
#   -> two-char operator -> one-char operator; anything else falls through
#   as a default-styled character.
_TOKEN_RE = re.compile(
    r'(?P<ws>[ \t\r\n]+)'
    r'|(?P<comment>//[^\n]*)'
    r'|(?P<string>"(?:[^"\\\n\r]|\\.|"")*"?)'
    r'|(?P<number>\d+(?:\.\d+)?)'
    r'|(?P<ident>[A-Za-z_][A-Za-z0-9_]*)'
    r'|(?P<op2>==|!=|<=|>=|\+=|-=|\*=|/=|%=|\^=)'
    r'|(?P<op1>[+\-*/%^()\[\]{}\,:.=<>@;])'
)


def tokenize_miniscript(text, keywords=MINISCRIPT_KEYWORDS,
                        builtins=MINISCRIPT_BUILTINS,
                        gui_factories=GUI_FACTORIES,
                        gui_methods=GUI_METHODS,
                        module_api=frozenset()):
    """Tokenize MiniScript source into ``(start, length, style)`` triples.

    Member accesses (an identifier following a ``.``) are coloured as gui
    methods or module members; bare names are coloured as keywords / builtins
    / gui factories / module names.  This keeps plain variables named like
    common gui methods (``add`` / ``clear`` / ``count``) from being tinted.

    The scan is regex-driven (one C-level match per token) instead of a
    per-character Python loop -- several times faster on typical sources,
    with identical token boundaries and after-dot behaviour.
    """
    after_dot = False
    pos = 0
    for m in _TOKEN_RE.finditer(text):
        start = m.start()
        if start > pos:
            # Characters no alternative matched (e.g. a lone '$') -- same as
            # the scanner's "anything else" branch: default, reset after_dot.
            for k in range(pos, start):
                yield (k, 1, STYLE_DEFAULT)
            after_dot = False
        pos = m.end()
        kind = m.lastgroup
        if kind == "ws":
            # whitespace keeps after_dot: `f . setTitle` still styles the
            # member name (matching the original scanner).
            yield (start, pos - start, STYLE_DEFAULT)
            continue
        if kind == "comment":
            yield (start, pos - start, STYLE_COMMENT)
            continue
        if kind == "string":
            yield (start, pos - start, STYLE_STRING)
            after_dot = False
            continue
        if kind == "number":
            yield (start, pos - start, STYLE_NUMBER)
            after_dot = False
            continue
        if kind == "ident":
            word = m.group()
            if after_dot:
                # `gui.frame`, `f.setTitle`, `math.sqrt` -- member accesses.
                # gui factories are reached via the `gui.` namespace, so they
                # are coloured here too; bare `frame`/`label` variables are not.
                if word in gui_methods or word in gui_factories:
                    st = STYLE_GUI_API
                elif word in module_api:
                    st = STYLE_MODULE_API
                else:
                    st = STYLE_IDENTIFIER
            else:
                if word in keywords:
                    st = STYLE_KEYWORD
                elif word in builtins:
                    st = STYLE_BUILTIN
                elif word in module_api:
                    st = STYLE_MODULE_API
                else:
                    st = STYLE_IDENTIFIER
            yield (start, pos - start, st)
            after_dot = False
            continue
        # op2 / op1
        yield (start, pos - start, STYLE_OPERATOR)
        after_dot = (kind == "op1" and text[start] == ".")
    if pos < len(text):
        for k in range(pos, len(text)):
            yield (k, 1, STYLE_DEFAULT)


# ---------------------------------------------------------------------------
# The editor class.
# ---------------------------------------------------------------------------
class ScintillaCodeEditor:
    """A MiniScript code editor backed by ``wx.stc.StyledTextCtrl``.

    Construct with an existing ``StyledTextCtrl``, or use
    :meth:`create` to build both.  The container lexer is driven by
    :func:`tokenize_miniscript` via ``EVT_STC_STYLENEEDED``.
    """

    def __init__(self, stc):
        wx, stc_mod = _wx_mod()
        self._wx = stc
        self._module_api = frozenset()
        self._import_hash = None
        self._configure()

    @classmethod
    def create(cls, parent, text=""):
        """Build a ``wx.stc.StyledTextCtrl`` under *parent* and wrap it."""
        wx, stc_mod = _wx_mod()
        editor = cls(stc_mod.StyledTextCtrl(parent))
        if text:
            editor.setText(text)
        return editor

    # -- setup ---------------------------------------------------------------
    def _configure(self):
        stc = self._wx
        wx, stc_mod = _wx_mod()
        try:
            stc.SetLexer(stc_mod.STC_LEX_CONTAINER)
            self._setup_styles()
            stc.Bind(stc_mod.EVT_STC_STYLENEEDED, self._on_style_needed)
            stc.SetTabWidth(4)
            stc.SetUseTabs(False)
            stc.SetIndent(4)
            stc.SetMarginType(0, stc_mod.STC_MARGIN_NUMBER)
            stc.SetMarginWidth(0, 40)
            stc.SetSelBackground(True, wx.Colour("#cfe8ff"))
        except Exception as e:
            sys.stderr.write("ScintillaCodeEditor configure: {}\n".format(e))

    def _setup_styles(self):
        stc = self._wx
        wx, _ = _wx_mod()
        try:
            mono = wx.Font(wx.FontInfo(13).Family(wx.FONTFAMILY_MODERN))
        except Exception:
            mono = wx.Font(13, wx.FONTFAMILY_MODERN, wx.FONTSTYLE_NORMAL,
                           wx.FONTWEIGHT_NORMAL)

        def style(num, fore, back, bold, italic):
            stc.StyleSetFont(num, mono)
            stc.StyleSetForeground(num, wx.Colour(fore))
            if back:
                stc.StyleSetBackground(num, wx.Colour(back))
            if bold:
                stc.StyleSetBold(num, True)
            if italic:
                stc.StyleSetItalic(num, True)

        stc.StyleClearAll()  # propagate default to every style, then override
        for spec in _STYLE_SPECS:
            style(*spec)

    # -- text ----------------------------------------------------------------
    def setText(self, text):
        self._wx.SetText(text if isinstance(text, str) else str(text))
        self._import_hash = None
        self._refresh_module_api(force=True)

    def getText(self):
        try:
            return self._wx.GetText()
        except Exception:
            return ""

    def appendText(self, text):
        try:
            self._wx.AppendText(text)
        except Exception:
            pass

    def setReadOnly(self, flag):
        try:
            self._wx.SetReadOnly(bool(flag))
        except Exception:
            pass

    def setTabWidth(self, n):
        try:
            self._wx.SetTabWidth(int(n))
        except Exception:
            pass

    def setLineNumbers(self, flag):
        try:
            stc = self._wx
            _, stc_mod = _wx_mod()
            if flag:
                stc.SetMarginType(0, stc_mod.STC_MARGIN_NUMBER)
                stc.SetMarginWidth(0, 40)
            else:
                stc.SetMarginWidth(0, 0)
        except Exception:
            pass

    def gotoLine(self, line):
        try:
            self._wx.GotoLine(int(line))
        except Exception:
            pass

    def getLineCount(self):
        try:
            return self._wx.GetLineCount()
        except Exception:
            return 0

    # -- module api ----------------------------------------------------------
    def _import_signature(self):
        try:
            text = self._wx.GetText()
        except Exception:
            return ""
        return "\n".join(_IMPORT_LINE_RE.findall(text))

    def _refresh_module_api(self, force=False):
        sig = self._import_signature()
        h = hash(sig)
        if not force and h == self._import_hash:
            return
        self._import_hash = h
        self._module_api = collect_module_api(self._wx.GetText() or "")
        try:
            self._wx.Colourise(0, -1)  # restyle with the new keyword set
        except Exception:
            pass

    # -- styling -------------------------------------------------------------
    def _on_style_needed(self, event):
        """Re-tokenize the whole document on each style-needed request.

        MiniScript has no multi-line tokens (comments and strings end at the
        line break), so whole-document styling is correct; for typical
        notepad-sized files it is also fast.  Re-entry is guarded by the
        import-signature hash so a refresh never loops.
        """
        self._refresh_module_api()
        try:
            text = self._wx.GetText()
            self._apply_tokens(0, text)
        except Exception as e:
            sys.stderr.write("ScintillaCodeEditor style: {}\n".format(e))

    def _apply_tokens(self, start_pos, text):
        stc = self._wx
        try:
            stc.StartStyling(start_pos)
        except TypeError:
            stc.StartStyling(start_pos, 0xff)
        # Batch adjacent same-style tokens into one SetStyling call -- the
        # Scintilla round-trip dominates styling cost, and whitespace plus
        # plain identifiers share STYLE_DEFAULT, so batching typically
        # removes well over half the calls.
        run_style = -1
        run_len = 0
        for _pos, length, st in tokenize_miniscript(
                text, MINISCRIPT_KEYWORDS, MINISCRIPT_BUILTINS,
                GUI_FACTORIES, GUI_METHODS, self._module_api):
            if st == run_style:
                run_len += length
                continue
            if run_len:
                try:
                    stc.SetStyling(run_len, run_style)
                except Exception:
                    return
            run_style, run_len = st, length
        if run_len:
            try:
                stc.SetStyling(run_len, run_style)
            except Exception:
                pass

    def colouriseAll(self):
        """Force-restyling the whole document (e.g. after changing the text
        programmatically)."""
        try:
            self._wx.Colourise(0, -1)
        except Exception:
            pass


# ---------------------------------------------------------------------------
# Retrofit helper -- attach the MiniScript highlighter to an existing stc.
# ---------------------------------------------------------------------------
def apply_miniscript_highlighting(stc):
    """Configure an existing ``wx.stc.StyledTextCtrl`` as a MiniScript editor
    and return the :class:`ScintillaCodeEditor` driving it."""
    return ScintillaCodeEditor(stc)
