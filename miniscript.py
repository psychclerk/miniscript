### PATCH_GUI:pyimport-errors ###
### PATCH:cli-pretty ###
### PATCH:eval-dispatch ###
### PATCH:run-enrich ###
### PATCH:lexer-ident ###
### PATCH:frame-get ###
### PATCH:display ###
### PATCH:format-number ###
### PATCH:nsref-repr ###
### PATCH:pyobj-repr ###
### PATCH:errors ###
"""miniscript.py -- a single-file MiniScript interpreter with Python interop.

This is the monolithic build of the ``miniscript`` package: every module
(errors, values, lexer, ast_nodes, parser, interop, intrinsics, evaluator) is
inlined into one self-contained file with no external project dependencies --
only the Python 3 standard library.

Usage
-----
Run a program::

    python miniscript.py program.ms
    python miniscript.py -e 'print 2+2'
    python miniscript.py -            # read a program from stdin
    python miniscript.py              # REPL

Use as a library::

    from miniscript import Interpreter, evaluate, to_python, from_python

    interp = Interpreter()
    interp.set_global("greet", lambda name: "Hello, " + name + "!")
    interp.run('print greet("World")')

Public API
----------
Interpreter, evaluate, to_python, from_python, register_module, pyimport,
NULL, MSList, MSMap, MSFunction, MSIntrinsic, TypeMarker, NamespaceRef,
PythonObject, NUMBER_TYPE, STRING_TYPE, LIST_TYPE, MAP_TYPE, FUNCTION_TYPE,
Frame, display, code_form, format_number, truth, ms_eq, type_name,
MiniScriptError, LexerError, ParseError, RuntimeErr,
BreakSignal, ContinueSignal, ReturnSignal.
"""

import sys as _sys
import re as _re

# When this file is run as a script (``python miniscript.py``) it is loaded
# under the module name ``__main__``.  Auxiliary modules imported by user
# programs -- e.g. gui.py does ``from miniscript import RuntimeErr`` -- would
# otherwise import a *second* copy of this monolith under the name
# ``miniscript``, producing two distinct RuntimeErr/MiniScriptError classes.
# That breaks exception identity: a GUIError raised in gui.py would not be
# caught by this evaluator's ``except MiniScriptError``, so it would be
# re-wrapped (losing error_code/hint and gaining a spurious ``name: `` prefix).
# Alias the two names so ``import miniscript`` resolves to this very module.
if __name__ == "__main__" and "miniscript" not in _sys.modules:
    _sys.modules["miniscript"] = _sys.modules[__name__]

# The original modules reference ast_nodes as ``A`` and intrinsics as ``I``.
# In this single-file build both names live in this module's own globals, so
# alias them to the module object itself; attribute lookups (A.Num, I.INTRINSICS)
# resolve lazily at call time, by which point every class/function is defined.
A = I = _sys.modules[__name__]


# ======================================================================
# === errors.py
# ======================================================================
"""Exception types raised by the MiniScript interpreter.

These mirror the error categories in the reference implementation
(lexical, compile-time, and runtime), and each carries a line number
and message so callers can report them nicely.
"""

class MiniScriptError(Exception):
    """Base class for all errors raised by this implementation."""

    def __init__(self, message, line=None, column=None, source_lines=None,
                 error_code=None, hint=None, stack=None):
        super().__init__(message)
        self.message = message
        self.line = line
        self.column = column
        self.source_lines = source_lines
        self.error_code = error_code
        self.hint = hint
        self.stack = stack or []

    def format_pretty(self, filename="<input>", color=False):
        """Human-readable multi-line error report with snippet + caret.

        When ``color`` is true, ANSI escapes colour the location and
        ``error`` marker red, the source snippet dim, the caret green and
        the ``hint:`` line cyan -- for terminal output.  With ``color``
        false (the default) the report is plain text, so library callers
        and piped output are unaffected.
        """
        if color:
            RED, GREEN, CYAN, DIM, R = (
                "\x1b[31m", "\x1b[32m", "\x1b[36m", "\x1b[2m", "\x1b[0m")
        else:
            RED = GREEN = CYAN = DIM = R = ""
        parts = []
        loc = filename
        if self.line is not None:
            loc += ":{}".format(self.line)
            if self.column is not None:
                loc += ":{}".format(self.column)
        code_tag = " [{}]".format(self.error_code) if self.error_code else ""
        parts.append("{}{}: error{}{}: {}".format(RED, loc, code_tag, R, self.message))

        if self.source_lines and self.line is not None:
            idx = self.line - 1
            if 0 <= idx < len(self.source_lines):
                src = self.source_lines[idx].rstrip("\n")
                parts.append("    {}{}{}".format(DIM, src, R))
                if self.column is not None:
                    prefix = src[:self.column - 1].replace("\t", "    ")
                    parts.append("    " + GREEN + " " * len(prefix) + "^" + R)

        for entry in reversed(self.stack):
            if isinstance(entry, tuple) and len(entry) == 2:
                fn, ln = entry
                parts.append("  {}in {} (line {}){}".format(DIM, fn, ln, R))
            else:
                parts.append("  {}in {}{}".format(DIM, entry, R))
        if self.hint:
            parts.append("{}hint:{} {}".format(CYAN, R, self.hint))
        return "\n".join(parts)

    def __str__(self):
        if self.line is not None:
            return "Line {}: {}".format(self.line, self.message)
        return self.message


class LexerError(MiniScriptError):
    """Raised when the source text cannot be tokenised."""


class ParseError(MiniScriptError):
    """Raised when the token stream does not form a valid program."""


class RuntimeErr(MiniScriptError):
    """Raised for runtime faults (undefined identifier, bad index, ...)."""


# Control-flow signals.  These are not errors; they are used internally to
# unwind the evaluator when ``break``, ``continue`` or ``return`` execute.
class BreakSignal(Exception):
    pass


class ContinueSignal(Exception):
    pass


class ReturnSignal(Exception):
    def __init__(self, value):
        self.value = value

# ======================================================================
# === values.py
# ======================================================================
"""MiniScript runtime value types and the helpers that format and compare them.

Values are represented with a mix of Python natives and a few small classes:

* numbers  -> Python ``int`` / ``float`` (``true`` is 1, ``false`` is 0)
* strings  -> Python ``str``
* ``null`` -> the ``NULL`` singleton
* lists    -> :class:`MSList` (a ``list`` subclass, so identity is preserved)
* maps     -> :class:`MSMap` (a ``dict`` subclass; ``__isa`` is an ordinary key)
* functions-> :class:`MSFunction` (user functions) / :class:`MSIntrinsic`
* type markers for ``number``/``string``/``list``/``map``/``function``
* namespace refs for ``locals``/``outer``/``globals``

The formatting functions (:func:`format_number`, :func:`display`,
:func:`code_form`) reproduce the reference implementation's output exactly:
integers print as integers, very large/small non-integers use ``E6`` form,
everything else uses up to six decimal places; strings are unquoted at the
top level (``print``/``str``) but quoted when nested inside a list or map.
"""

import math

# ---------------------------------------------------------------------------
# null
# ---------------------------------------------------------------------------

class _Null:
    __slots__ = ()
    _instance = None

    def __new__(cls):
        if cls._instance is None:
            cls._instance = super().__new__(cls)
        return cls._instance

    def __repr__(self):
        return "NULL"

    def __bool__(self):
        return False

    def __hash__(self):
        return hash(None)

    def __eq__(self, other):
        return other is self or other is NULL

    def __ne__(self, other):
        return not (other is self or other is NULL)


NULL = _Null()


# ---------------------------------------------------------------------------
# lists and maps
# ---------------------------------------------------------------------------

class MSList(list):
    """A MiniScript list.  Subclasses ``list`` so identity and mutation work."""
    __slots__ = ()


class MSMap(dict):
    """A MiniScript map.  ``__isa`` is stored as a normal ``"__isa"`` key."""
    __slots__ = ()

    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)


# ---------------------------------------------------------------------------
# functions and intrinsics
# ---------------------------------------------------------------------------

class MSFunction:
    """A user-defined function literal.

    ``params`` is a list of ``(name, default_ast_or_None)``.  ``closure`` is
    the :class:`Frame` in which the function was defined (used as the outer
    scope when it is called).
    """
    __slots__ = ("params", "body", "closure", "name")

    def __init__(self, params, body, closure, name=None):
        self.params = params
        self.body = body
        self.closure = closure
        self.name = name


class MSIntrinsic:
    """A built-in function implemented in Python.

    ``self_style`` says whether the first positional argument is the receiver
    (``self``) -- true for methods like ``push``/``len`` that can be called
    both as ``x.push(5)`` and ``push(x, 5)``.  ``param_names`` and
    ``defaults`` describe the parameters *excluding* ``self``.  ``variadic``
    (used for Python interop wrappers) makes the intrinsic accept any number
    of positional arguments without an arity check.
    """
    __slots__ = ("name", "self_style", "param_names", "defaults", "impl", "variadic")

    def __init__(self, name, impl, param_names, defaults, self_style=False, variadic=False):
        self.name = name
        self.impl = impl
        self.param_names = param_names
        self.defaults = defaults
        self.self_style = self_style
        self.variadic = variadic

    @property
    def nparams(self):
        return len(self.param_names)


class TypeMarker:
    """One of the five built-in type objects (number/string/list/map/function)."""
    __slots__ = ("name")

    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return "<type {}>".format(self.name)


NUMBER_TYPE = TypeMarker("number")
STRING_TYPE = TypeMarker("string")
LIST_TYPE = TypeMarker("list")
MAP_TYPE = TypeMarker("map")
FUNCTION_TYPE = TypeMarker("function")


class NamespaceRef:
    """Result of evaluating the ``locals``/``outer``/``globals`` identifiers."""
    __slots__ = ("kind", "frame")

    def __init__(self, kind, frame):
        self.kind = kind        # 'locals', 'outer', or 'globals'
        self.frame = frame

    def __repr__(self):
        return "<namespace {}>".format(self.kind)


class PythonObject:
    """A transparent wrapper around a native Python object.

    Returned by ``import`` / ``pyimport`` and by :func:`from_python` for any
    Python value that is not a primitive (modules, classes, instances,
    callables).  The evaluator treats it specially: member access maps to
    ``getattr``, calling maps to ``__call__``, indexing maps to ``__getitem__``
    and ``for x in ...`` iterates the underlying object.  This is what makes
    ``import math; print math.sqrt(2)`` work seamlessly.
    """
    __slots__ = ("raw", "name")

    def __init__(self, raw, name=None):
        self.raw = raw
        if name:
            self.name = name
        else:
            self.name = getattr(raw, "__name__", None) or type(raw).__name__

    def __repr__(self):
        return "<python {}>".format(self.name)


# ---------------------------------------------------------------------------
# a frame (variable scope)
# ---------------------------------------------------------------------------

class Frame:
    """A variable scope.

    ``vars`` holds local bindings.  ``outer`` is the enclosing function's
    frame (lexical), or ``None`` for the global frame.  ``self_val`` is the
    bound ``self`` for method invocations (``None`` for plain calls).
    """
    __slots__ = ("vars", "outer", "self_val")

    def __init__(self, outer=None, self_val=NULL):
        self.vars = {}
        self.outer = outer
        self.self_val = self_val

    def get(self, name):
        # Fast path: local hit (covers global frame and most locals)
        v = self.vars.get(name, _NOT_FOUND)
        if v is not _NOT_FOUND:
            return v
        f = self.outer
        while f is not None:
            v = f.vars.get(name, _NOT_FOUND)
            if v is not _NOT_FOUND:
                return v
            f = f.outer
        return _NOT_FOUND

    def has(self, name):
        f = self
        while f is not None:
            if name in f.vars:
                return True
            f = f.outer
        return False

    def assign(self, name, value):
        """Assignment always writes to the current (local) frame."""
        self.vars[name] = value


_NOT_FOUND = object()


# ---------------------------------------------------------------------------
# number formatting (matches the reference ValNumber.ToString)
# ---------------------------------------------------------------------------

def format_number(n):
    """Format a Python number the way MiniScript prints it."""
    if isinstance(n, bool):
        return "1" if n else "0"
    if isinstance(n, int):
        return str(n)
    # float fast paths
    if n != n:                          # NaN without math.isnan call
        return "nan"
    if n == 0.0:
        return "0"
    if n % 1.0 == 0.0 and abs(n) < 1e15:
        return str(int(n))
    if n == float("inf"):
        return "Infinity"
    if n == float("-inf"):
        return "-Infinity"
    if n > 1e10 or n < -1e10 or (-1e-6 < n < 1e-6):
        return _format_exp(n)
    s = "%.6f" % n
    s = s.rstrip("0")
    if s[-1] == ".":
        s += "0"
    if s == "-0":
        s = "0"
    return s


def _format_exp(n):
    s = "{:.6e}".format(n)         # e.g. '1.230000e-09'
    mant, expstr = s.split("e")
    exp = int(expstr)
    sign = "+" if exp >= 0 else "-"
    result = "{}E{}{:03d}".format(mant, sign, abs(exp))
    result = result.replace("E-00", "E-0")
    return result


def _default_code(node):
    """Best-effort code form of a default-parameter expression."""
    if node is None:
        return ""
    if isinstance(node, A.Num):
        return format_number(node.value)
    if isinstance(node, A.Str):
        return '"' + node.value.replace('"', '""') + '"'
    if isinstance(node, A.NullLit):
        return "null"
    return "?"


def _function_code_form(fn):
    if isinstance(fn, MSFunction):
        parts = []
        for name, default in fn.params:
            if default is not None:
                parts.append("{}={}".format(name, _default_code(default)))
            else:
                parts.append(name)
        return "FUNCTION(" + ", ".join(parts) + ")"
    # MSIntrinsic
    parts = []
    for name, default in zip(fn.param_names, fn.defaults):
        if default is NULL:
            parts.append(name)
        else:
            parts.append("{}={}".format(name, code_form(default)))
    return "FUNCTION(" + ", ".join(parts) + ")"


# ---------------------------------------------------------------------------
# display / code form
# ---------------------------------------------------------------------------

def type_name(v):
    if v is NULL:
        return "null"
    if isinstance(v, bool):
        return "number"
    if isinstance(v, (int, float)):
        return "number"
    if isinstance(v, str):
        return "string"
    if isinstance(v, MSList):
        return "list"
    if isinstance(v, MSMap):
        return "map"
    if isinstance(v, (MSFunction, MSIntrinsic)):
        return "function"
    if isinstance(v, PythonObject):
        return "python"
    if isinstance(v, TypeMarker):
        return v.name
    return "unknown"


def code_form(v, depth=3):
    """Code (quoted) form of a value, used inside lists/maps."""
    if v is NULL:
        return "null"
    if isinstance(v, bool):
        return format_number(int(v))
    if isinstance(v, (int, float)):
        return format_number(v)
    if isinstance(v, str):
        return '"' + v.replace('"', '""') + '"'
    if isinstance(v, MSList):
        if depth <= 0:
            return "[...]"
        parts = []
        for e in v:
            parts.append("null" if e is NULL else code_form(e, depth - 1))
        return "[" + ", ".join(parts) + "]"
    if isinstance(v, MSMap):
        if depth <= 0:
            return "{...}"
        parts = []
        for k, val in v.items():
            ks = code_form(k, depth - 1) if not (k is NULL) else "null"
            vs = "null" if val is NULL else code_form(val, depth - 1)
            parts.append("{}: {}".format(ks, vs))
        return "{" + ", ".join(parts) + "}"
    if isinstance(v, MSFunction):
        return _function_code_form(v)
    if isinstance(v, MSIntrinsic):
        return _function_code_form(v)
    if isinstance(v, TypeMarker):
        return "<type {}>".format(v.name)
    if isinstance(v, NamespaceRef):
        return "<namespace {}>".format(v.kind)
    if isinstance(v, PythonObject):
        try:
            return str(v.raw)
        except Exception:
            return repr(v.raw)
    return str(v)


def display(v):
    """Top-level display form (strings unquoted), as used by ``print``."""
    if v is NULL:
        return "null"
    if isinstance(v, str):
        return v
    if isinstance(v, int):
        return str(v)
    if isinstance(v, float):
        return format_number(v)
    return code_form(v, 3)


# ---------------------------------------------------------------------------
# truth, equality and ordering
# ---------------------------------------------------------------------------

def truth(v):
    if v is NULL:
        return False
    t = type(v)
    if t is int:          # excludes bool (type(True) is bool, not int)
        return v != 0
    if t is str:
        return len(v) > 0
    if t is float:
        return v != 0
    if t is MSList or t is MSMap:
        return len(v) > 0
    if t is bool:
        return v
    if t is MSFunction or t is MSIntrinsic or t is TypeMarker:
        return True
    if isinstance(v, PythonObject):
        try:
            return bool(v.raw)
        except Exception:
            return True
    return bool(v)


def _both_number(a, b):
    ta = type(a)
    tb = type(b)
    # type(True) is bool (not int), so bool is excluded automatically --
    # equivalent to the old isinstance+not-bool form without the MRO walks.
    return (ta is int or ta is float) and (tb is int or tb is float)


def ms_eq(a, b):
    """Equality: returns 1 or 0 (mixed types are 'not equal', never null)."""
    if a is NULL or b is NULL:
        return 1 if (a is NULL and b is NULL) else 0
    if _both_number(a, b):
        return 1 if a == b else 0
    if isinstance(a, str) and isinstance(b, str):
        return 1 if a == b else 0
    if isinstance(a, MSList) and isinstance(b, MSList):
        return 1 if _list_eq(a, b) else 0
    if isinstance(a, MSMap) and isinstance(b, MSMap):
        return 1 if _map_eq(a, b) else 0
    if isinstance(a, (MSFunction, MSIntrinsic)) and isinstance(b, (MSFunction, MSIntrinsic)):
        return 1 if a is b else 0
    if isinstance(a, TypeMarker) and isinstance(b, TypeMarker):
        return 1 if a is b else 0
    if isinstance(a, PythonObject) and isinstance(b, PythonObject):
        return 1 if a.raw is b.raw else 0
    return 0


def _list_eq(a, b):
    if len(a) != len(b):
        return False
    for x, y in zip(a, b):
        if ms_eq(x, y) != 1:
            return False
    return True


def _map_eq(a, b):
    if len(a) != len(b):
        return False
    for k in a:
        if k not in b:
            return False
        if ms_eq(a[k], b[k]) != 1:
            return False
    return True


def ms_cmp(a, b):
    """Ordering comparison: -1/0/1, or NULL if incomparable."""
    if _both_number(a, b):
        if a < b:
            return -1
        if a > b:
            return 1
        return 0
    if isinstance(a, str) and isinstance(b, str):
        if a < b:
            return -1
        if a > b:
            return 1
        return 0
    return NULL


# ---------------------------------------------------------------------------
# coercion helpers
# ---------------------------------------------------------------------------

def as_number(v, ctx="numeric operation"):
    """Return a Python number for ``v``; raise on non-numbers (NULL -> 0)."""
    if v is NULL:
        return 0
    if isinstance(v, bool):
        return int(v)
    if isinstance(v, (int, float)):
        return v
    raise RuntimeErr("expected a number in {}, got {}".format(ctx, type_name(v)))


def as_index(v):
    """Return a Python int index (negative allowed)."""
    n = as_number(v, "index")
    return int(n)

# ======================================================================
# === lexer.py
# ======================================================================
"""MiniScript tokenizer.

The lexer turns source text into a flat list of tokens.  It faithfully
mirrors the reference lexer's behaviour in the areas that matter for
parsing:

* numbers, strings (with ``""`` doubling for a literal quote), identifiers;
* the full operator set including two-character forms (``==``, ``!=``,
  ``<=``, ``>=`` and the augmented assignments ``+=`` ... ``^=``);
* ``//`` comments;
* implicit line continuation inside ``()``, ``[]`` and ``{}`` (newlines are
  swallowed while the bracket depth is positive);
* combining ``end <kw>`` into a single keyword token (``end if`` etc.) and
  ``else if`` into one token, exactly as the reference lexer does;
* recording whether each token was preceded by whitespace (the ``space``
  flag), which the parser uses to tell ``foo(...)`` from ``foo (...)`` and
  ``foo[0]`` from ``foo [0]``.

Tokens are plain objects with ``type`` and ``text`` attributes.  Operator
tokens use the operator text as their type (e.g. ``'+'``, ``'=='``, ``'['``);
literals use ``'NUMBER'``, ``'STRING'``; identifiers use ``'NAME'`` and
reserved words use ``'KW'``.  End-of-line is ``'EOL'`` and end-of-file is
``'EOF'``.
"""


KEYWORDS = {
    "break", "continue", "else", "end", "for", "function", "if", "in",
    "isa", "new", "null", "then", "repeat", "return", "while",
    "and", "or", "not", "true", "false",
    "import", "from", "as",
}

# Multi-character operators, longest first so that greedy matching works.
TWO_CHAR_OPS = {
    "==": "==", "!=": "!=", "<=": "<=", ">=": ">=",
    "+=": "+=", "-=": "-=", "*=": "*=", "/=": "/=", "%=": "%=", "^=": "^=",
}
ONE_CHAR_OPS = set("+-*/%^()[]{},:.=<>@;")


class Token:
    __slots__ = ("type", "text", "line", "space")

    def __init__(self, type_, text, line, space):
        self.type = type_      # 'NUMBER','STRING','NAME','KW','EOL','EOF', or an operator string
        self.text = text
        self.line = line
        self.space = space     # True iff whitespace/comment preceded this token

    def __repr__(self):
        return "Token({!r}, {!r}, line={})".format(self.type, self.text, self.line)


def _is_ident_start(c):
    return c.isalpha() or c == "_"


def _is_ident_part(c):
    return c.isalnum() or c == "_"


def _is_digit(c):
    return "0" <= c <= "9"


# Backslash escape sequences recognised inside "..." string literals by
# Lexer._string.  Maps the character following the backslash to its replacement.
# Unknown escapes are left as a literal backslash (see _string), so a Windows
# path like "C:\dir\file" keeps its backslashes and only \t / \n etc. transform.
_STR_ESCAPES = {
    "t": "\t",      # tab
    "n": "\n",      # newline (LF)
    "r": "\r",      # carriage return (CR)
    "0": "\x00",    # null
    '"': '"',       # escaped quote (alternative to "" for a literal ")
    "q": '"',       # quote (MiniScript idiom)
    "\\": "\\",     # literal backslash
}

# Characters that can end or interrupt a string literal scan (C-level search
# instead of a per-character Python loop in Lexer._string).
_STR_SPECIAL_RE = _re.compile(r'["\n\r\\]')
# Identifier scan for Lexer._identifier.
_IDENT_RE = _re.compile(r'[A-Za-z_][A-Za-z0-9_]*')


class Lexer:
    def __init__(self, source):
        self.src = source
        self.n = len(source)
        self.pos = 0
        self.line = 1
        self.depth = 0          # bracket depth for implicit line continuation
        self.tokens = []

    def error(self, msg):
        raise LexerError(msg, self.line, error_code="E_LEXER")

    def peek(self, offset=0):
        i = self.pos + offset
        if i < self.n:
            return self.src[i]
        return ""

    def tokenize(self):
        had_space = False
        while self.pos < self.n:
            c = self.src[self.pos]

            # Whitespace (but not newlines -- those are handled below).
            if c == " " or c == "\t":
                had_space = True
                self.pos += 1
                continue

            # Newlines.
            if c == "\n":
                self.pos += 1
                self._newline(had_space)
                had_space = True
                continue
            if c == "\r":
                self.pos += 1
                if self.peek() == "\n":
                    self.pos += 1
                self._newline(had_space)
                had_space = True
                continue

            # Comments.
            if c == "/" and self.peek(1) == "/":
                while self.pos < self.n and self.src[self.pos] != "\n":
                    self.pos += 1
                had_space = True
                continue

            # Line continuation with a backslash: skip the backslash and the
            # following newline so two physical lines join into one logical
            # line even at bracket depth 0.
            if c == "\\" and self.peek(1) == "\n":
                self.pos += 2
                had_space = True
                continue
            if c == "\\" and self.peek(1) == "\r":
                self.pos += 1
                if self.peek() == "\n":
                    self.pos += 1
                had_space = True
                continue

            # Numbers (including those starting with '.').
            if _is_digit(c) or (c == "." and _is_digit(self.peek(1))):
                tok = self._number(had_space)
                had_space = False
                self.tokens.append(tok)
                continue

            # Strings.
            if c == '"':
                tok = self._string(had_space)
                had_space = False
                self.tokens.append(tok)
                continue

            # Identifiers / keywords.
            if _is_ident_start(c):
                tok = self._identifier(had_space)
                had_space = False
                self.tokens.append(tok)
                continue

            # Two-character operators.
            two = self.src[self.pos:self.pos + 2]
            if two in TWO_CHAR_OPS:
                self.tokens.append(Token(two, two, self.line, had_space))
                self.pos += 2
                had_space = False
                continue

            # Single-character operators.
            if c in ONE_CHAR_OPS:
                if c in "([{":
                    self.depth += 1
                elif c in ")]}":
                    if self.depth > 0:
                        self.depth -= 1
                # ';' is an end-of-statement separator, treated as EOL.
                if c == ";":
                    self.tokens.append(Token("EOL", ";", self.line, had_space))
                else:
                    self.tokens.append(Token(c, c, self.line, had_space))
                self.pos += 1
                had_space = False
                continue

            self.error("unexpected character: {!r}".format(c))

        # A trailing EOL makes the parser simpler; collapse duplicates later.
        self.tokens.append(Token("EOF", "", self.line, had_space))
        return self.tokens

    def _newline(self, had_space):
        if self.depth == 0:
            self.tokens.append(Token("EOL", "\n", self.line, had_space))
        self.line += 1

    def _number(self, had_space):
        start = self.pos
        while self.pos < self.n:
            c = self.src[self.pos]
            if _is_digit(c) or c == ".":
                self.pos += 1
            elif c in "eE":
                self.pos += 1
                # optional sign after exponent marker
                if self.pos < self.n and self.src[self.pos] in "+-":
                    self.pos += 1
            else:
                break
        text = self.src[start:self.pos]
        return Token("NUMBER", text, self.line, had_space)

    def _string(self, had_space):
        # Opening quote is at self.pos.  The scan jumps between special
        # characters (quote / newline / backslash) with a C-level regex
        # search instead of a per-character Python loop.
        src, n = self.src, self.n
        pos = self.pos + 1
        chars = []
        got_close = False
        while pos < n:
            m = _STR_SPECIAL_RE.search(src, pos)
            if m is None:
                pos = n
                break
            j = m.start()
            if j > pos:
                chars.append(src[pos:j])
            c = m.group()
            if c == '"':
                # Doubled quote is a literal quote.
                if j + 1 < n and src[j + 1] == '"':
                    chars.append('"')
                    pos = j + 2
                    continue
                pos = j + 1
                got_close = True
                break
            if c == "\n" or c == "\r":
                pos = j
                break
            # Backslash escape sequences.  Standard C-style set plus \q
            # (a literal quote, since MiniScript traditionally uses "" for
            # quotes and has no \" idiom).  An unknown escape leaves the
            # backslash in place so a path like "C:\dir\file" only has its
            # \t / \n etc. transformed and keeps the other backslashes.
            nxt = src[j + 1] if j + 1 < n else ""
            repl = _STR_ESCAPES.get(nxt)
            if repl is not None:
                chars.append(repl)
                pos = j + 2
                continue
            chars.append("\\")
            pos = j + 1
        self.pos = pos
        if not got_close:
            self.error("missing closing quote (\")")
        return Token("STRING", "".join(chars), self.line, had_space)

    def _identifier(self, had_space):
        src = self.src
        m = _IDENT_RE.match(src, self.pos)
        p = m.end()
        word = _sys.intern(src[self.pos:p])
        self.pos = p

        # ``elseif`` (one word) is an alias for ``else if``; handle before the
        # KEYWORDS check since "elseif" itself is not a member of KEYWORDS.
        if word == "elseif":
            return Token("KW", "else if", self.line, had_space)
        if word in KEYWORDS:
            # 'end' must be followed by another keyword; combine them.
            if word == "end":
                # Skip spaces/tabs to find the following word.
                p = self.pos
                while p < self.n and self.src[p] in " \t":
                    p += 1
                wstart = p
                while p < self.n and _is_ident_part(self.src[p]):
                    p += 1
                nxt = self.src[wstart:p]
                if nxt in KEYWORDS:
                    self.pos = p
                    return Token("KW", "end " + nxt, self.line, had_space)
                self.error("'end' without following keyword ('if', 'function', etc.)")
            # 'else if' combines into a single token.
            if word == "else":
                p = self.pos
                while p < self.n and self.src[p] in " \t":
                    p += 1
                if self.src[p:p + 2] == "if" and (p + 2 >= self.n or not _is_ident_part(self.src[p + 2])):
                    self.pos = p + 2
                    return Token("KW", "else if", self.line, had_space)
                return Token("KW", "else", self.line, had_space)
            return Token("KW", word, self.line, had_space)

        return Token("NAME", word, self.line, had_space)


def tokenize(source):
    """Tokenise ``source`` and return the token list (ending with EOF)."""
    return Lexer(source).tokenize()

# ======================================================================
# === ast_nodes.py
# ======================================================================
"""Abstract syntax tree node types for MiniScript.

Each statement and expression parses into one of these small classes.
They carry only data; the evaluator in ``evaluator.py`` walks them.

Expression nodes
----------------
Num, Str, NullLit       literals
Var                     identifier reference (may auto-invoke if it holds a function)
ListLit, MapLit         aggregate literals
Index, Slice, Member    postfix access (obj[i], obj[i:j], obj.name)
Call                    function invocation (also used for no-paren "command" calls)
FuncRef                 the ``@`` operator: a function reference without invocation
BinOp                   binary operator (arithmetic, comparison, logical)
UnaryOp                 unary minus or ``not``
Power                   ``^`` (kept separate so right-associativity is explicit)
IsA                     ``x isa T``
New                     ``new Parent``
FuncLit                 ``function(...) ... end function`` literal

Statement nodes
---------------
ExprStmt                an expression evaluated for effect / implicit result
Assign, AugAssign       assignment and compound assignment
If, While, For          block constructs
Return, Break, Continue control-flow statements
"""

# ---------------------------------------------------------------------------
# Expressions
# ---------------------------------------------------------------------------

class Node:
    __slots__ = ()


class Num(Node):
    __slots__ = ("value", "line")

    def __init__(self, value, line):
        self.value = value
        self.line = line


class Str(Node):
    __slots__ = ("value", "line")

    def __init__(self, value, line):
        self.value = value
        self.line = line


class NullLit(Node):
    __slots__ = ("line",)

    def __init__(self, line):
        self.line = line


class Var(Node):
    __slots__ = ("name", "line")

    def __init__(self, name, line):
        self.name = name
        self.line = line


class ListLit(Node):
    __slots__ = ("elements", "line")

    def __init__(self, elements, line):
        self.elements = elements
        self.line = line


class MapLit(Node):
    __slots__ = ("pairs", "line")

    def __init__(self, pairs, line):
        # pairs: list of (key_node_or_value, value_node).  A bare identifier
        # key is converted to a Str node by the parser, so every key here is
        # already an expression node.
        self.pairs = pairs
        self.line = line


class Index(Node):
    __slots__ = ("obj", "index", "line")

    def __init__(self, obj, index, line):
        self.obj = obj
        self.index = index
        self.line = line


class Slice(Node):
    __slots__ = ("obj", "start", "end", "line")

    def __init__(self, obj, start, end, line):
        self.obj = obj
        self.start = start      # node or None
        self.end = end          # node or None
        self.line = line


class Member(Node):
    __slots__ = ("obj", "name", "line")

    def __init__(self, obj, name, line):
        self.obj = obj
        self.name = name
        self.line = line


class Call(Node):
    __slots__ = ("func", "args", "line")

    def __init__(self, func, args, line):
        self.func = func
        self.args = args
        self.line = line


class FuncRef(Node):
    __slots__ = ("operand", "line")

    def __init__(self, operand, line):
        self.operand = operand
        self.line = line


# Small integer codes for binary operators, precomputed on each BinOp node at
# parse time so eval_binop switches on int identity instead of comparing the
# operator string (up to 4 string compares per evaluation).
_BINOP_CODES = {
    "and": 1, "or": 2,
    "+": 3, "-": 4, "*": 5, "/": 6, "%": 7, "^": 8,
    "==": 9, "!=": 10, "<": 11, ">": 12, "<=": 13, ">=": 14,
}


class BinOp(Node):
    __slots__ = ("op", "left", "right", "line", "code")

    def __init__(self, op, left, right, line):
        self.op = op
        self.left = left
        self.right = right
        self.line = line
        self.code = _BINOP_CODES.get(op, 0)


class UnaryOp(Node):
    __slots__ = ("op", "operand", "line")

    def __init__(self, op, operand, line):
        self.op = op
        self.operand = operand
        self.line = line


class Power(Node):
    __slots__ = ("left", "right", "line")

    def __init__(self, left, right, line):
        self.left = left
        self.right = right
        self.line = line


class IsA(Node):
    __slots__ = ("obj", "type_expr", "line")

    def __init__(self, obj, type_expr, line):
        self.obj = obj
        self.type_expr = type_expr
        self.line = line


class CompareChain(Node):
    """A chain of comparisons like ``a < b <= c``.

    MiniScript combines a comparison chain by multiplying the individual
    comparison results, so the whole chain is true (1) only when every
    comparison is true.  Each operand is evaluated exactly once, left to
    right, and reused as the left side of the next comparison.
    """
    __slots__ = ("operands", "ops", "line")

    def __init__(self, operands, ops, line):
        self.operands = operands      # list of nodes; len == len(ops) + 1
        self.ops = ops                # list of operator strings
        self.line = line


class New(Node):
    __slots__ = ("parent", "line")

    def __init__(self, parent, line):
        self.parent = parent
        self.line = line


class FuncLit(Node):
    __slots__ = ("params", "body", "line")

    def __init__(self, params, body, line):
        # params: list of (name, default_node_or_None)
        self.params = params
        self.body = body
        self.line = line


# ---------------------------------------------------------------------------
# Statements
# ---------------------------------------------------------------------------

class ExprStmt(Node):
    __slots__ = ("expr", "line")

    def __init__(self, expr, line):
        self.expr = expr
        self.line = line


class Assign(Node):
    __slots__ = ("target", "value", "line")

    def __init__(self, target, value, line):
        self.target = target
        self.value = value
        self.line = line


class AugAssign(Node):
    __slots__ = ("target", "op", "value", "line")

    def __init__(self, target, op, value, line):
        self.target = target
        self.op = op        # one of + - * / % ^
        self.value = value
        self.line = line


class MultiAssign(Node):
    """pylua-style multiple assignment:  ``a, b = e1, e2``.

    All RHS values are evaluated before any target is written (so swaps such
    as ``a, b = b, a`` and ``i, arr[i] = arr[i], i`` behave correctly), and a
    single RHS that is an MSList is unpacked into the targets.  Targets may be
    Var, Index or Member nodes.
    """
    __slots__ = ("targets", "values", "line")

    def __init__(self, targets, values, line):
        self.targets = targets
        self.values = values
        self.line = line


class If(Node):
    __slots__ = ("branches", "else_body", "line")

    def __init__(self, branches, else_body, line):
        # branches: list of (condition_node, body_statements)
        # else_body: list of statements, or None
        self.branches = branches
        self.else_body = else_body
        self.line = line


class While(Node):
    __slots__ = ("cond", "body", "line")

    def __init__(self, cond, body, line):
        self.cond = cond
        self.body = body
        self.line = line


class For(Node):
    __slots__ = ("vars", "iterable", "body", "line")

    def __init__(self, vars, iterable, body, line):
        self.vars = vars       # list of loop-variable name strings (>=1)
        self.iterable = iterable
        self.body = body
        self.line = line


class Return(Node):
    __slots__ = ("value", "line")

    def __init__(self, value, line):
        self.value = value      # node or None
        self.line = line


class Break(Node):
    __slots__ = ("line",)

    def __init__(self, line):
        self.line = line


class Continue(Node):
    __slots__ = ("line",)

    def __init__(self, line):
        self.line = line


class Import(Node):
    """``import math`` / ``import math as m`` / ``import a, b`` / ``import "os.path" as p``.

    ``specs`` is a list of ``(module_name, alias)`` pairs; each imports a
    Python module and binds it to ``alias`` in the current scope.
    """
    __slots__ = ("specs", "line")

    def __init__(self, specs, line):
        self.specs = specs
        self.line = line


class FromImport(Node):
    """``from "math" import sqrt, pi as pie`` -- bind selected names from a module."""
    __slots__ = ("module", "names", "line")

    def __init__(self, module, names, line):
        # names: list of (attr_name, alias)
        self.module = module
        self.names = names
        self.line = line

# ======================================================================
# === parser.py
# ======================================================================
"""MiniScript parser: tokens -> AST.

A hand-written recursive-descent / precedence-climbing parser.  The
expression grammar follows the reference implementation's precedence
chain (highest to lowest binding):

    atom -> quantity -> list -> map -> call-expr
    -> address-of (@) -> power (^) -> new -> unary-minus
    -> * / % -> + - -> comparisons -> isa -> not -> and -> or

Statement forms handled:

* ``if``/``else if``/``else``/``end if`` (block and single-line)
* ``while``/``end while`` (block and single-line)
* ``for x in <expr>``/``end for`` (block and single-line)
* ``return``, ``break``, ``continue``
* assignment, augmented assignment, expression statement
* the no-paren "command call": when a statement begins with an
  expression that is not followed by ``=``/``+=``.../end-of-line, the
  rest of the line is parsed as comma-separated arguments to a call on
  that expression.  This is what makes ``print "hi"`` and ``f 42`` work
  for any callable, not just a few intrinsics.
"""


# Augmented-assignment operators map to the underlying binary op.
AUG_OPS = {"+=": "+", "-=": "-", "*=": "*", "/=": "/", "%=": "%", "^=": "^"}
COMPARISONS = {"==", "!=", "<", "<=", ">", ">="}
# The four reserved scope identifiers handled specially in lookup_var_ref.
# A frozenset membership test (one hash lookup) gates the four string
# comparisons, so ordinary variable lookups pay a single `in` check instead
# of four failed `==` comparisons on the hottest eval path.
_SCOPE_NAMES = frozenset(("self", "locals", "outer", "globals"))

# Keywords that may begin an expression.  Any other keyword token ends a
# statement instead of starting a no-paren command-call argument.
_EXPR_START_KWS = frozenset(("function", "new", "not", "null", "true", "false"))
# Interned scope-name constants: used as Var names / frame keys so dict
# lookups against them are identity-fast (sys.intern'd strings compare by
# pointer, not content).
_SCOPE_SELF = _sys.intern("self")
_SCOPE_LOCALS = _sys.intern("locals")
_SCOPE_OUTER = _sys.intern("outer")
_SCOPE_GLOBALS = _sys.intern("globals")


class Parser:
    def __init__(self, tokens):
        self.toks = tokens
        self.i = 0
        self.stmt_start = False

    # -- token stream helpers -------------------------------------------------

    def peek(self, off=0):
        j = self.i + off
        if j < len(self.toks):
            return self.toks[j]
        return self.toks[-1]      # EOF

    def at(self, off=0):
        return self.peek(off)

    def advance(self):
        t = self.toks[self.i]
        if self.i < len(self.toks) - 1:
            self.i += 1
        return t

    def is_eof(self):
        return self.peek().type == "EOF"

    def is_type(self, type_, off=0):
        return self.peek(off).type == type_

    def is_kw(self, text, off=0):
        t = self.peek(off)
        return t.type == "KW" and t.text == text

    def is_op(self, text, off=0):
        t = self.peek(off)
        return t.type == text

    def skip_eol(self):
        while self.peek().type == "EOL":
            self.advance()

    def expect_op(self, text):
        t = self.peek()
        if t.type != text:
            self.fail("expected {!r} but found {!r}".format(text, t.text))
        return self.advance()

    def expect_kw(self, text):
        t = self.peek()
        if t.type != "KW" or t.text != text:
            self.fail("expected '{}' but found '{}'".format(text, t.text))
        return self.advance()

    def expect_name(self):
        t = self.peek()
        if t.type != "NAME" and not (t.type == "KW"):
            # allow keyword text as a member name (e.g. obj.end) for leniency
            self.fail("expected an identifier but found '{}'".format(t.text))
        return self.advance()

    def fail(self, msg):
        raise ParseError(msg, self.peek().line, error_code="E_PARSE")

    # -- entry points ---------------------------------------------------------

    def parse_program(self):
        stmts = []
        self.skip_eol()
        while not self.is_eof():
            stmts.append(self.parse_statement())
            self.skip_eol()
        return stmts

    @staticmethod
    def parse(source):
        return Parser(tokenize(source)).parse_program()

    # -- statements -----------------------------------------------------------

    def parse_statement(self):
        t = self.peek()
        if t.type == "KW":
            if t.text == "if":
                return self.parse_if()
            if t.text == "while":
                return self.parse_while()
            if t.text == "for":
                return self.parse_for()
            if t.text == "return":
                self.advance()
                p = self.peek()
                if p.type in ("EOL", "EOF", ",", "}", "]", ")") or (
                    p.type == "KW" and p.text not in _EXPR_START_KWS
                ) or self.is_kw("else") or self.is_kw("else if"):
                    return A.Return(None, t.line)
                return A.Return(self.parse_expr(), t.line)
            if t.text == "break":
                self.advance()
                return A.Break(t.line)
            if t.text == "continue":
                self.advance()
                return A.Continue(t.line)
            if t.text == "import":
                return self.parse_import()
            if t.text == "from":
                return self.parse_from_import()
            # 'end', 'else', 'then', etc. should not start a statement.
            if t.text in ("end", "else", "else if", "then", "in"):
                self.fail("unexpected keyword '{}'".format(t.text))
        return self.parse_assignment_or_call()

    def parse_import(self):
        """Parse ``import NAME [as NAME]`` / ``import "dotted.path" [as NAME]``
        with comma-separated entries.  Binds each Python module to its alias."""
        line = self.peek().line
        self.expect_kw("import")
        specs = []
        while True:
            t = self.peek()
            if t.type == "STRING":
                self.advance()
                modname = t.text
            elif t.type == "NAME":
                self.advance()
                modname = t.text
            else:
                self.fail("expected module name (identifier or string) after 'import'")
            alias = modname.split(".")[-1]
            if self.is_kw("as"):
                self.advance()
                alias = self.expect_name().text
            specs.append((modname, alias))
            if self.peek().type == ",":
                self.advance()
                self.skip_eol()
                continue
            break
        return A.Import(specs, line)

    def parse_from_import(self):
        """Parse ``from NAME/"path" import name [as alias], name2, ...``."""
        line = self.peek().line
        self.expect_kw("from")
        t = self.peek()
        if t.type == "STRING":
            self.advance()
            modname = t.text
        elif t.type == "NAME":
            self.advance()
            modname = t.text
        else:
            self.fail("expected module name after 'from'")
        self.expect_kw("import")
        names = []
        while True:
            attr = self.expect_name().text
            alias = attr
            if self.is_kw("as"):
                self.advance()
                alias = self.expect_name().text
            names.append((attr, alias))
            if self.peek().type == ",":
                self.advance()
                self.skip_eol()
                continue
            break
        return A.FromImport(modname, names, line)

    def parse_block(self, stop_kws):
        """Parse statements until a stop keyword, EOF, or a lone EOL streak.

        ``stop_kws`` is the set of 'KW' texts that end the block (without
        consuming them).  EOL tokens between statements are consumed here.
        """
        stmts = []
        self.skip_eol()
        while True:
            t = self.peek()
            if t.type == "EOF":
                self.fail("unexpected end of input while parsing block")
            if t.type == "KW" and t.text in stop_kws:
                break
            stmts.append(self.parse_statement())
            self.skip_eol()
        return stmts

    def parse_assignment_or_call(self):
        line = self.peek().line
        self.stmt_start = True
        head = self.parse_expr()
        self.stmt_start = False
        t = self.peek()
        if t.type == "=":
            self.advance()
            self.skip_eol()
            rhs = self.parse_expr()
            return A.Assign(head, rhs, line)
        if t.type in AUG_OPS:
            op = AUG_OPS[t.type]
            self.advance()
            self.skip_eol()
            rhs = self.parse_expr()
            return A.AugAssign(head, op, rhs, line)
        # pylua-style multiple assignment:  a, b = expr, expr   (also swaps
        # a, b = b, a, and list unpacking a, b = someList).  A comma IMMEDIATELY
        # after the head can only be a multi-assign target list: a no-paren
        # command call always has its first argument (a non-comma expression)
        # right after the head, so this branch never steals an existing form --
        # it is purely additive (previously "a, b = ..." was a parse error).
        if t.type == ",":
            targets = [head]
            while self.peek().type == ",":
                self.advance()
                self.skip_eol()
                targets.append(self.parse_expr())
            if self.peek().type != "=":
                self.fail("expected '=' in multiple assignment")
            self.advance()
            self.skip_eol()
            values = [self.parse_expr()]
            while self.peek().type == ",":
                self.advance()
                self.skip_eol()
                values.append(self.parse_expr())
            return A.MultiAssign(targets, values, line)
        # End of statement, or implicit-result expression statement.  A
        # keyword that cannot begin an expression also ends the statement:
        # inside a bracketed context EOLs are suppressed, so without this a
        # call statement followed by ``end function``/``return`` (e.g. the
        # last statement of a function literal used as a call argument) was
        # mis-parsed as a no-paren command call with a keyword argument.
        if t.type in ("EOL", "EOF") or (
            t.type == "KW" and t.text not in _EXPR_START_KWS
        ):
            return A.ExprStmt(head, line)
        # A no-paren command call (``print 42``) is only a call when its
        # argument starts on the line where the head expression ended.
        # Inside brackets the lexer suppresses EOLs, so without this check
        # the next statement of a function literal used as a call argument
        # (e.g. a GUI handler body) was consumed as the command call's
        # argument -- two consecutive call statements fused into a
        # call-of-a-call and the first call's return value (often null) was
        # then invoked.
        if t.line != self.toks[self.i - 1].line:
            return A.ExprStmt(head, line)
        # Otherwise: a no-paren command call.  Parse comma-separated args
        # to the end of the line (or until 'else'/'else if').
        args = [self.parse_expr()]
        while True:
            t = self.peek()
            if t.type == ",":
                self.advance()
                self.skip_eol()
                args.append(self.parse_expr())
                continue
            break
        return A.ExprStmt(A.Call(head, args, line), line)

    def _then(self):
        # ``then`` is required for the single-line form ``if c then stmt`` but
        # optional when the body follows on the next line (``if c`` then EOL).
        # When omitted we leave the EOL in place so ``_if_body`` still detects
        # the block form.  This accepts both ``if c then`` and the Lua-ish
        # ``elseif c`` (no then) used by some source dialects.
        t = self.peek()
        if t.type == "KW" and t.text == "then":
            self.advance()
            return
        if t.type == "EOL":
            return
        self.fail("expected 'then' after if-condition")

    def parse_if(self):
        line = self.peek().line
        self.expect_kw("if")
        cond = self.parse_expr()
        self._then()
        branches = []
        body = self._if_body()
        self.skip_eol()
        branches.append((cond, body))
        else_body = None
        # Chain any number of 'else if' branches.
        while self.is_kw("else if"):
            self.advance()
            ec = self.parse_expr()
            self._then()
            ebody = self._if_body()
            self.skip_eol()
            branches.append((ec, ebody))
        if self.is_kw("else"):
            self.advance()
            else_body = self._if_body(is_else=True)
            self.skip_eol()
        # A block if always has 'end if'; a single-line if may optionally
        # include one (e.g. ``if x then print 1; end if``).  Consume if present.
        if self.is_kw("end if"):
            self.advance()
        return A.If(branches, else_body, line)

    def _if_body(self, is_else=False):
        """Parse the body of an if/else-if/else branch.

        Single-line form: no newline between 'then'/'else' and the body;
        parse exactly one statement.  Block form: newline, then statements
        up to 'else'/'else if'/'end if'.
        """
        if self.peek().type == "EOL":
            stop = {"else", "else if", "end if"}
            return self.parse_block(stop)
        # Single-line body.
        if self.is_kw("else") or self.is_kw("else if") or self.is_kw("end if"):
            return []
        stmt = self.parse_statement()
        return [stmt]

    def parse_while(self):
        line = self.peek().line
        self.expect_kw("while")
        cond = self.parse_expr()
        if self.peek().type == "EOL":
            body = self.parse_block({"end while"})
            self.expect_kw("end while")
            return A.While(cond, body, line)
        # single-line while
        body = [self.parse_statement()]
        return A.While(cond, body, line)

    def parse_for(self):
        line = self.peek().line
        self.expect_kw("for")
        # One or more comma-separated loop variables:
        #   for k in ...        /      for k, v in ...
        tok = self.expect_name()
        if tok.type != "NAME":
            self.fail("expected loop variable after 'for'")
        var_names = [tok.text]
        while self.peek().type == ",":
            self.advance()
            self.skip_eol()
            t2 = self.expect_name()
            if t2.type != "NAME":
                self.fail("expected loop variable after ',' in 'for'")
            var_names.append(t2.text)
        self.expect_kw("in")
        iterable = self.parse_expr()
        if self.peek().type == "EOL":
            body = self.parse_block({"end for"})
            self.expect_kw("end for")
            return A.For(var_names, iterable, body, line)
        # single-line for
        body = [self.parse_statement()]
        return A.For(var_names, iterable, body, line)

    # -- expressions (precedence climbing) ------------------------------------

    # === expression parser: precedence-climbing (Pratt) ====================
    #
    # Replaces a 16-level recursive-descent chain (parse_expr -> parse_or ->
    # parse_and -> parse_not -> parse_isa -> parse_comparison -> parse_addsub
    # -> parse_muldiv -> parse_unary -> parse_new -> parse_power ->
    # parse_addressof -> parse_call_expr -> parse_map -> parse_list ->
    # parse_quantity -> parse_atom) with a single loop, cutting per-atom call
    # depth from ~16 Python frames to ~3 (parse_binary -> parse_prefix ->
    # parse_postfix -> parse_atom).
    #
    # Binary precedence (higher binds tighter, left-assoc unless noted):
    #   or=1  and=2  isa=3  comparison=4 (chained)  +/-=5  */%=6  ^=7 (right)
    #
    # Prefix operators are gated by ``min_prec`` so they bind only in contexts
    # at least as loose as their own level (matching the old chain nesting):
    #   not(3, recursive)  unary -(7, recursive)  new(7)  @(8, postfix operand)

    def parse_expr(self):
        return self.parse_binary(0)

    def parse_binary(self, min_prec):
        # ``stmt_start`` is True only for the first binary level of a
        # command-call statement (set by parse_assignment_or_call).  At
        # statement start, a '-' preceded by whitespace is the unary minus of
        # a no-paren command-call argument, not binary subtraction
        # (so ``print -2^3`` means print(-8)).  Capture it, then clear before
        # recursing so sub-expressions never inherit it.
        at_start = self.stmt_start
        self.stmt_start = False
        left = self.parse_prefix(min_prec)
        toks = self.toks
        while True:
            t = toks[self.i]
            tt = t.type
            op = None
            prec = 0
            if tt == "KW":
                tx = t.text
                if tx == "or":
                    op, prec = "or", 1
                elif tx == "and":
                    op, prec = "and", 2
                elif tx == "isa":
                    op, prec = "isa", 3
                else:
                    break
            elif tt in COMPARISONS:
                # Comparison chains: ``a < b <= c`` -> one CompareChain whose
                # operands are each evaluated once.  Bind iff min_prec <= 4.
                if 4 < min_prec:
                    break
                operands = [left]
                ops = []
                first_line = left.line
                while True:
                    ct = toks[self.i]
                    if ct.type not in COMPARISONS:
                        break
                    ops.append(ct.text)
                    self.advance()
                    self.skip_eol()
                    operands.append(self.parse_binary(5))
                left = A.CompareChain(operands, ops, first_line)
                at_start = False
                continue
            elif tt == "+":
                op, prec = "+", 5
            elif tt == "-":
                if at_start and t.space:
                    break       # unary: leave for no-paren command-call args
                op, prec = "-", 5
            elif tt == "*" or tt == "/" or tt == "%":
                op, prec = tt, 6
            elif tt == "^":
                op, prec = "^", 7
            else:
                break
            if prec < min_prec:
                break
            line = t.line
            self.advance()
            self.skip_eol()
            right_prec = prec if op == "^" else prec + 1
            right = self.parse_binary(right_prec)
            if op == "^":
                left = A.Power(left, right, line)
            elif op == "isa":
                left = A.IsA(left, right, line)
            else:
                left = A.BinOp(op, left, right, line)
            at_start = False
        return left

    def parse_prefix(self, min_prec):
        t = self.toks[self.i]
        tt = t.type
        if tt == "KW":
            tx = t.text
            if tx == "not" and min_prec <= 3:
                line = self.advance().line
                self.skip_eol()
                return A.UnaryOp("not", self.parse_binary(3), line)
            if tx == "new" and min_prec <= 7:
                line = self.advance().line
                self.skip_eol()
                return A.New(self.parse_binary(7), line)
        elif tt == "-":
            if min_prec <= 7:
                line = self.advance().line
                self.skip_eol()
                return A.UnaryOp("-", self.parse_binary(7), line)
        elif tt == "@":
            if min_prec <= 8:
                line = self.advance().line
                self.skip_eol()
                return A.FuncRef(self.parse_postfix(), line)
        return self.parse_postfix()

    def parse_postfix(self):
        base = self.parse_atom()
        toks = self.toks
        while True:
            t = toks[self.i]
            tt = t.type
            if tt == ".":
                self.advance()
                self.skip_eol()
                name_tok = self.expect_name()
                base = A.Member(base, name_tok.text, t.line)
                continue
            if tt == "[" and not t.space:
                base = self.parse_index_or_slice(base, t.line)
                continue
            if tt == "(" and not t.space:
                base = self.parse_paren_call(base, t.line)
                continue
            break
        return base

    def parse_index_or_slice(self, base, line):
        self.expect_op("[")
        self.skip_eol()
        if self.peek().type == ":":
            self.advance()
            self.skip_eol()
            end = None
            if self.peek().type != "]":
                end = self.parse_expr()
            self.skip_eol()
            self.expect_op("]")
            return A.Slice(base, None, end, line)
        index = self.parse_expr()
        if self.peek().type == ":":
            self.advance()
            self.skip_eol()
            end = None
            if self.peek().type != "]":
                end = self.parse_expr()
            self.skip_eol()
            self.expect_op("]")
            return A.Slice(base, index, end, line)
        self.skip_eol()
        self.expect_op("]")
        return A.Index(base, index, line)

    def parse_paren_call(self, base, line):
        self.expect_op("(")
        self.skip_eol()
        args = []
        if self.peek().type == ")":
            self.advance()
            return A.Call(base, args, line)
        while True:
            args.append(self.parse_expr())
            self.skip_eol()
            t = self.peek()
            if t.type == ",":
                self.advance()
                self.skip_eol()
                continue
            if t.type == ")":
                self.advance()
                break
            self.fail("expected ',' or ')' in call arguments")
        return A.Call(base, args, line)

    def parse_map_literal(self):
        line = self.peek().line
        self.expect_op("{")
        self.skip_eol()
        pairs = []
        if self.peek().type == "}":
            self.advance()
            return A.MapLit(pairs, line)
        while True:
            # Bare identifier keys become string keys.
            kt = self.peek()
            if kt.type == "NAME":
                self.advance()
                key = A.Str(kt.text, kt.line)
            else:
                key = self.parse_expr()
            self.skip_eol()
            self.expect_op(":")
            self.skip_eol()
            value = self.parse_expr()
            pairs.append((key, value))
            self.skip_eol()
            t = self.peek()
            if t.type == ",":
                self.advance()
                self.skip_eol()
                if self.peek().type == "}":
                    self.advance()
                    break
                continue
            if t.type == "}":
                self.advance()
                break
            self.fail("expected ',' or '}' in map literal")
        return A.MapLit(pairs, line)

    def parse_list_literal(self):
        line = self.peek().line
        self.expect_op("[")
        self.skip_eol()
        elements = []
        if self.peek().type == "]":
            self.advance()
            return A.ListLit(elements, line)
        while True:
            elements.append(self.parse_expr())
            self.skip_eol()
            t = self.peek()
            if t.type == ",":
                self.advance()
                self.skip_eol()
                if self.peek().type == "]":
                    self.advance()
                    break
                continue
            if t.type == "]":
                self.advance()
                break
            self.fail("expected ',' or ']' in list literal")
        return A.ListLit(elements, line)

    def parse_atom(self):
        t = self.toks[self.i]
        tt = t.type
        if tt == "NUMBER":
            self.advance()
            return A.Num(parse_number_literal(t.text), t.line)
        if tt == "STRING":
            self.advance()
            return A.Str(t.text, t.line)
        if tt == "NAME":
            self.advance()
            return A.Var(t.text, t.line)
        if tt == "KW":
            if t.text == "true":
                self.advance()
                return A.Num(1, t.line)
            if t.text == "false":
                self.advance()
                return A.Num(0, t.line)
            if t.text == "null":
                self.advance()
                return A.NullLit(t.line)
            if t.text == "self":
                self.advance()
                return A.Var(_SCOPE_SELF, t.line)
            if t.text == "function":
                return self.parse_function_literal()
            self.fail("unexpected token '{}'".format(t.text))
        if tt == "(":
            self.advance()
            self.skip_eol()
            e = self.parse_expr()
            self.skip_eol()
            self.expect_op(")")
            return e
        if tt == "[":
            return self.parse_list_literal()
        if tt == "{":
            return self.parse_map_literal()
        self.fail("unexpected token '{}'".format(t.text))

    def parse_function_literal(self):
        line = self.peek().line
        self.expect_kw("function")
        params = []
        if self.peek().type == "(":
            self.advance()
            self.skip_eol()
            if self.peek().type != ")":
                while True:
                    name_tok = self.expect_name()
                    if name_tok.type != "NAME":
                        self.fail("expected parameter name")
                    default = None
                    if self.peek().type == "=":
                        self.advance()
                        self.skip_eol()
                        default = self.parse_expr()
                    params.append((name_tok.text, default))
                    self.skip_eol()
                    t = self.peek()
                    if t.type == ",":
                        self.advance()
                        self.skip_eol()
                        continue
                    break
            self.skip_eol()
            self.expect_op(")")
        # Body: a block (statements up to 'end function') when the next token
        # is an end-of-line, otherwise a single statement on the same line.
        if self.peek().type == "EOL":
            self.skip_eol()
            body = self.parse_block({"end function"})
            self.expect_kw("end function")
        else:
            # Single-line body.  This branch also has to cover the case where
            # the body spans several source lines but the lexer suppressed the
            # intervening EOLs because the literal sits inside a bracketed
            # context -- most importantly a map value such as
            # ``{m: function() ... end function}`` (the lexer does not emit
            # EOL inside ``{}``, so ``peek`` after ``)`` is the first body
            # token, not ``EOL``, and the multi-line branch above is skipped).
            # We parse statements until we reach ``end function`` (consumed)
            # or a terminator (``,`` ``}`` ``]`` ``)`` EOL EOF) that belongs
            # to the enclosing context.  For a plain single-line function
            # ``function() return 7`` the loop exits immediately at the EOL.
            body = [self.parse_statement()]
            while True:
                t = self.peek()
                if t.type == "KW" and t.text == "end function":
                    self.advance()
                    break
                if t.type in (",", "}", "]", ")", "EOL", "EOF"):
                    break
                if t.type == "KW" and t.text in ("else", "else if",
                                                  "end if", "end for",
                                                  "end while"):
                    break
                body.append(self.parse_statement())
        return A.FuncLit(params, body, line)


def parse_number_literal(text):
    """Convert a numeric literal token to a Python int or float.

    Integers become ``int``; anything with a '.', 'e' or 'E' becomes
    ``float``.  This keeps integer-valued data as ints so that, e.g.,
    ``range`` and list indexing work naturally.
    """
    if "." in text or "e" in text or "E" in text:
        return float(text)
    return int(text)


def parse(source):
    """Parse MiniScript ``source`` and return a list of statement AST nodes."""
    return Parser.parse(source)

# ======================================================================
# === interop.py
# ======================================================================
"""Python <-> MiniScript interop helpers.

The evaluator already exposes :meth:`Interpreter.set_global` and
:meth:`Interpreter.call`; this module adds the glue that makes round-tripping
natural:

* :func:`to_python` converts a MiniScript value into the closest native
  Python value (lists -> list, maps -> dict, ``null`` -> ``None``,
  functions -> a Python callable that calls back into the interpreter).
* :func:`from_python` converts the other way (so you can pass Python lists,
  dicts and callables into MiniScript and have them behave as native
  MiniScript lists, maps and functions).
* :func:`register_module` exposes a whole dict of Python callables to
  MiniScript as a map, so ``mymod.func(args)`` works.
"""



def to_python(v, interp=None):
    """Convert a MiniScript value to a native Python value."""
    if v is NULL:
        return None
    if isinstance(v, bool):
        return v
    if isinstance(v, (int, float)):
        return v
    if isinstance(v, str):
        return v
    if isinstance(v, PythonObject):
        # Unwrap (recursively, in case of nested wrappers) so Python sees the
        # real object when it is passed back across the boundary.
        return v.raw
    if isinstance(v, MSList):
        return [to_python(e, interp) for e in v]
    if isinstance(v, MSMap):
        out = {}
        for k, val in v.items():
            pk = to_python(k, interp)
            out[pk] = to_python(val, interp)
        return out
    if isinstance(v, (MSFunction, MSIntrinsic)):
        def _bridge(*args):
            if interp is None:
                raise RuntimeErr("cannot call a MiniScript function without an interpreter")
            return to_python(interp.call(v, [from_python(a) for a in args]), interp)
        return _bridge
    if isinstance(v, TypeMarker):
        return v.name
    return v


def from_python(v, name="pyfunc"):
    """Convert a native Python value into a MiniScript value.

    Primitives (None, bool, number, str) map to their MiniScript equivalents;
    list/tuple/dict map to MSList/MSMap; *everything else* -- modules,
    classes, instances, callables -- is wrapped in a :class:`PythonObject`
    so that member access, calling, indexing and iteration all work from
    MiniScript exactly as they would from Python.
    """
    if v is None:
        return NULL
    if isinstance(v, bool):
        return 1 if v else 0
    if isinstance(v, (int, float)):
        return v
    if isinstance(v, str):
        return v
    if isinstance(v, (MSList, MSMap, MSFunction, MSIntrinsic, TypeMarker, PythonObject, _Null)):
        return v
    if isinstance(v, (list, tuple)):
        return MSList([from_python(e) for e in v])
    if isinstance(v, dict):
        m = MSMap()
        for k, val in v.items():
            m[from_python(k)] = from_python(val)
        return m
    # Modules, classes, instances, functions, etc.
    return PythonObject(v, name)


def pyimport(name):
    """Import a Python module by dotted name and return it as a PythonObject."""
    import importlib
    try:
        mod = importlib.import_module(name)
    except ImportError as e:
        raise RuntimeErr(
            "import: could not import '{}': {}".format(name, e),
            error_code="E_IMPORT",
            hint="check that '{}' is on sys.path or pip-installed".format(name))
    except SyntaxError as e:
        raise RuntimeErr(
            "import: module '{}' has a SyntaxError: {}".format(name, e.msg),
            line=e.lineno,
            error_code="E_SYNTAX",
            hint="in {}: {}".format(
                e.filename,
                e.text.strip() if e.text else ""))
    except Exception as e:
        raise RuntimeErr(
            "import: module '{}' raised {}: {}".format(
                name, type(e).__name__, e),
            error_code="E_IMPORT",
            hint="the module's top-level code failed while being imported")
    return PythonObject(mod, name)


def register_module(interp, name, mapping):
    """Expose ``mapping`` (a dict of name -> Python callable) as a MiniScript map.

    After ``register_module(interp, "mathy", {"square": lambda x: x*x})``,
    MiniScript code can call ``mathy.square(5)``.
    """
    m = MSMap()
    for key, fn in mapping.items():
        m[key] = from_python(fn, name=key)
    interp.set_global(name, m)
    return m


# re-export NULL's type name for the isinstance check above

# ======================================================================
# === intrinsics.py
# ======================================================================
"""Built-in intrinsic functions and the per-type method tables.

Every intrinsic is an :class:`~miniscript.values.MSIntrinsic` wrapping a
Python implementation with the signature ``impl(interp, self_val, args)``
where ``args`` is the list of bound parameter values (defaults already
applied).  ``self_style`` intrinsics (``len``, ``push``, ``sort`` ...)
accept a receiver and can be called either as ``x.method(...)`` or as a
free function ``method(x, ...)``; the evaluator handles binding.

The :data:`TYPE_METHODS` table records which methods are valid on each
built-in type, so that ``"hi".push`` raises a lookup error (as in the
reference) rather than silently resolving to the list ``push``.
"""

import math
import random as _random
import time as _time_mod
import sys


_ISA = "__isa"


# ---------------------------------------------------------------------------
# small helpers
# ---------------------------------------------------------------------------

def _num(v):
    """Normalise a numeric result: integral floats become ints."""
    t = type(v)
    if t is int:
        return v
    if t is float:
        if v == int(v) and abs(v) < 1e15:
            return int(v)
        return v
    if t is bool:
        return int(v)
    return v


def _to_double(v):
    """Like the reference DoubleValue: non-numbers contribute 0."""
    if v is NULL:
        return 0.0
    if isinstance(v, bool):
        return float(v)
    if isinstance(v, (int, float)):
        return float(v)
    return 0.0


def _range_error(msg):
    return RuntimeErr(msg)


def _norm_index(idx, length, for_insert=False):
    """Normalise an index, allowing negatives (counting from the end)."""
    i = int(as_number(idx))
    if i < 0:
        i += length + (1 if for_insert else 0)
    return i


# ---------------------------------------------------------------------------
# numeric intrinsics
# ---------------------------------------------------------------------------

def _abs(i, s, a):
    return _num(abs(as_number(a[0])))

def _acos(i, s, a):
    return math.acos(as_number(a[0]))

def _asin(i, s, a):
    return math.asin(as_number(a[0]))

def _atan(i, s, a):
    y = as_number(a[0])
    x = as_number(a[1])
    if x == 1.0:
        return math.atan(y)
    return math.atan2(y, x)

def _ceil(i, s, a):
    return _num(math.ceil(as_number(a[0])))

def _floor(i, s, a):
    return _num(math.floor(as_number(a[0])))

def _cos(i, s, a):
    return math.cos(as_number(a[0]))

def _sin(i, s, a):
    return math.sin(as_number(a[0]))

def _tan(i, s, a):
    return math.tan(as_number(a[0]))

def _sqrt(i, s, a):
    return math.sqrt(as_number(a[0]))

def _pow(i, s, a):
    # ``pow(x, y)`` == x^y.  ``math.pow`` is used (rather than ``**``) so a
    # fractional exponent on a negative base raises instead of silently
    # producing a Python complex number, which MiniScript cannot represent.
    try:
        return math.pow(as_number(a[0]), as_number(a[1]))
    except (ValueError, OverflowError):
        return NULL

def _sign(i, s, a):
    x = as_number(a[0])
    return (x > 0) - (x < 0)

def _round(i, s, a):
    x = as_number(a[0])
    d = int(as_number(a[1]))
    return _num(round(x, d))

def _log(i, s, a):
    x = as_number(a[0])
    base = a[1]
    b = 10.0 if base is NULL else as_number(base)
    if abs(b - 2.718282) < 0.000001:
        return math.log(x)
    return math.log(x) / math.log(b)

def _pi(i, s, a):
    return math.pi

def _rnd(i, s, a):
    seed = a[0]
    if seed is not NULL:
        i.rng = _random.Random(int(as_number(seed)))
    if i.rng is None:
        i.rng = _random.Random()
    return i.rng.random()

def _char(i, s, a):
    return chr(int(as_number(a[0])))

def _bit(op):
    def impl(i, s, a):
        x = as_number(a[0])
        y = as_number(a[1])
        sx = x < 0
        sy = y < 0
        xi = int(abs(x))
        yi = int(abs(y))
        if op == "and":
            val = xi & yi
            sign = sx and sy
        elif op == "or":
            val = xi | yi
            sign = sx or sy
        else:
            val = xi ^ yi
            sign = sx != sy
        return -val if sign else val
    return impl


# ---------------------------------------------------------------------------
# conversion intrinsics
# ---------------------------------------------------------------------------

def _str(i, s, a):
    x = a[0]
    if x is NULL:
        return ""
    return display(x)


def _tostring(i, s, a):
    # Method form ``x.toString()`` -- mirrors ``str(x)`` (same ``display``
    # formatting), available on every value type via the type-extension table.
    return "" if s is NULL else display(s)

def _val(i, s, a):
    x = s      # self is the string being converted
    if x is NULL:
        return NULL
    if not isinstance(x, str):
        return as_number(x) if isinstance(x, (int, float)) else NULL
    t = x.strip()
    if t == "":
        return NULL
    try:
        return _num(int(t))
    except ValueError:
        pass
    try:
        return _num(float(t))
    except ValueError:
        return NULL

def _code(i, s, a):
    x = s      # self is the string
    if not isinstance(x, str) or len(x) == 0:
        return NULL
    return ord(x[0])

def _number_type(i, s, a):
    return NUMBER_TYPE

def _string_type(i, s, a):
    return STRING_TYPE

def _list_type(i, s, a):
    return LIST_TYPE

def _map_type(i, s, a):
    return MAP_TYPE

def _func_ref(i, s, a):
    return FUNCTION_TYPE


# ---------------------------------------------------------------------------
# sequence intrinsics (self_style)
# ---------------------------------------------------------------------------

def _len(i, s, a):
    if isinstance(s, MSList):
        return len(s)
    if isinstance(s, str):
        return len(s)
    if isinstance(s, MSMap):
        return len(s)
    return NULL

def _indexes(i, s, a):
    if isinstance(s, MSMap):
        return MSList(list(s.keys()))
    if isinstance(s, str):
        return MSList(list(range(len(s))))
    if isinstance(s, MSList):
        return MSList(list(range(len(s))))
    return NULL

def _values(i, s, a):
    if isinstance(s, MSMap):
        return MSList(list(s.values()))
    if isinstance(s, str):
        return MSList(list(s))
    if isinstance(s, MSList):
        return MSList(list(s))
    return NULL

def _sum(i, s, a):
    total = 0.0
    if isinstance(s, (MSList,)):
        for v in s:
            total += _to_double(v)
    elif isinstance(s, MSMap):
        for v in s.values():
            total += _to_double(v)
    return _num(total)

def _has_index(i, s, a):
    idx = a[0]
    if isinstance(s, MSList):
        n = len(s)
        k = int(as_number(idx))
        return 1 if (-n <= k < n) else 0
    if isinstance(s, str):
        n = len(s)
        k = int(as_number(idx))
        return 1 if (-n <= k < n) else 0
    if isinstance(s, MSMap):
        return 1 if idx in s else 0
    return NULL

def _index_of(i, s, a):
    value = a[0]
    after = a[1]
    if isinstance(s, MSList):
        start = 0
        if after is not NULL:
            ai = int(as_number(after))
            if ai < -1:
                ai += len(s)
            if ai < -1 or ai >= len(s) - 1:
                return NULL
            start = ai + 1
        for k in range(start, len(s)):
            if ms_eq(s[k], value) == 1:
                return k
        return NULL
    if isinstance(s, str):
        if value is NULL or not isinstance(value, str):
            return NULL
        start = 0
        if after is not NULL:
            ai = int(as_number(after))
            if ai < -1:
                ai += len(s)
            if ai < -1 or ai >= len(s) - 1:
                return NULL
            start = ai + 1
        idx = s.find(value, start)
        return idx if idx >= 0 else NULL
    if isinstance(s, MSMap):
        saw = after is NULL
        for k in s:
            if not saw:
                if ms_eq(k, after) == 1:
                    saw = True
            else:
                if ms_eq(s[k], value) == 1:
                    return k
        return NULL
    return NULL

def _insert(i, s, a):
    index = a[0]
    value = a[1]
    if index is NULL:
        raise RuntimeErr("insert: index argument required")
    if isinstance(s, MSList):
        idx = int(as_number(index))
        if idx < 0:
            idx += len(s) + 1
        if idx < 0 or idx > len(s):
            raise RuntimeErr("insert: index out of range")
        s.insert(idx, value)
        return s
    if isinstance(s, str):
        st = s
        idx = int(as_number(index))
        if idx < 0:
            idx += len(st) + 1
        if idx < 0 or idx > len(st):
            raise RuntimeErr("insert: index out of range")
        ins = display(value)
        return st[:idx] + ins + st[idx:]
    if isinstance(s, MSMap):
        s[index] = value
        return s
    raise RuntimeErr("insert called on invalid type")

def _remove(i, s, a):
    k = a[0]
    if isinstance(s, MSMap):
        if k in s:
            del s[k]
            return 1
        return 0
    if isinstance(s, MSList):
        if k is NULL:
            raise RuntimeErr("argument to 'remove' must not be null")
        idx = int(as_number(k))
        if idx < 0:
            idx += len(s)
        if idx < 0 or idx >= len(s):
            raise RuntimeErr("Index Error (list index out of range)", error_code="E_INDEX")
        del s[idx]
        return NULL
    if isinstance(s, str):
        if k is NULL:
            raise RuntimeErr("argument to 'remove' must not be null")
        sub = display(k)
        pos = s.find(sub)
        if pos < 0:
            return s
        return s[:pos] + s[pos + len(sub):]
    raise RuntimeErr("Type Error: 'remove' requires map, list, or string")

def _replace(i, s, a):
    oldval = a[0]
    newval = a[1]
    maxcount = a[2]
    mc = -1
    if maxcount is not NULL:
        mc = int(as_number(maxcount))
        if mc < 1:
            return s
    count = 0
    if isinstance(s, MSMap):
        changes = []
        for key in s:
            if ms_eq(s[key], oldval) == 1:
                changes.append(key)
                count += 1
                if mc > 0 and count == mc:
                    break
        for key in changes:
            s[key] = newval
        return s
    if isinstance(s, MSList):
        for idx in range(len(s)):
            if ms_eq(s[idx], oldval) == 1:
                s[idx] = newval
                count += 1
                if mc > 0 and count == mc:
                    break
        return s
    if isinstance(s, str):
        oldstr = "" if oldval is NULL else display(oldval)
        if oldstr == "":
            raise RuntimeErr("replace: oldval argument is empty")
        newstr = "" if newval is NULL else display(newval)
        out = s
        idx = 0
        while True:
            pos = out.find(oldstr, idx)
            if pos < 0:
                break
            out = out[:pos] + newstr + out[pos + len(oldstr):]
            idx = pos + len(newstr)
            count += 1
            if mc > 0 and count == mc:
                break
        return out
    raise RuntimeErr("Type Error: 'replace' requires map, list, or string")

def _join(i, s, a):
    delim = a[0]
    if delim is NULL:
        delim = " "
    else:
        delim = display(delim)
    if not isinstance(s, MSList):
        return s
    parts = []
    for v in s:
        parts.append("" if v is NULL else display(v))
    return delim.join(parts)

def _split(i, s, a):
    delim = a[0]
    if delim is NULL:
        delim = " "
    else:
        delim = display(delim)
    maxcount = a[1]
    mc = -1
    if maxcount is not NULL:
        mc = int(as_number(maxcount))
    st = s if isinstance(s, str) else display(s)
    result = MSList()
    pos = 0
    n = len(st)
    while pos < n:
        if mc >= 0 and len(result) == mc - 1:
            next_pos = n
        elif delim == "":
            next_pos = pos + 1
        else:
            next_pos = st.find(delim, pos)
            if next_pos < 0:
                next_pos = n
        result.append(st[pos:next_pos])
        pos = next_pos + len(delim)
        if pos == n and len(delim) > 0:
            result.append("")
    return result

def _lower(i, s, a):
    if isinstance(s, str):
        return s.lower()
    return s

def _upper(i, s, a):
    if isinstance(s, str):
        return s.upper()
    return s

def _slice(i, s, a):
    # END-INCLUSIVE: ``slice(s, i, j)`` includes element ``j``, matching the
    # ``[i:j]`` operator (deliberate divergence from official MiniScript).
    fr = a[0]
    to = a[1]
    if isinstance(s, MSList):
        n = len(s)
        f = int(as_number(fr)) if fr is not NULL else 0
        if f < 0:
            f += n
        if f < 0:
            f = 0
        if f > n:
            f = n
        if to is NULL:
            t = n - 1
        else:
            t = int(as_number(to))
            if t < 0:
                t += n
        if t >= n:
            t = n - 1
        out = MSList()
        if f < n and t >= f and t >= 0:
            out.extend(s[f:t + 1])
        return out
    if isinstance(s, str):
        n = len(s)
        f = int(as_number(fr)) if fr is not NULL else 0
        if f < 0:
            f += n
        if f < 0:
            f = 0
        if f > n:
            f = n
        if to is NULL:
            t = n - 1
        else:
            t = int(as_number(to))
            if t < 0:
                t += n
        if t >= n:
            t = n - 1
        if f >= n or t < f or t < 0:
            return ""
        return s[f:t + 1]
    return NULL

def _value_compare(x, y):
    """Total ordering used by sort (matches the reference Value.Compare)."""
    if x is NULL:
        return 0 if y is NULL else 1
    if y is NULL:
        return -1
    # If either side is a string, compare by display form (string comparison).
    if isinstance(x, str) or isinstance(y, str):
        sx, sy = display(x), display(y)
        return -1 if sx < sy else (1 if sx > sy else 0)
    if isinstance(x, (int, float)) and not isinstance(x, bool) and \
       isinstance(y, (int, float)) and not isinstance(y, bool):
        return -1 if x < y else (1 if x > y else 0)
    # Everything else (lists, maps, functions) compares equal.
    return 0


def _sort(i, s, a):
    bykey = a[0]
    ascending = a[1]
    if not isinstance(s, MSList) or len(s) < 2:
        return s
    asc = truth(ascending) if ascending is not NULL else True

    def key_value(item):
        if bykey is NULL:
            return item
        return _lookup_member(item, bykey)

    def comparator(x, y):
        c = _value_compare(key_value(x), key_value(y))
        return c if asc else -c

    import functools
    s[:] = sorted(s, key=functools.cmp_to_key(comparator))
    return s

def _shuffle(i, s, a):
    if i.rng is None:
        i.rng = _random.Random()
    if isinstance(s, MSList):
        i.rng.shuffle(s)
    elif isinstance(s, MSMap):
        keys = list(s.keys())
        vals = [s[k] for k in keys]
        i.rng.shuffle(vals)
        for k, v in zip(keys, vals):
            s[k] = v
    # Like .sort, shuffle modifies in place AND returns the (now shuffled)
    # collection, so `print x.shuffle` works just like `print x.sort`.
    return s

def _push(i, s, a):
    value = a[0]
    if isinstance(s, MSList):
        s.append(value)
        return s
    if isinstance(s, MSMap):
        # push(value) on a map adds value as a key with value 1 (set-like).
        s[value] = 1
        return s
    raise RuntimeErr("push called on invalid type")

def _pop(i, s, a):
    if isinstance(s, MSList):
        if len(s) < 1:
            return NULL
        return s.pop()
    if isinstance(s, MSMap):
        if len(s) < 1:
            return NULL
        # Map pop/pull both remove and return the first-inserted key.
        key = next(iter(s.keys()))
        del s[key]
        return key
    return NULL

def _pull(i, s, a):
    if isinstance(s, MSList):
        if len(s) < 1:
            return NULL
        return s.pop(0)
    if isinstance(s, MSMap):
        if len(s) < 1:
            return NULL
        key = next(iter(s.keys()))
        del s[key]
        return key
    return NULL

def _range(i, s, a):
    fv = as_number(a[0])
    tv = as_number(a[1])
    step = 1 if tv >= fv else -1
    if a[2] is not NULL:
        step = as_number(a[2])
    if step == 0:
        raise RuntimeErr("range() error (step==0)", error_code="E_RANGE")
    out = MSList()
    v = fv
    if step > 0:
        while v <= tv:
            out.append(_num(v))
            v += step
    else:
        while v >= tv:
            out.append(_num(v))
            v += step
    return out


# ---------------------------------------------------------------------------
# miscellaneous intrinsics
# ---------------------------------------------------------------------------

def _hash(i, s, a):
    v = a[0]
    if v is NULL:
        return 0
    if isinstance(v, MSList):
        h = 0
        for e in v:
            h = (h * 31 + _hash(i, s, [e])) & 0xFFFFFFFF
        return h
    if isinstance(v, MSMap):
        h = 0
        for k in v:
            h = (h * 31 + _hash(i, s, [k]) ^ _hash(i, s, [v[k]])) & 0xFFFFFFFF
        return h
    try:
        return hash(v) & 0x7FFFFFFF
    except TypeError:
        return 0

def _ref_equals(i, s, a):
    x, y = a[0], a[1]
    if isinstance(x, (int, float)) and not isinstance(x, bool) and \
       isinstance(y, (int, float)) and not isinstance(y, bool):
        return 1 if ms_eq(x, y) == 1 else 0
    return 1 if x is y else 0

def _time(i, s, a):
    return _time_mod.monotonic() - i.start_time

def _wait(i, s, a):
    secs = as_number(a[0])
    if secs > 0:
        _time_mod.sleep(secs)
    return NULL

def _print(i, s, a):
    sval, delim = a[0], a[1]
    text = "null" if sval is NULL else display(sval)
    if delim is NULL:
        i.write(text + "\n")
    else:
        i.write(text + display(delim))
    return NULL

# --- host I/O: stdin + file persistence (host-provided; not in core MiniScript)

def _input(i, s, a):
    """Read one line from stdin, optionally printing a prompt first.

    Returns the line without its trailing newline, or NULL at EOF (so callers
    can end a REPL cleanly when input is piped in / exhausted).
    """
    prompt = a[0]
    if prompt is not NULL and prompt != "":
        i.write(display(prompt))
    sys.stdout.flush()
    line = sys.stdin.readline()
    if line == "":
        return NULL
    return line.rstrip("\n").rstrip("\r")

def _fileRead(i, s, a):
    """Return the entire contents of ``path`` as a string, or NULL if the file
    does not exist / cannot be opened."""
    path = a[0]
    if path is NULL:
        raise RuntimeErr("fileRead: path is required")
    try:
        with open(display(path), "r", encoding="utf-8") as f:
            return f.read()
    except OSError:
        return NULL

def _fileWrite(i, s, a):
    """Overwrite ``path`` with ``text`` (UTF-8).  Returns NULL."""
    path = a[0]
    text = a[1]
    if path is NULL:
        raise RuntimeErr("fileWrite: path is required")
    text = "" if text is NULL else display(text)
    with open(display(path), "w", encoding="utf-8") as f:
        f.write(text)
    return NULL

def _intrinsics_map(i, s, a):
    out = MSMap()
    for name, intr in INTRINSICS.items():
        out[name] = intr
    return out

def _version(i, s, a):
    return "miniscript-py 1.0 (language 1.6-compatible)"

def _stack_trace(i, s, a):
    return MSList(list(i.call_stack))

def _yield(i, s, a):
    return NULL

def _pyimport(i, s, a):
    name = a[0]
    if name is NULL:
        raise RuntimeErr("import: module name required", error_code="E_IMPORT")
    if isinstance(name, str):
        return pyimport(name)
    # Allow passing a PythonObject module back through.
    if isinstance(name, PythonObject):
        return name
    raise RuntimeErr("import: module name must be a string", error_code="E_IMPORT")


# helper used by _sort (looks up a member by key, used for byKey sorting)
def _suggest_attr(raw, name):
    """Close matching attribute name on ``raw``, or None (error-path only)."""
    try:
        import difflib
        names = [n for n in dir(raw) if not n.startswith("_")]
        matches = difflib.get_close_matches(name, names, n=1, cutoff=0.6)
        return matches[0] if matches else None
    except Exception:
        return None


def _suggest_map_key(m, name):
    """Close matching key in map ``m``, or None (error-path only)."""
    try:
        import difflib
        matches = difflib.get_close_matches(name, list(m.keys()), n=1, cutoff=0.6)
        return matches[0] if matches else None
    except Exception:
        return None


def _lookup_member(obj, key):
    if isinstance(obj, MSMap):
        if key in obj:
            return obj[key]
        return NULL
    if isinstance(obj, MSList):
        k = int(as_number(key))
        if -len(obj) <= k < len(obj):
            return obj[k]
        return NULL
    if isinstance(obj, str):
        k = int(as_number(key))
        if -len(obj) <= k < len(obj):
            return obj[k]
        return NULL
    return NULL


# ---------------------------------------------------------------------------
# registration
# ---------------------------------------------------------------------------

def _reg(name, impl, params=(), defaults=(), self_style=False):
    INTRINSICS[name] = MSIntrinsic(name, impl, list(params), list(defaults), self_style)


INTRINSICS = {}

# pure numeric / conversion
_reg("abs", _abs, ("x",), (0,))
_reg("acos", _acos, ("x",), (0,))
_reg("asin", _asin, ("x",), (0,))
# atan(y, x=1): with one argument gives arctan(y); with two, atan2(y, x).
INTRINSICS["atan"] = MSIntrinsic("atan", _atan, ["y", "x"], [0, 1], False)
_reg("ceil", _ceil, ("x",), (0,))
_reg("cos", _cos, ("radians",), (0,))
_reg("floor", _floor, ("x",), (0,))
_reg("sin", _sin, ("radians",), (0,))
_reg("sqrt", _sqrt, ("x",), (0,))
_reg("pow", _pow, ("x", "y"), (0, 1))
_reg("tan", _tan, ("radians",), (0,))
_reg("sign", _sign, ("x",), (0,))
_reg("round", _round, ("x", "decimalPlaces"), (0, 0))
_reg("log", _log, ("x", "base"), (0, 10))
_reg("pi", _pi, (), ())
_reg("rnd", _rnd, ("seed",), (NULL,))
_reg("char", _char, ("code",), (0,))
_reg("str", _str, ("x",), ("",))
_reg("val", _val, ("x",), (NULL,), self_style=True)
_reg("code", _code, ("x",), (NULL,), self_style=True)
_reg("bitAnd", _bit("and"), ("x", "y"), (0, 0))
_reg("bitOr", _bit("or"), ("x", "y"), (0, 0))
_reg("bitXor", _bit("xor"), ("x", "y"), (0, 0))
_reg("hash", _hash, ("x",), (NULL,))
_reg("refEquals", _ref_equals, ("a", "b"), (NULL, NULL))
_reg("time", _time, (), ())
_reg("wait", _wait, ("seconds",), (0,))
_reg("version", _version, (), ())
_reg("stackTrace", _stack_trace, (), ())
_reg("yield", _yield, (), ())
_reg("pyimport", _pyimport, ("name",), (NULL,))
_reg("funcRef", _func_ref, (), ())
_reg("number", _number_type, (), ())
_reg("string", _string_type, (), ())
_reg("list", _list_type, (), ())
_reg("map", _map_type, (), ())
_reg("intrinsics", _intrinsics_map, (), ())

# sequence / collection (self_style)
_reg("len", _len, (), (), self_style=True)
_reg("toString", _tostring, (), (), self_style=True)
_reg("indexes", _indexes, (), (), self_style=True)
_reg("values", _values, (), (), self_style=True)
_reg("sum", _sum, (), (), self_style=True)
_reg("hasIndex", _has_index, ("index",), (NULL,), self_style=True)
_reg("indexOf", _index_of, ("value", "after"), (NULL, NULL), self_style=True)
_reg("insert", _insert, ("index", "value"), (NULL, NULL), self_style=True)
_reg("remove", _remove, ("key",), (NULL,), self_style=True)
_reg("replace", _replace, ("oldval", "newval", "maxCount"), (NULL, NULL, NULL), self_style=True)
_reg("join", _join, ("delimiter",), (" ",), self_style=True)
_reg("split", _split, ("delimiter", "maxCount"), (" ", -1), self_style=True)
_reg("lower", _lower, (), (), self_style=True)
_reg("upper", _upper, (), (), self_style=True)
_reg("slice", _slice, ("from", "to"), (0, NULL), self_style=True)
_reg("sort", _sort, ("byKey", "ascending"), (NULL, 1), self_style=True)
_reg("shuffle", _shuffle, (), (), self_style=True)
_reg("push", _push, ("value",), (NULL,), self_style=True)
_reg("pop", _pop, (), (), self_style=True)
_reg("pull", _pull, (), (), self_style=True)
_reg("range", _range, ("from", "to", "step"), (0, 0, NULL))
_reg("print", _print, ("s", "delimiter"), ("", NULL))
_reg("input", _input, ("prompt",), (NULL,))
_reg("fileRead", _fileRead, ("path",), ("",))
_reg("fileWrite", _fileWrite, ("path", "text"), ("", ""))


# ---------------------------------------------------------------------------
# type method tables: which intrinsics are valid members of each built-in type
# ---------------------------------------------------------------------------

# ======================================================================
# === Color intrinsics (injected by patch.py)
# ======================================================================
_reg("colorReset", lambda i,s,a: "\033[0m", (), ())
_reg("colorBold", lambda i,s,a: "\033[1m", (), ())
_reg("colorDim", lambda i,s,a: "\033[2m", (), ())
_reg("colorUnderline", lambda i,s,a: "\033[4m", (), ())
_reg("colorBlink", lambda i,s,a: "\033[5m", (), ())
_reg("colorReverse", lambda i,s,a: "\033[7m", (), ())
_reg("colorHidden", lambda i,s,a: "\033[8m", (), ())

# Foreground 3-bit (standard)
_reg("colorBlack", lambda i,s,a: "\033[30m", (), ())
_reg("colorRed", lambda i,s,a: "\033[31m", (), ())
_reg("colorGreen", lambda i,s,a: "\033[32m", (), ())
_reg("colorYellow", lambda i,s,a: "\033[33m", (), ())
_reg("colorBlue", lambda i,s,a: "\033[34m", (), ())
_reg("colorMagenta", lambda i,s,a: "\033[35m", (), ())
_reg("colorCyan", lambda i,s,a: "\033[36m", (), ())
_reg("colorWhite", lambda i,s,a: "\033[37m", (), ())

# Background 3-bit
_reg("colorBgBlack", lambda i,s,a: "\033[40m", (), ())
_reg("colorBgRed", lambda i,s,a: "\033[41m", (), ())
_reg("colorBgGreen", lambda i,s,a: "\033[42m", (), ())
_reg("colorBgYellow", lambda i,s,a: "\033[43m", (), ())
_reg("colorBgBlue", lambda i,s,a: "\033[44m", (), ())
_reg("colorBgMagenta", lambda i,s,a: "\033[45m", (), ())
_reg("colorBgCyan", lambda i,s,a: "\033[46m", (), ())
_reg("colorBgWhite", lambda i,s,a: "\033[47m", (), ())

# Bright foreground (90-97)
_reg("colorBrightBlack", lambda i,s,a: "\033[90m", (), ())
_reg("colorBrightRed", lambda i,s,a: "\033[91m", (), ())
_reg("colorBrightGreen", lambda i,s,a: "\033[92m", (), ())
_reg("colorBrightYellow", lambda i,s,a: "\033[93m", (), ())
_reg("colorBrightBlue", lambda i,s,a: "\033[94m", (), ())
_reg("colorBrightMagenta", lambda i,s,a: "\033[95m", (), ())
_reg("colorBrightCyan", lambda i,s,a: "\033[96m", (), ())
_reg("colorBrightWhite", lambda i,s,a: "\033[97m", (), ())

# Bright background (100-107)
_reg("colorBgBrightBlack", lambda i,s,a: "\033[100m", (), ())
_reg("colorBgBrightRed", lambda i,s,a: "\033[101m", (), ())
_reg("colorBgBrightGreen", lambda i,s,a: "\033[102m", (), ())
_reg("colorBgBrightYellow", lambda i,s,a: "\033[103m", (), ())
_reg("colorBgBrightBlue", lambda i,s,a: "\033[104m", (), ())
_reg("colorBgBrightMagenta", lambda i,s,a: "\033[105m", (), ())
_reg("colorBgBrightCyan", lambda i,s,a: "\033[106m", (), ())
_reg("colorBgBrightWhite", lambda i,s,a: "\033[107m", (), ())

# 256-color / True-color helpers
def _color_fg_256(i, s, a):
    n = int(as_number(a[0]))
    return "\033[38;5;{}m".format(n)
def _color_bg_256(i, s, a):
    n = int(as_number(a[0]))
    return "\033[48;5;{}m".format(n)
def _color_fg_rgb(i, s, a):
    r = int(as_number(a[0])); g = int(as_number(a[1])); b = int(as_number(a[2]))
    return "\033[38;2;{};{};{}m".format(r, g, b)
def _color_bg_rgb(i, s, a):
    r = int(as_number(a[0])); g = int(as_number(a[1])); b = int(as_number(a[2]))
    return "\033[48;2;{};{};{}m".format(r, g, b)

_reg("colorFg256", _color_fg_256, ("n",), (0,))
_reg("colorBg256", _color_bg_256, ("n",), (0,))
_reg("colorFgRgb", _color_fg_rgb, ("r","g","b"), (0,0,0))
_reg("colorBgRgb", _color_bg_rgb, ("r","g","b"), (0,0,0))
STRING_METHODS = {
    "len", "upper", "lower", "val", "code", "indexOf", "insert", "remove",
    "replace", "split", "hasIndex", "slice", "indexes", "values",
}
LIST_METHODS = {
    "len", "indexes", "values", "sum", "sort", "shuffle", "push", "pop",
    "pull", "insert", "remove", "indexOf", "hasIndex", "slice", "join",
}
MAP_METHODS = {
    "len", "indexes", "values", "hasIndex", "indexOf", "insert", "push",
    "pop", "pull", "remove", "replace",
}
NUMBER_METHODS = set()

TYPE_METHODS = {
    "string": STRING_METHODS,
    "list": LIST_METHODS,
    "map": MAP_METHODS,
    "number": NUMBER_METHODS,
}

# ======================================================================
# === evaluator.py
# ======================================================================
"""Tree-walking evaluator for MiniScript.

The :class:`Interpreter` owns the global frame, the type-extension tables,
the output sink and the call stack.  It walks the AST produced by
:mod:`miniscript.parser`, evaluating expressions and executing statements
with lexical scoping, ``self``/``__isa`` semantics, type extensions, and
the operator/control-flow behaviour of the reference implementation.

Python interop lives here too: :meth:`Interpreter.set_global` exposes a
Python callable (or value) to MiniScript, and :meth:`Interpreter.call` lets
Python invoke a MiniScript function value.
"""

import math
import sys


_ISA = "__isa"
_MAX_ISA_DEPTH = 100


def _is_num(v):
    # type(True) is bool (not int), so bool is excluded automatically without
    # an extra isinstance check -- this is the hot numeric guard on every
    # arithmetic op and comparison.
    t = type(v)
    return t is int or t is float


def _num(v):
    """Normalise a numeric result: integral floats become ints."""
    t = type(v)
    if t is int:
        return v
    if t is float:
        if v == int(v) and abs(v) < 1e15:
            return int(v)
        return v
    if t is bool:
        return int(v)
    return v


def _abs_clamp01(x):
    if x != x:          # NaN
        return 0
    if x < 0:
        x = -x
    if x > 1:
        return 1
    if x < 0:
        return 0
    return x


def _prob(v):
    """Numeric truth value used by ``and``/``or`` (non-numbers -> 0 or 1)."""
    if v is NULL:
        return 0
    if _is_num(v):
        return v
    return 1 if truth(v) else 0


def _truly(v):
    """'truly true' as the reference uses for short-circuiting ``or``."""
    if v is NULL:
        return False
    if _is_num(v):
        return int(v) != 0
    return truth(v)


# ---------------------------------------------------------------------------
# the interpreter
# ---------------------------------------------------------------------------

class Interpreter:
    def __init__(self, output=None):
        self.global_frame = Frame(outer=None, self_val=NULL)
        self.type_extensions = {"string": {}, "list": {}, "map": {}, "number": {}}
        self.call_stack = []
        self.rng = None
        import time as _t
        self.start_time = _t.monotonic()
        self.out = output if output is not None else sys.stdout.write
        self._install_intrinsics()
        self._build_dispatch()
        sys.setrecursionlimit(20000)

    # -- dispatch tables (built once, used on every eval/exec_stmt) ---------

    def _build_dispatch(self):
        """Build the type->bound-method dispatch tables for ``eval`` and
        ``exec_stmt`` (pylua's central dispatch technique).  Built once at
        construction; referenced as ``self._eval_dispatch`` /
        ``self._stmt_dispatch`` on every node evaluation.

        Where an existing handler already has the ``(self, node, frame)``
        signature (eval_binop, eval_call, ...), the table points straight at
        it -- no wrapper closure, one fewer call per dispatch.  The remaining
        entries use small ``_ev_*`` helpers for node types whose logic was
        previously inlined in the eval chain.
        """
        self._eval_dispatch = {
            Var: self._ev_var,
            BinOp: self.eval_binop,
            Call: self.eval_call,
            Member: self._ev_member,
            Index: self._ev_index,
            NullLit: self._ev_null,
            UnaryOp: self.eval_unaryop,
            Power: self._ev_power,
            CompareChain: self.eval_compare_chain,
            ListLit: self._ev_listlit,
            MapLit: self._ev_maplit,
            Slice: self.eval_slice,
            FuncRef: self._ev_funcref,
            IsA: self.eval_isa,
            New: self.eval_new,
            FuncLit: self._ev_funclit,
        }
        self._stmt_dispatch = {
            ExprStmt: self._stmt_expr,
            Assign: self.exec_assign,
            AugAssign: self.exec_aug_assign,
            MultiAssign: self.exec_multi_assign,
            If: self.exec_if,
            Return: self._stmt_return,
            For: self.exec_for,
            While: self.exec_while,
            Break: self._stmt_break,
            Continue: self._stmt_continue,
            Import: self.exec_import,
            FromImport: self.exec_from_import,
        }

    # -- output --------------------------------------------------------------

    def write(self, text):
        self.out(text)

    # -- intrinsics installation --------------------------------------------

    def _install_intrinsics(self):
        for name, intr in I.INTRINSICS.items():
            self.global_frame.vars[name] = intr
        # ``toString`` as a default method on every value type (number, string,
        # list, map).  Numbers have no builtin method set, so the type-extension
        # table is the only lookup path for them; pre-seeding it here makes
        # ``42.toString`` resolve the same as ``str(42)``.
        _ts = I.INTRINSICS["toString"]
        for _tn in ("number", "string", "list", "map"):
            self.type_extensions[_tn]["toString"] = _ts
        # --- Color map global (injected by patch.py) ---
        _im = I.INTRINSICS
        color_map = MSMap({
            "reset": _im["colorReset"],
            "bold": _im["colorBold"], "dim": _im["colorDim"], "underline": _im["colorUnderline"],
            "blink": _im["colorBlink"], "reverse": _im["colorReverse"], "hidden": _im["colorHidden"],
            # Standard fg
            "black": _im["colorBlack"], "red": _im["colorRed"], "green": _im["colorGreen"], "yellow": _im["colorYellow"],
            "blue": _im["colorBlue"], "magenta": _im["colorMagenta"], "cyan": _im["colorCyan"], "white": _im["colorWhite"],
            # Standard bg
            "bgBlack": _im["colorBgBlack"], "bgRed": _im["colorBgRed"], "bgGreen": _im["colorBgGreen"], "bgYellow": _im["colorBgYellow"],
            "bgBlue": _im["colorBgBlue"], "bgMagenta": _im["colorBgMagenta"], "bgCyan": _im["colorBgCyan"], "bgWhite": _im["colorBgWhite"],
            # Bright fg
            "brightBlack": _im["colorBrightBlack"], "brightRed": _im["colorBrightRed"], "brightGreen": _im["colorBrightGreen"],
            "brightYellow": _im["colorBrightYellow"], "brightBlue": _im["colorBrightBlue"], "brightMagenta": _im["colorBrightMagenta"],
            "brightCyan": _im["colorBrightCyan"], "brightWhite": _im["colorBrightWhite"],
            # Bright bg
            "bgBrightBlack": _im["colorBgBrightBlack"], "bgBrightRed": _im["colorBgBrightRed"], "bgBrightGreen": _im["colorBgBrightGreen"],
            "bgBrightYellow": _im["colorBgBrightYellow"], "bgBrightBlue": _im["colorBgBrightBlue"], "bgBrightMagenta": _im["colorBgBrightMagenta"],
            "bgBrightCyan": _im["colorBgBrightCyan"], "bgBrightWhite": _im["colorBgBrightWhite"],
            # Functions
            "fg256": _im["colorFg256"], "bg256": _im["colorBg256"],
            "fgRgb": _im["colorFgRgb"], "bgRgb": _im["colorBgRgb"],
        })
        self.global_frame.vars["color"] = color_map

    # -- public API ----------------------------------------------------------

    def run(self, source, frame=None, filename="<input>"):
        """Tokenise, parse and run ``source``; return the last implicit result."""
        # Store source lines for error snippets.
        self._source_lines = source.splitlines()
        self._filename = filename
        self._source_text = source
        f = frame or self.global_frame
        try:
            stmts = parse(source)
            return self.exec_block(stmts, f)
        except ReturnSignal as r:
            return r.value
        except (BreakSignal, ContinueSignal):
            raise RuntimeErr("'break' or 'continue' outside of a loop",
                             error_code="E_CTRL_FLOW")
        except MiniScriptError as e:
            # Enrich the error with context the raising site may not have.
            if e.source_lines is None:
                e.source_lines = self._source_lines
            if e.line is None:
                node = getattr(self, "_current_node", None)
                line = getattr(node, "line", None) if node is not None else None
                if line is not None:
                    e.line = line
            if e.line is not None and not e.stack:
                e.stack = list(self.call_stack)
            raise

    def exec_block(self, stmts, frame):
        result = NULL
        exec_stmt = self.exec_stmt
        for stmt in stmts:
            result = exec_stmt(stmt, frame)
        return result
    def set_global(self, name, value):
        """Expose a Python value/callable to MiniScript as a global."""
        self.global_frame.vars[name] = self._wrap_python(value, name)

    def get_global(self, name):
        v = self.global_frame.vars.get(name, _NOT_FOUND)
        return NULL if v is _NOT_FOUND else v

    def call(self, fn, args=None):
        """Call a MiniScript function value from Python with positional args."""
        args = args or []
        return self.invoke(fn, [], self.global_frame, self_val=NULL, pre_eval=args)

    # -- statement execution -------------------------------------------------

    def exec_stmt(self, stmt, frame):
        # pylua-style dispatch table: one hash lookup instead of a linear
        # ``is``-chain, and the per-type handlers reference node classes as
        # direct globals (no ``A.X`` LOAD_ATTR).  ``_current_node`` is still
        # set per statement for error-line reporting.
        self._current_node = stmt
        return self._stmt_dispatch[type(stmt)](stmt, frame)

    # -- per-statement-type handlers (table-dispatched from exec_stmt) ------
    # Statement types whose existing handler already has the
    # ``(self, stmt, frame)`` signature (exec_assign, exec_if, ...) are pointed
    # at directly by the table.  Only the four below need a tiny wrapper:
    # ExprStmt evaluates ``stmt.expr``, Return/Break/Continue raise control-
    # flow signals.

    def _stmt_expr(self, stmt, frame):
        return self.eval(stmt.expr, frame)

    def _stmt_return(self, stmt, frame):
        val = self.eval(stmt.value, frame) if stmt.value is not None else NULL
        raise ReturnSignal(val)

    def _stmt_break(self, stmt, frame):
        raise BreakSignal()

    def _stmt_continue(self, stmt, frame):
        raise ContinueSignal()

    def exec_import(self, stmt, frame):
        for modname, alias in stmt.specs:
            mod = pyimport(modname)
            # --- __ms_init__ hook: let the module self-bootstrap ---
            raw = mod.raw
            init_fn = getattr(raw, '__ms_init__', None)
            if callable(init_fn):
                try:
                    init_fn(self)
                except MiniScriptError:
                    raise
                except Exception as e:
                    raise RuntimeErr(
                        "module '{}' init failed: {}".format(modname, e))
            # ---------------------------------------------------------
            frame.vars[alias] = mod
        return NULL

    def exec_from_import(self, stmt, frame):
        mod = pyimport(stmt.module)
        raw = mod.raw
        # --- __ms_init__ hook: let the module self-bootstrap ---
        init_fn = getattr(raw, '__ms_init__', None)
        if callable(init_fn):
            try:
                init_fn(self)
            except MiniScriptError:
                raise
            except Exception as e:
                raise RuntimeErr(
                    "module '{}' init failed: {}".format(stmt.module, e))
        # ---------------------------------------------------------
        for attr, alias in stmt.names:
            try:
                val = getattr(raw, attr)
            except AttributeError:
                raise RuntimeErr("import: '{}' has no attribute '{}'".format(stmt.module, attr), error_code="E_IMPORT")
            frame.vars[alias] = from_python(val, name=attr)
        return NULL

    def exec_assign(self, stmt, frame):
        # Fast path: plain local assignment ``name = expr``.  Evaluating a Var
        # target's location is side-effect-free (just a name read), so it is
        # safe to evaluate the RHS first and write straight to the local frame,
        # skipping eval_target's per-assignment closure allocation, the
        # current-value read, and the ``A.Var`` LOAD_ATTR.  Side-effecting
        # targets (``m[f("L")] = ...``) still go through the general path below,
        # which preserves left-to-right evaluation order.
        tgt = stmt.target
        if type(tgt) is Var:
            name = tgt.name
            if name not in _SCOPE_NAMES:
                value = self.eval(stmt.value, frame)
                if type(value) is MSFunction and value.name is None:
                    value.name = name
                frame.vars[name] = value
                return NULL
        # General path (member/index targets, reserved names).
        store, _ = self.eval_target(stmt.target, frame)
        value = self.eval(stmt.value, frame)
        # Label an anonymous function literal with its binding name, so the
        # call-stack trace can report ``in myFunc`` rather than ``in <function>``.
        if isinstance(value, MSFunction) and value.name is None:
            tgt = stmt.target
            if type(tgt) is A.Var:
                value.name = tgt.name
        store(value)
        return NULL

    def exec_aug_assign(self, stmt, frame):
        store, current = self.eval_target(stmt.target, frame)
        rhs = self.eval(stmt.value, frame)
        result = self.apply_binop(stmt.op, current, rhs)
        store(result)
        return NULL

    def exec_multi_assign(self, stmt, frame):
        # pylua-style multiple assignment.  All RHS values are evaluated BEFORE
        # any target is written, so ``a, b = b, a`` swaps correctly.  A single
        # RHS that is an MSList is unpacked into the targets (mirroring pylua's
        # tuple/list unpack).  After unpacking, target/value counts must match
        # -- pylua raises on mismatch rather than nil-padding, and so do we.
        targets = stmt.targets
        values = [self.eval(v, frame) for v in stmt.values]
        if len(targets) > 1 and len(values) == 1:
            v0 = values[0]
            if type(v0) is MSList:
                values = list(v0)
        nt = len(targets)
        nv = len(values)
        if nt != nv:
            raise RuntimeErr(
                "multiple assignment count mismatch: {} targets, {} values".format(nt, nv),
                error_code="E_ARITY")
        # Targets are resolved left-to-right after the RHS is fully evaluated,
        # matching pylua's ``_eval_assignment`` order.
        for tgt, val in zip(targets, values):
            store, _ = self.eval_target(tgt, frame)
            # Label an anonymous function literal bound to a plain name, so the
            # call-stack trace can report ``in myFunc`` (same convention as
            # exec_assign).
            if type(val) is MSFunction and val.name is None and type(tgt) is Var:
                val.name = tgt.name
            store(val)
        return NULL

    def eval_target(self, target, frame):
        """Evaluate an assignment target's location once.

        Returns ``(store, current_value)`` where ``store`` is a closure that
        writes a new value into the location, and ``current_value`` is the
        value currently held there (used by augmented assignment).  The
        current-value read never raises: a fresh variable or missing key is
        treated as ``null`` so that plain assignment can create new bindings.
        """
        t = type(target)
        if t is Var:
            name = target.name
            if name in _SCOPE_NAMES:
                raise RuntimeErr("cannot assign to reserved name '{}'".format(name), error_code="E_ASSIGN")
            v = frame.get(name)
            current = NULL if v is _NOT_FOUND else v
            def store(value, _f=frame, _n=name):
                _f.vars[_n] = value
            return store, current
        if t is A.Index:
            obj = self.eval(target.obj, frame)
            idx = self.eval(target.index, frame)
            try:
                current = self.get_index(obj, idx)
            except MiniScriptError:
                current = NULL
            def store(value, _o=obj, _i=idx):
                self.set_index(_o, _i, value)
            return store, current
        if t is A.Member:
            obj = self.eval(target.obj, frame)
            name = target.name
            try:
                current = self.lookup_member(obj, name)
            except MiniScriptError:
                current = NULL
            def store(value, _o=obj, _n=name, _f=frame):
                self.set_member(_o, _n, value, _f)
            return store, current
        raise RuntimeErr("invalid assignment target", error_code="E_ASSIGN")

    def exec_if(self, stmt, frame):
        for cond, body in stmt.branches:
            if truth(self.eval(cond, frame)):
                self.exec_block(body, frame)
                return NULL
        if stmt.else_body is not None:
            self.exec_block(stmt.else_body, frame)
        return NULL

    def exec_while(self, stmt, frame):
        _eval = self.eval
        _exec = self.exec_block
        _cond = stmt.cond
        _body = stmt.body
        _truth = truth
        while _truth(_eval(_cond, frame)):
            try:
                _exec(_body, frame)
            except BreakSignal:
                break
            except ContinueSignal:
                continue
        return NULL

    def exec_for(self, stmt, frame):
        iterable = self.eval(stmt.iterable, frame)
        names = stmt.vars
        _vars = frame.vars
        _exec = self.exec_block
        _body = stmt.body
        if len(names) == 1:
            # Fast common path: single loop variable.
            seq = self._iterate(iterable)
            _var = names[0]
            for item in seq:
                _vars[_var] = item
                try:
                    _exec(_body, frame)
                except BreakSignal:
                    break
                except ContinueSignal:
                    continue
            return NULL
        # Multi-variable for: unpack each item into the loop variables.
        # A map yields (key, value) pairs; a list yields its elements which
        # are themselves unpacked (an {key,value} pair map -> key/value, a
        # sub-list -> by position); shorter items pad with NULL.
        n = len(names)
        seq = self._iterate_multi(iterable, n)
        for item in seq:
            for i in range(n):
                _vars[names[i]] = item[i]
            try:
                _exec(_body, frame)
            except BreakSignal:
                break
            except ContinueSignal:
                continue
        return NULL

    def _iterate(self, iterable):
        t = type(iterable)
        if t is MSList or t is list:
            return list(iterable)
        if t is str:
            return list(iterable)
        if isinstance(iterable, (MSList, list)):
            return list(iterable)
        if isinstance(iterable, str):
            return list(iterable)
        if t is MSMap or isinstance(iterable, MSMap):
            out = []
            for k, v in iterable.items():
                pair = MSMap()
                pair["key"] = k
                pair["value"] = v
                out.append(pair)
            return out
        if iterable is NULL:
            return []
        if isinstance(iterable, PythonObject):
            raw = iterable.raw
            try:
                it = iter(raw)
            except TypeError:
                raise RuntimeErr("cannot iterate over {}".format(type_name(iterable)), error_code="E_TYPE")
            return [from_python(x) for x in it]
        raise RuntimeErr("cannot iterate over {}".format(type_name(iterable)), error_code="E_TYPE")

    def _iterate_multi(self, iterable, n):
        """Yield length-n tuples for multi-variable ``for`` loops.

        Maps unpack as (key, value) pairs; lists unpack each element by
        position (an element that is an ``{key,value}`` pair map unpacks as
        its key/value, a sub-list unpacks element-by-element).  Items shorter
        than ``n`` are padded with NULL, longer ones truncated.
        """
        if isinstance(iterable, MSMap):
            out = []
            for k, v in iterable.items():
                tup = [k, v]
                if len(tup) >= n:
                    out.append(tuple(tup[:n]))
                else:
                    out.append(tuple(tup + [NULL] * (n - len(tup))))
            return out
        if isinstance(iterable, MSList):
            return [self._unpack_item(item, n) for item in iterable]
        if isinstance(iterable, str):
            if n == 1:
                return [(iterable[i],) for i in range(len(iterable))]
            return [(iterable[i],) + (NULL,) * (n - 1)
                    for i in range(len(iterable))]
        if iterable is NULL:
            return []
        if isinstance(iterable, PythonObject):
            raw = iterable.raw
            try:
                it = iter(raw)
            except TypeError:
                raise RuntimeErr("cannot iterate over {}".format(type_name(iterable)), error_code="E_TYPE")
            return [self._unpack_item(from_python(x), n) for x in it]
        raise RuntimeErr("cannot iterate over {}".format(type_name(iterable)), error_code="E_TYPE")

    def _unpack_item(self, item, n):
        if isinstance(item, MSList):
            vals = list(item)
        elif isinstance(item, MSMap) and "key" in item and "value" in item:
            # an iteration pair-map from _iterate -> unpack as (key, value)
            vals = [item["key"], item["value"]]
        elif isinstance(item, MSMap):
            vals = list(item.values())
        else:
            vals = [item]
        if len(vals) >= n:
            return tuple(vals[:n])
        return tuple(vals + [NULL] * (n - len(vals)))

    # -- assignment targets --------------------------------------------------

    def set_member(self, obj, name, value, frame):
        if isinstance(obj, NamespaceRef):
            target_frame = self._namespace_frame(obj)
            if target_frame is None:
                raise RuntimeErr("no {} scope to assign to".format(obj.kind))
            target_frame.vars[name] = value
            return
        if isinstance(obj, TypeMarker):
            self.type_extensions[obj.name][name] = value
            return
        if isinstance(obj, MSMap):
            obj[name] = value
            return
        if isinstance(obj, PythonObject):
            try:
                setattr(obj.raw, name, to_python(value, self))
            except (AttributeError, TypeError) as e:
                raise RuntimeErr("cannot set attribute '{}': {}".format(name, e))
            return
        raise RuntimeErr("cannot set member '{}' on {}".format(name, type_name(obj)), error_code="E_ASSIGN")

    def set_index(self, obj, idx, value):
        if isinstance(obj, MSList):
            i = as_index(idx)
            if i < 0:
                i += len(obj)
            if i < 0 or i >= len(obj):
                raise RuntimeErr("Index Error (list index {} out of range)".format(idx), error_code="E_INDEX")
            obj[i] = value
            return
        if isinstance(obj, MSMap):
            key = idx
            obj[key] = value
            return
        if isinstance(obj, PythonObject):
            try:
                obj.raw[to_python(idx, self)] = to_python(value, self)
            except (KeyError, IndexError, TypeError) as e:
                raise RuntimeErr("Index Error: {}".format(e), error_code="E_INDEX")
            return
        if obj is NULL:
            raise RuntimeErr("Null Reference Exception: can't index into null", error_code="E_NULL")
        raise RuntimeErr("cannot index-assign on {}".format(type_name(obj)), error_code="E_TYPE")

    def _namespace_frame(self, ns):
        if ns.kind == "locals":
            return ns.frame
        if ns.kind == "outer":
            # lookup_var_ref already stored the enclosing frame in ns.frame.
            return ns.frame
        if ns.kind == "globals":
            f = ns.frame
            while f.outer is not None:
                f = f.outer
            return f
        return None

    # -- expression evaluation ----------------------------------------------
    def eval(self, node, frame):
        # Note: ``self._current_node`` is intentionally NOT updated here.  It
        # is set once per statement in ``exec_stmt`` (for error line
        # reporting); updating it on every sub-expression eval was a per-node
        # attribute store on the single most-called method.  Runtime errors
        # therefore report the enclosing statement's line, which is the
        # behavior of most interpreters.
        #
        # Dispatch (pylua-style type->method table): Num and Str -- the
        # cheapest and most frequent nodes -- are handled inline so they skip
        # even the dict lookup; every other node type goes through
        # ``self._eval_dispatch[type(node)]``, one hash lookup instead of a
        # linear ``is``-chain scan.  The table is built once in
        # ``_build_dispatch``.
        t = type(node)
        if t is Num or t is Str:
            return node.value
        return self._eval_dispatch[t](node, frame)

    # -- per-node-type eval handlers (table-dispatched from eval) -----------
    # Only node types whose logic was previously inlined in the eval chain
    # get a helper here; types with an existing ``(self, node, frame)``
    # handler (eval_binop, eval_call, eval_unaryop, eval_compare_chain,
    # eval_slice, eval_isa, eval_new) are pointed at directly by the table,
    # avoiding a wrapper call per dispatch.

    def _ev_var(self, node, frame):
        # Inlined eval_var with the local-hit fast path open-coded: resolve
        # the name through the scope chain and auto-invoke zero-arg
        # function/intrinsic values referenced by bare name (a MiniScript
        # language feature).  Falls back to lookup_var_ref only on a miss,
        # so the scope walk / scope-name handling / suggestions stay in one
        # place.
        name = node.name
        val = frame.vars.get(name, _NOT_FOUND)
        if val is _NOT_FOUND:
            val = self.lookup_var_ref(name, frame)
        tv = type(val)
        if tv is MSFunction or tv is MSIntrinsic:
            return self.invoke(val, [], frame, self_val=NULL)
        return val

    def _ev_member(self, node, frame):
        obj = self.eval(node.obj, frame)
        val = self.lookup_member(obj, node.name)
        tv = type(val)
        if tv is MSFunction or tv is MSIntrinsic:
            return self.invoke(val, [], frame, self_val=obj)
        return val

    def _ev_index(self, node, frame):
        obj = self.eval(node.obj, frame)
        idx = self.eval(node.index, frame)
        return self.get_index(obj, idx)

    def _ev_null(self, node, frame):
        return NULL

    def _ev_power(self, node, frame):
        a = self.eval(node.left, frame)
        b = self.eval(node.right, frame)
        return self.op_pow(a, b)

    def _ev_listlit(self, node, frame):
        return MSList([self.eval(e, frame) for e in node.elements])

    def _ev_maplit(self, node, frame):
        m = MSMap()
        for k_node, v_node in node.pairs:
            k = self.eval(k_node, frame)
            v = self.eval(v_node, frame)
            m[k] = v
        return m

    def _ev_funcref(self, node, frame):
        val, _ = self.eval_ref(node.operand, frame)
        return val

    def _ev_funclit(self, node, frame):
        return MSFunction(node.params, node.body, frame)

    def eval_var(self, name, frame):
        val = self.lookup_var_ref(name, frame)
        # Auto-invoke zero-arg function/intrinsic values referenced by bare
        # name (a MiniScript language feature).  type()+is is cheaper than
        # isinstance and safe here -- MSFunction/MSIntrinsic have no subclasses.
        tv = type(val)
        if tv is MSFunction or tv is MSIntrinsic:
            return self.invoke(val, [], frame, self_val=NULL)
        return val

    def _suggest_identifier(self, name, frame):
        """Return a close in-scope match for ``name``, or None.

        Used to produce a ``did you mean '...'?`` hint when an identifier is
        undefined -- the single most common MiniScript mistake is a typo.
        """
        try:
            import difflib
            names = set()
            f = frame
            while f is not None:
                names.update(f.vars.keys())
                f = f.outer
            if self.global_frame is not None:
                names.update(self.global_frame.vars.keys())
            matches = difflib.get_close_matches(name, list(names), n=1, cutoff=0.6)
            return matches[0] if matches else None
        except Exception:
            return None

    def lookup_var_ref(self, name, frame):
        # Inlined Frame.get walk: avoids a per-lookup method call on the
        # hottest read path.  The reserved scope names (self/locals/outer/
        # globals) never live in frame.vars (blocked in eval_target), so they
        # fall through to the _SCOPE_NAMES check only on a miss.
        vars = frame.vars
        v = vars.get(name, _NOT_FOUND)
        if v is _NOT_FOUND:
            f = frame.outer
            while f is not None:
                v = f.vars.get(name, _NOT_FOUND)
                if v is not _NOT_FOUND:
                    break
                f = f.outer
            if v is _NOT_FOUND:
                if name in _SCOPE_NAMES:
                    if name == "self":
                        return frame.self_val
                    if name == "locals":
                        return NamespaceRef("locals", frame)
                    if name == "outer":
                        return NamespaceRef("outer", frame.outer) if frame.outer else NULL
                    return NamespaceRef("globals", frame)
                sug = self._suggest_identifier(name, frame)
                raise RuntimeErr(
                    "Undefined identifier: {}".format(name),
                    error_code="E_UNDEFINED",
                    hint="did you mean '{}'?".format(sug) if sug else None)
        return v

    def eval_ref(self, node, frame):
        """Evaluate a node for use as a callable, returning (value, self)."""
        if type(node) is A.Var:
            return self.lookup_var_ref(node.name, frame), NULL
        if type(node) is A.Member:
            obj = self.eval(node.obj, frame)
            return self.lookup_member(obj, node.name), obj
        if type(node) is A.Index:
            obj = self.eval(node.obj, frame)
            idx = self.eval(node.index, frame)
            return self.get_index(obj, idx), obj
        if type(node) is A.FuncRef:
            return self.eval_ref(node.operand, frame)
        return self.eval(node, frame), NULL

    def eval_call(self, node, frame):
        func = node.func
        if type(func) is A.Member:
            obj = self.eval(func.obj, frame)
            fn = self.lookup_member(obj, func.name)
            return self.invoke(fn, node.args, frame, self_val=obj)
        if type(func) is A.Index:
            obj = self.eval(func.obj, frame)
            idx = self.eval(func.index, frame)
            fn = self.get_index(obj, idx)
            return self.invoke(fn, node.args, frame, self_val=obj)
        fn, self_val = self.eval_ref(func, frame)
        return self.invoke(fn, node.args, frame, self_val=self_val)

    def eval_binop(self, node, frame):
        c = node.code
        if c == 1:                      # and
            left = self.eval(node.left, frame)
            fa = _prob(left)
            if fa == 0:
                return 0
            right = self.eval(node.right, frame)
            return _abs_clamp01(fa * _prob(right))
        if c == 2:                      # or
            left = self.eval(node.left, frame)
            if _truly(left):
                return 1
            right = self.eval(node.right, frame)
            fa = _prob(left)
            fb = _prob(right)
            return _abs_clamp01(fa + fb - fa * fb)
        a = self.eval(node.left, frame)
        b = self.eval(node.right, frame)
        # Numeric fast path: the overwhelmingly common case (int/float
        # arithmetic and comparisons) is resolved inline here, skipping the
        # apply_binop -> op_X / ms_eq / ms_cmp indirection (two extra method
        # calls per operator).  Semantics match the slow path exactly:
        # _num normalises integral floats; division/modulo/pow mirror op_div
        # /op_mod/op_pow (incl. divide-by-zero -> inf/nan); comparisons match
        # ms_eq/ms_cmp for numbers.  Operator selection uses the int code
        # precomputed on the node (see _BINOP_CODES).
        if _is_num(a) and _is_num(b):
            if c == 3:                  # +
                return _num(a + b)
            if c == 4:                  # -
                return _num(a - b)
            if c == 5:                  # *
                return _num(a * b)
            if c == 6:                  # /
                if b == 0:
                    if a > 0:
                        return math.inf
                    if a < 0:
                        return -math.inf
                    return math.nan
                return _num(a / b)
            if c == 7:                  # %
                if b == 0:
                    return math.nan
                return _num(math.fmod(a, b))
            if c == 8:                  # ^
                try:
                    r = math.pow(a, b)
                except (ValueError, OverflowError):
                    return NULL
                if r != r or r in (math.inf, -math.inf):
                    return r
                return _num(r)
            if c == 9:
                return 1 if a == b else 0
            if c == 10:
                return 1 if a != b else 0
            if c == 11:
                return 1 if a < b else 0
            if c == 12:
                return 1 if a > b else 0
            if c == 13:
                return 1 if a <= b else 0
            if c == 14:
                return 1 if a >= b else 0
        return self.apply_binop(node.op, a, b)

    def apply_binop(self, op, a, b):
        if op == "+":
            return self.op_add(a, b)
        if op == "-":
            return self.op_sub(a, b)
        if op == "*":
            return self.op_mul(a, b)
        if op == "/":
            return self.op_div(a, b)
        if op == "%":
            return self.op_mod(a, b)
        if op == "^":
            return self.op_pow(a, b)
        if op == "==":
            return ms_eq(a, b)
        if op == "!=":
            return 1 - ms_eq(a, b)
        if op in ("<", ">", "<=", ">="):
            c = ms_cmp(a, b)
            if c is NULL:
                return NULL
            if op == "<":
                return 1 if c < 0 else 0
            if op == ">":
                return 1 if c > 0 else 0
            if op == "<=":
                return 1 if c <= 0 else 0
            return 1 if c >= 0 else 0
        raise RuntimeErr("unknown operator {}".format(op))

    def eval_unaryop(self, node, frame):
        v = self.eval(node.operand, frame)
        if node.op == "-":
            return -as_number(v)
        if node.op == "not":
            if _is_num(v):
                return 1 - _abs_clamp01(v)
            return 0 if truth(v) else 1
        raise RuntimeErr("unknown unary operator {}".format(node.op))

    def eval_isa(self, node, frame):
        x = self.eval(node.obj, frame)
        tt = self.eval(node.type_expr, frame)
        return self.op_isa(x, tt)

    def eval_compare_chain(self, node, frame):
        # A comparison chain combines results by multiplication: the chain
        # is true (1) only if every comparison is true.  Each operand is
        # evaluated once, left to right, and reused on the next comparison.
        vprev = self.eval(node.operands[0], frame)
        result = None
        for i, op in enumerate(node.ops):
            vnext = self.eval(node.operands[i + 1], frame)
            c = self._compare(op, vprev, vnext)
            if i == 0:
                result = c
            else:
                a = 0 if result is NULL else result
                b = 0 if c is NULL else c
                result = _num(a * b)
            vprev = vnext
        return result if result is not None else NULL

    @staticmethod
    def _compare(op, a, b):
        if op == "==":
            return ms_eq(a, b)
        if op == "!=":
            return 1 - ms_eq(a, b)
        c = ms_cmp(a, b)
        if c is NULL:
            return NULL
        if op == "<":
            return 1 if c < 0 else 0
        if op == ">":
            return 1 if c > 0 else 0
        if op == "<=":
            return 1 if c <= 0 else 0
        return 1 if c >= 0 else 0

    def eval_new(self, node, frame):
        parent = self.eval(node.parent, frame)
        if not isinstance(parent, MSMap):
            raise RuntimeErr("new: parent must be a map")
        obj = MSMap()
        obj[_ISA] = parent
        return obj

    def eval_slice(self, node, frame):
        # NOTE: this build uses END-INCLUSIVE slice semantics, i.e. ``x[i:j]``
        # includes element ``j``.  This is a deliberate divergence from official
        # MiniScript (which is end-exclusive, matching the C++ reference and
        # QuickRef.md ``x[1:3] // [4, 6]``).  Open-ended slices (``[i:]``,
        # ``[:j]``, ``[:]``) and negative indices otherwise behave as usual.
        obj = self.eval(node.obj, frame)
        start = self.eval(node.start, frame) if node.start is not None else NULL
        end = self.eval(node.end, frame) if node.end is not None else NULL
        if isinstance(obj, MSList):
            n = len(obj)
            f = int(as_number(start)) if start is not NULL else 0
            if f < 0:
                f += n
            if f < 0:
                f = 0
            if f > n:
                f = n
            # end index ``j`` is inclusive; an omitted end means "to the end".
            if end is NULL:
                t = n - 1
            else:
                t = int(as_number(end))
                if t < 0:
                    t += n
            if t >= n:
                t = n - 1
            out = MSList()
            if f < n and t >= f and t >= 0:
                out.extend(obj[f:t + 1])
            return out
        if isinstance(obj, str):
            n = len(obj)
            f = int(as_number(start)) if start is not NULL else 0
            if f < 0:
                f += n
            if f < 0:
                f = 0
            if f > n:
                f = n
            if end is NULL:
                t = n - 1
            else:
                t = int(as_number(end))
                if t < 0:
                    t += n
            if t >= n:
                t = n - 1
            if f >= n or t < f or t < 0:
                return ""
            return obj[f:t + 1]
        raise RuntimeErr("cannot slice {}".format(type_name(obj)))

    # -- operators -----------------------------------------------------------

    def op_add(self, a, b):
        if _is_num(a) and _is_num(b):
            return _num(a + b)
        if isinstance(a, str) or isinstance(b, str):
            if a is NULL:
                return b
            if b is NULL:
                return a
            return display(a) + display(b)
        if isinstance(a, MSList):
            if not isinstance(b, MSList):
                raise RuntimeErr("Type Error: list concatenation requires a list")
            r = MSList(a)
            r.extend(b)
            return r
        if isinstance(a, MSMap):
            if not isinstance(b, MSMap):
                raise RuntimeErr("Type Error: map combination requires a map")
            r = MSMap()
            for k, v in a.items():
                r[k] = v
            for k, v in b.items():
                r[k] = v
            return r
        if a is NULL and _is_num(b):
            return _num(b)
        if b is NULL and _is_num(a):
            return _num(a)
        if a is NULL or b is NULL:
            return NULL
        return NULL

    def op_sub(self, a, b):
        if _is_num(a) and _is_num(b):
            return _num(a - b)
        if isinstance(a, str):
            if b is NULL:
                return a
            sb = display(b) if not isinstance(b, str) else b
            if a.endswith(sb):
                return a[:len(a) - len(sb)]
            return a
        if a is NULL and _is_num(b):
            return _num(-b)
        if b is NULL and _is_num(a):
            return _num(a)
        return NULL

    def op_mul(self, a, b):
        if _is_num(a) and _is_num(b):
            return _num(a * b)
        if isinstance(a, str):
            if not _is_num(b):
                raise RuntimeErr("Type Error: string replication requires a number")
            return self._replicate_str(a, b)
        if isinstance(a, MSList):
            if not _is_num(b):
                raise RuntimeErr("Type Error: list replication requires a number")
            return self._replicate_list(a, b)
        if _is_num(a) and isinstance(b, str):
            return NULL       # number * string is not supported (returns null)
        if _is_num(a) and isinstance(b, MSList):
            return NULL
        return NULL

    def op_div(self, a, b):
        if _is_num(a) and _is_num(b):
            if b == 0:
                if a > 0:
                    return math.inf
                if a < 0:
                    return -math.inf
                return math.nan
            return _num(a / b)
        if isinstance(a, str):
            if not _is_num(b):
                raise RuntimeErr("Type Error: string division requires a number")
            if b == 0:
                return NULL
            return self._replicate_str(a, 1.0 / b)
        if isinstance(a, MSList):
            if not _is_num(b):
                raise RuntimeErr("Type Error: list division requires a number")
            if b == 0:
                return NULL
            return self._replicate_list(a, 1.0 / b)
        return NULL

    def op_mod(self, a, b):
        if _is_num(a) and _is_num(b):
            if b == 0:
                return math.nan
            return _num(math.fmod(a, b))
        return NULL

    def op_pow(self, a, b):
        if _is_num(a) and _is_num(b):
            try:
                r = math.pow(a, b)
            except (ValueError, OverflowError):
                return NULL
            if r != r or r in (math.inf, -math.inf):
                return r
            return _num(r)
        return NULL

    def _replicate_str(self, s, factor):
        if factor != factor or factor in (math.inf, -math.inf):
            return NULL
        if factor <= 0:
            return ""
        repeats = int(factor)
        extra = int(len(s) * (factor - repeats))
        return s * repeats + s[:extra]

    def _replicate_list(self, lst, factor):
        if factor != factor or factor in (math.inf, -math.inf):
            return NULL
        if factor <= 0:
            return MSList()
        if len(lst) == 0:
            return MSList()
        count = int(len(lst) * factor)
        out = MSList()
        for i in range(count):
            out.append(lst[i % len(lst)])
        return out

    def op_isa(self, x, tt):
        if tt is NULL:
            return 1 if x is NULL else 0
        if isinstance(tt, TypeMarker):
            if tt is NUMBER_TYPE:
                return 1 if _is_num(x) else 0
            if tt is STRING_TYPE:
                return 1 if isinstance(x, str) else 0
            if tt is LIST_TYPE:
                return 1 if isinstance(x, MSList) else 0
            if tt is MAP_TYPE:
                return 1 if isinstance(x, MSMap) else 0
            if tt is FUNCTION_TYPE:
                return 1 if (isinstance(x, (MSFunction, MSIntrinsic)) or
                             (isinstance(x, PythonObject) and callable(x.raw))) else 0
            return 0
        if isinstance(tt, MSMap):
            if not isinstance(x, MSMap):
                return 0
            depth = 0
            parent = x.get(_ISA)
            while parent is not None and parent is not NULL:
                if parent is tt:
                    return 1
                if not isinstance(parent, MSMap):
                    return 0
                if depth > _MAX_ISA_DEPTH:
                    raise RuntimeErr("__isa depth exceeded (reference loop?)")
                parent = parent.get(_ISA)
                depth += 1
            return 0
        return 0

    # -- member / index lookup ----------------------------------------------

    def lookup_member(self, obj, name):
        # Hot path: dispatch by exact type (identity compare) with the common
        # container/string/number cases first.  ``type_extensions`` is bound
        # once; the method/type sets and INTRINSICS are referenced as direct
        # module globals (one LOAD_GLOBAL beats LOAD_GLOBAL + LOAD_ATTR).
        t = type(obj)
        te = self.type_extensions
        if t is MSMap:
            v = self._map_lookup(obj, name)
            if v is not _NOT_FOUND:
                return v
            ext = te["map"].get(name, _NOT_FOUND)
            if ext is not _NOT_FOUND:
                return ext
            if name in MAP_METHODS:
                return INTRINSICS[name]
            # ``__isa`` is the isa-chain link; a map with no parent has a null
            # ``__isa`` rather than raising, so callers can walk
            # ``p = p.__isa`` until null (used by the deepIsa benchmark).
            if name == _ISA:
                return NULL
            sug = _suggest_map_key(obj, name)
            raise RuntimeErr(
                "Key Error: '{}' not found".format(name)
                + (" -- did you mean '{}'?".format(sug) if sug else ""))
        if t is MSList:
            ext = te["list"].get(name, _NOT_FOUND)
            if ext is not _NOT_FOUND:
                return ext
            if name in LIST_METHODS:
                return INTRINSICS[name]
            raise RuntimeErr("Key Error: '{}' not found in list".format(name))
        if t is str:
            ext = te["string"].get(name, _NOT_FOUND)
            if ext is not _NOT_FOUND:
                return ext
            if name in STRING_METHODS:
                return INTRINSICS[name]
            raise RuntimeErr("Key Error: '{}' not found in string".format(name))
        if t is int or t is float:
            ext = te["number"].get(name, _NOT_FOUND)
            if ext is not _NOT_FOUND:
                return ext
            raise RuntimeErr("Key Error: '{}' not found in number".format(name))
        if t is NamespaceRef:
            f = self._namespace_frame(obj)
            if f is None:
                return NULL
            return f.vars.get(name, NULL)
        if t is PythonObject:
            raw = obj.raw
            try:
                attr = getattr(raw, name)
            except AttributeError:
                sug = _suggest_attr(raw, name)
                raise RuntimeErr(
                    "AttributeError: '{}' has no attribute '{}'".format(obj.name, name)
                    + (" -- did you mean '{}'?".format(sug) if sug else ""),
                    error_code="E_MEMBER")
            return from_python(attr, name=name)
        if t is TypeMarker:
            ext = te[obj.name].get(name, _NOT_FOUND)
            if ext is not _NOT_FOUND:
                return ext
            raise RuntimeErr("Key Error: '{}' not found on type {}".format(name, obj.name))
        if obj is NULL:
            raise RuntimeErr("Null Reference Exception: can't access member of null", error_code="E_NULL")
        raise RuntimeErr("cannot get member '{}' of {}".format(name, type_name(obj)))

    def _map_lookup(self, m, key):
        depth = 0
        cur = m
        while isinstance(cur, MSMap):
            if key in cur:
                return cur[key]
            parent = cur.get(_ISA)
            if parent is None or parent is NULL:
                break
            cur = parent
            depth += 1
            if depth > _MAX_ISA_DEPTH:
                raise RuntimeErr("__isa depth exceeded (reference loop?)")
        return _NOT_FOUND

    def get_index(self, obj, idx):
        t = type(obj)
        if t is MSList:
            i = as_index(idx)
            n = len(obj)
            if i < 0:
                i += n
            if i < 0 or i >= n:
                raise RuntimeErr("Index Error (list index {} out of range; length {})".format(idx, n), error_code="E_INDEX")
            return obj[i]
        if t is str:
            i = as_index(idx)
            n = len(obj)
            if i < 0:
                i += n
            if i < 0 or i >= n:
                raise RuntimeErr("Index Error (string index {} out of range; length {})".format(idx, n), error_code="E_INDEX")
            return obj[i]
        if t is MSMap:
            v = self._map_lookup(obj, idx if idx is not NULL else None)
            if v is _NOT_FOUND:
                raise RuntimeErr("Key Error: {} not found".format(code_form(idx, 1)))
            return v
        if t is PythonObject:
            try:
                return from_python(obj.raw[to_python(idx, self)], name=obj.name)
            except MiniScriptError:
                raise
            except (KeyError, IndexError, TypeError) as e:
                raise RuntimeErr("Index Error: {}".format(e), error_code="E_INDEX")
        if obj is NULL:
            raise RuntimeErr("Null Reference Exception: can't index into null", error_code="E_NULL")
        raise RuntimeErr("cannot index {}".format(type_name(obj)), error_code="E_TYPE")

    # -- invocation ----------------------------------------------------------

    def _snapshot_stack(self, exc):
        """Attach the current call stack to ``exc`` if it has none yet.

        Called from function-call ``finally`` blocks while an exception is
        propagating, *before* the call frame is popped -- so the recorded
        stack reflects the chain of active calls at the point the error was
        raised.  The innermost frame's finally snapshots first; outer frames
        see ``exc.stack`` already set and leave it alone.
        """
        if isinstance(exc, MiniScriptError) and not exc.stack:
            exc.stack = list(self.call_stack)

    def invoke(self, fn, arg_nodes, frame, self_val=NULL, pre_eval=None):
        args = pre_eval if pre_eval is not None else [self.eval(a, frame) for a in arg_nodes]
        # Exact-type dispatch first (identity compares, no MRO walk); the
        # isinstance chain below still covers exotic subclasses.
        tfn = type(fn)
        if tfn is MSFunction:
            return self._call_user_function(fn, args, self_val)
        if tfn is MSIntrinsic:
            self_bind, bound = self._bind_intrinsic(fn, args, self_val)
            try:
                self.call_stack.append(fn.name)
                return fn.impl(self, self_bind, bound)
            except MiniScriptError as e:
                self._snapshot_stack(e)
                raise
            finally:
                self.call_stack.pop()
        if tfn is PythonObject:
            raw = fn.raw
            if callable(raw):
                py_args = [to_python(a, self) for a in args]
                name = fn.name or "<python>"
                try:
                    self.call_stack.append(name)
                    result = raw(*py_args)
                except MiniScriptError as e:
                    self._snapshot_stack(e)
                    raise
                except Exception as e:
                    rerr = RuntimeErr("{}: {}".format(name, e))
                    self._snapshot_stack(rerr)
                    raise rerr
                finally:
                    self.call_stack.pop()
                return from_python(result, name=name)
            # Calling a non-callable Python object: 0 args -> itself, else error.
            if not args:
                return fn
            raise RuntimeErr("Too Many Arguments (value is not callable)", error_code="E_CALL")
        # Calling a non-function: 0 args -> itself, else error.
        if not args:
            return fn
        if tfn is _Null:
            raise RuntimeErr("Null Reference Exception: calling null", error_code="E_NULL")
        if isinstance(fn, MSFunction):
            return self._call_user_function(fn, args, self_val)
        if isinstance(fn, MSIntrinsic):
            self_bind, bound = self._bind_intrinsic(fn, args, self_val)
            try:
                self.call_stack.append(fn.name)
                return fn.impl(self, self_bind, bound)
            except MiniScriptError as e:
                self._snapshot_stack(e)
                raise
            finally:
                self.call_stack.pop()
        if fn is NULL:
            raise RuntimeErr("Null Reference Exception: calling null", error_code="E_NULL")
        raise RuntimeErr("Too Many Arguments (value is not a function)", error_code="E_CALL")

    def _call_user_function(self, fn, args, self_val):
        new_frame = Frame(outer=fn.closure, self_val=self_val)
        params = fn.params
        nargs = len(args)
        nparams = len(params)
        if nargs > nparams:
            raise RuntimeErr(
                "Too Many Arguments to function{}: expected at most {}, got {}".format(
                    " {}".format(fn.name) if fn.name else "",
                    nparams, nargs),
                error_code="E_ARITY")
        fvars = new_frame.vars
        for i, (pname, default) in enumerate(params):
            if i < nargs:
                fvars[pname] = args[i]
            elif default is not None:
                # default expressions evaluate in the function's closure
                fvars[pname] = self.eval(default, fn.closure)
            else:
                fvars[pname] = NULL
        name = fn.name or "<function>"
        try:
            self.call_stack.append(name)
            self.exec_block(fn.body, new_frame)
        except ReturnSignal as r:
            return r.value
        except (BreakSignal, ContinueSignal):
            rerr = RuntimeErr("'break' or 'continue' outside of a loop")
            self._snapshot_stack(rerr)
            raise rerr
        except MiniScriptError as e:
            self._snapshot_stack(e)
            raise
        finally:
            self.call_stack.pop()
        return NULL

    def _bind_intrinsic(self, intr, args, self_val):
        pn = intr.param_names
        df = intr.defaults
        if self_val is not NULL:
            self_bind = self_val
            explicit = args
        else:
            if intr.self_style:
                if args:
                    self_bind = args[0]
                    explicit = args[1:]
                else:
                    self_bind = NULL
                    explicit = []
            else:
                self_bind = NULL
                explicit = args
        if intr.variadic:
            # Python interop wrappers take all positional args as-is.
            return self_bind, list(explicit)
        if len(explicit) > len(pn):
            raise RuntimeErr(
                "Too Many Arguments to {}: expected at most {}, got {}".format(
                    intr.name, len(pn), len(explicit)),
                error_code="E_ARITY")
        bound = []
        for i in range(len(pn)):
            if i < len(explicit):
                bound.append(explicit[i])
            else:
                bound.append(df[i])
        return self_bind, bound

    # -- python interop: wrapping callables ---------------------------------

    def _wrap_python(self, value, name):
        """Convert a Python value for storage as a MiniScript global.

        Uses the canonical :func:`from_python` converter, so callables,
        modules and class instances become :class:`PythonObject` wrappers
        (callable and member-accessible from MiniScript) and primitives map
        to their native MiniScript equivalents.
        """
        return from_python(value, name)

# ======================================================================
# === __init__.py (public API)
# ======================================================================
"""miniscript-py: a MiniScript interpreter with Python interoperability.

Public API
----------
* :class:`Interpreter` -- the tree-walking interpreter.  Construct one,
  optionally expose Python values/callables with :meth:`Interpreter.set_global`
  or :func:`register_module`, then call :meth:`Interpreter.run`.
* :func:`evaluate` -- convenience wrapper that runs a string of MiniScript
  and returns the value of the last statement.
* :func:`to_python` / :func:`from_python` -- convert values between the two
  languages.
* Value types: :data:`NULL`, :class:`MSList`, :class:`MSMap`,
  :class:`MSFunction`, :class:`MSIntrinsic`.
* Errors: :class:`MiniScriptError` (base), :class:`LexerError`,
  :class:`ParseError`, :class:`RuntimeErr`.

Example
-------
::

    from miniscript import Interpreter, from_python, to_python

    interp = Interpreter()
    interp.set_global("greet", lambda name: "Hello, " + name + "!")
    interp.run('print greet("World")')

    interp.run('''
        fib = function(n)
            if n < 2 then return n
            return fib(n-1) + fib(n-2)
        end function
    ''')
    fib = interp.get_global("fib")
    print(to_python(interp.call(fib, [10])))   # 55
"""


__version__ = "1.0"


def evaluate(source, output=None, interp=None):
    """Run ``source`` and return the value of the last statement.

    If ``interp`` is supplied it is reused (so globals persist across
    calls); otherwise a fresh interpreter is created.  ``output`` is a
    callable receiving each chunk of ``print`` output.
    """
    own = interp is None
    if own:
        interp = Interpreter(output=output)
    elif output is not None:
        interp.out = output
    result = interp.run(source)
    return result


__all__ = [
    "Interpreter", "evaluate",
    "to_python", "from_python", "register_module", "pyimport",
    "NULL", "MSList", "MSMap", "MSFunction", "MSIntrinsic", "TypeMarker",
    "NamespaceRef", "PythonObject",
    "NUMBER_TYPE", "STRING_TYPE", "LIST_TYPE", "MAP_TYPE",
    "FUNCTION_TYPE", "Frame",
    "display", "code_form", "format_number", "truth", "ms_eq", "type_name",
    "MiniScriptError", "LexerError", "ParseError", "RuntimeErr",
    "BreakSignal", "ContinueSignal", "ReturnSignal",
    "__version__",
]

# ======================================================================
# === __main__.py (CLI)
# ======================================================================
"""Command-line entry point: ``python -m miniscript [--jit] [file | -e CODE | -]``.

* ``python -m miniscript program.ms``   run a file
* ``python -m miniscript --jit program.ms``  run a file compiled to Python
* ``python -m miniscript -e 'print 2+2'`` evaluate a one-liner
* ``python -m miniscript -``             read a program from stdin
* ``python -m miniscript``               start a simple REPL
"""

import sys



def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)

    if not argv:
        return _repl()

    if argv[0] == "-e":
        if len(argv) < 2:
            print("usage: python miniscript.py -e 'code'", file=sys.stderr)
            return 2
        return _run_source(argv[1], "<input>")

    if argv[0] == "-":
        return _run_source(sys.stdin.read(), "<stdin>")

    if argv[0] == "--jit":
        if len(argv) < 2:
            print("usage: python miniscript.py --jit program.ms", file=sys.stderr)
            return 2
        path = argv[1]
        try:
            with open(path, "r", encoding="utf-8-sig") as f:
                source = f.read()
        except OSError as e:
            print("cannot read {}: {}".format(path, e), file=sys.stderr)
            return 1
        return _run_jit(source, path)

    path = argv[0]
    try:
        with open(path, "r", encoding="utf-8") as f:
            source = f.read()
    except OSError as e:
        print("cannot read {}: {}".format(path, e), file=sys.stderr)
        return 1
    return _run_source(source, path)


import sys
import threading


def _run_source(source, filename="<input>"):
    interp = Interpreter()
    # Deep MiniScript recursion (e.g. mutual recursion thousands of calls
    # deep) maps to many Python frames -- roughly 5 per MiniScript call.  The
    # default 1000-frame ceiling and the 8 MB C stack both blow long before
    # such programs finish, and a bare C-stack overflow segfaults instead of
    # raising.  Run the program on a thread with a large stack and a raised
    # recursion limit so deep recursion either completes or raises a clean
    # error rather than crashing the process.
    result = {}

    def _worker():
        try:
            interp.run(source, filename=filename)
            result["rc"] = 0
        except MiniScriptError as e:
            result["err"] = e
        except RecursionError:
            result["recursion"] = True
        except BaseException as e:
            result["pyerr"] = e

    # wxMSW requires wx.App init, window creation, AND MainLoop to all happen
    # on the *process* main thread: the socket subsystem asserts on App init;
    # wxGUIEventLoop::Dispatch asserts "only the main thread can process Windows
    # messages" on MainLoop; and the Win32 rule that the thread which creates a
    # window must pump its message loop means splitting window creation (worker)
    # from MainLoop (main thread) makes those windows stop receiving messages
    # and the GUI hangs. So GUI programs run directly on the main thread, with
    # no worker. The large-stack worker is reserved for non-GUI computation
    # scripts (deep recursion); GUI callbacks rarely recurse deeply, so the main
    # thread's stack is enough -- and we keep the default recursion limit, since
    # a clean RecursionError beats a C-stack-overflow segfault on the main
    # thread.
    if "gui" in source:
        _worker()
    else:
        try:
            threading.stack_size(256 * 1024 * 1024)  # 256 MB C stack for the worker
        except (ValueError, RuntimeError, OSError):
            pass
        sys.setrecursionlimit(100000)
        t = threading.Thread(target=_worker)
        t.start()
        t.join()
    if "err" in result:
        sys.stderr.write(result["err"].format_pretty(
            filename=filename, color=sys.stderr.isatty()) + "\n")
        return 1
    if "recursion" in result:
        sys.stderr.write(
            "error [E_RECURSION]: maximum recursion depth exceeded\n")
        return 1
    if "pyerr" in result:
        raise result["pyerr"]
    return result.get("rc", 0)


def _run_jit(source, filename="<input>"):
    # --jit: compile the MiniScript source with mscompiler.py and execute the
    # generated Python in-process.  The generated program carries its own
    # runtime prelude, so no Interpreter state is shared.  Like _run_source,
    # the program runs on a large-stack worker thread so deep (compiled)
    # recursion raises a clean RecursionError instead of a segfault.
    import os
    import types
    here = os.path.dirname(os.path.abspath(__file__))
    if here not in sys.path:
        sys.path.insert(0, here)
    try:
        import mscompiler
    except ImportError as e:
        print("--jit requires mscompiler.py next to miniscript.py: {}".format(
            e), file=sys.stderr)
        return 1
    try:
        code = mscompiler.compile_ms_to_py(source, filename)
    except mscompiler.CompileError as e:
        print("compile error: {}".format(e), file=sys.stderr)
        return 1
    modname = "__msjit__"
    mod = types.ModuleType(modname)
    mod.__file__ = filename
    sys.modules[modname] = mod
    result = {}

    def _worker():
        try:
            exec(compile(code, filename + "_gen.py", "exec"), mod.__dict__)
            result["rc"] = 0
        except RecursionError:
            result["recursion"] = True
        except BaseException as e:
            result["pyerr"] = e

    try:
        if "gui" in source:
            # Same rule as _run_source: wxMSW needs App init, window creation
            # and MainLoop on the process main thread, so GUI programs run
            # directly (no worker thread, default recursion limit).
            _worker()
        else:
            try:
                threading.stack_size(256 * 1024 * 1024)
            except (ValueError, RuntimeError, OSError):
                pass
            sys.setrecursionlimit(100000)
            t = threading.Thread(target=_worker)
            t.start()
            t.join()
    finally:
        sys.modules.pop(modname, None)
    if "recursion" in result:
        sys.stderr.write(
            "error [E_RECURSION]: maximum recursion depth exceeded\n")
        return 1
    if "pyerr" in result:
        raise result["pyerr"]
    return result.get("rc", 0)


def _repl():
    interp = Interpreter()
    print("MiniScript-py REPL.  Type 'exit' to quit.")
    while True:
        try:
            line = input("> ")
        except (EOFError, KeyboardInterrupt):
            print()
            break
        if line.strip() in ("exit", "quit"):
            break
        if not line.strip():
            continue
        try:
            result = interp.run(line, filename="<repl>")
            if result is not None and not (isinstance(result, type(None))):
                if result is not NULL:
                    print(display(result))
        except MiniScriptError as e:
            sys.stderr.write(e.format_pretty(filename="<repl>", color=sys.stderr.isatty()) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
