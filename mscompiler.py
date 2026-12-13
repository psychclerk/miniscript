#!/usr/bin/env python3
"""mscompiler.py -- MiniScript -> Python transpiler.

Modeled on pyluacompiler.py: parse the source with miniscript.py's own
parser (identical syntax and AST), visit the AST and emit an equivalent
Python program plus a ``_ms_*`` runtime prelude, then write a standalone
``.py`` file.

Usage
-----

    python mscompiler.py script.ms [output.py]

    python output.py            # run the compiled program

Value mapping
-------------

    null -> None          numbers -> int / float
    true/false -> 1 / 0   strings -> str
    lists  -> list        maps    -> dict (insertion ordered)
    functions -> closures tagged ``_ms_user``; intrinsics are prelude
    functions tagged ``_ms_intrinsic`` (auto-invoked on bare reads and
    zero-arg member reads, exactly like the interpreter).

The prelude reproduces this interpreter's exact semantics: display /
code-form formatting (``format_number``), end-inclusive slices, inclusive
``range`` with auto step, descending ``range(n)``, ``"".split(d)``
returning an empty list, string ``-`` suffix removal, fractional string /
list replication, divide-by-zero -> inf / nan, probabilistic-numeric
``and`` / ``or`` / ``not``, ``new`` -> ``{"__isa": parent}`` with prototype
chain member lookup, and the full intrinsic set including colors.

Known divergences (by design, kept minimal):

* Reading a variable that is assigned later in the same function raises
  ``UnboundLocalError`` where MiniScript would fall back to an outer
  scope (Python's scoping rule).
* ``outer.x = v`` compiles to ``nonlocal x``, so ``x`` must be assigned
  somewhere in the immediately enclosing function.  ``outer.x`` /
  ``locals.x`` reads return null when the name does not resolve.
* Python interop is shallow: ``import`` binds real Python modules, so
  errors surface as Python exceptions instead of ``E_*`` codes and
  PythonObject-specific display/auto-call rules are approximated.
* Runtime error types differ (TypeError / KeyError instead of
  E_ARITY / E_INDEX); messages are kept close to the interpreter's.
* ``stackTrace`` returns an empty list; function code-form omits
  parameter defaults.
* gui.py apps need the interpreter runtime and cannot be transpiled.
"""

import sys
import os
from datetime import datetime

import miniscript as ms

import keyword as _keyword

_PY_KEYWORDS = frozenset(_keyword.kwlist)


class CompileError(Exception):
    def __init__(self, msg, line=None):
        if line is not None:
            msg = "line {}: {}".format(line, msg)
        super().__init__(msg)


def mangle(name):
    """Map a MiniScript identifier to a safe Python identifier."""
    if (name in _PY_KEYWORDS or name == "_ms_self"
            or name.startswith("_ms_") or name.startswith("_MS")):
        return name + "_u"
    return name


class Raw(object):
    """A pre-hoisted function reference emitted verbatim."""
    __slots__ = ("name",)

    def __init__(self, name):
        self.name = name


_AUG_FN = {
    "+": "_ms_add", "-": "_ms_sub", "*": "_ms_mul",
    "/": "_ms_div", "%": "_ms_mod", "^": "_ms_pow",
}

_BIN_FN = {
    "+": "_ms_add", "-": "_ms_sub", "*": "_ms_mul", "/": "_ms_div",
    "%": "_ms_mod", "^": "_ms_pow",
    "==": "_ms_eq", "!=": "_ms_ne", "<": "_ms_lt", ">": "_ms_gt",
    "<=": "_ms_le", ">=": "_ms_ge",
}

_SCOPE_NAMES = ("self", "locals", "outer", "globals")


class Compiler(object):
    def __init__(self, source_name="<input>"):
        self.out = []
        self.indent = 0
        self.tmp_n = 0
        self.fn_n = 0
        self.loop_depth = 0
        self.in_function = False
        self.pending_defs = []
        self.source_name = source_name

    def emit(self, line=""):
        if line:
            self.out.append("    " * self.indent + line)
        else:
            self.out.append("")

    def tmp(self, prefix="_ms_t"):
        self.tmp_n += 1
        return "{}{}".format(prefix, self.tmp_n)

    def result(self):
        return "\n".join(self.out)

    # -- FuncLit hoisting ---------------------------------------------------

    def hx(self, e):
        """Replace FuncLit nodes in an expression tree with Raw refs.

        Does not descend into FuncLit bodies (those hoist their own
        bodies when the function itself is compiled)."""
        if e is None:
            return e
        t = type(e)
        if t is ms.FuncLit:
            name = "_ms_fn_{}".format(self.fn_n)
            self.fn_n += 1
            self.pending_defs.append((name, e))
            return Raw(name)
        if t is ms.ListLit:
            e.elements = [self.hx(x) for x in e.elements]
        elif t is ms.MapLit:
            e.pairs = [(self.hx(k), self.hx(v)) for k, v in e.pairs]
        elif t is ms.Index:
            e.obj = self.hx(e.obj)
            e.index = self.hx(e.index)
        elif t is ms.Slice:
            e.obj = self.hx(e.obj)
            if e.start is not None:
                e.start = self.hx(e.start)
            if e.end is not None:
                e.end = self.hx(e.end)
        elif t is ms.Member:
            e.obj = self.hx(e.obj)
        elif t is ms.Call:
            e.func = self.hx(e.func)
            e.args = [self.hx(a) for a in e.args]
        elif t is ms.FuncRef:
            e.operand = self.hx(e.operand)
        elif t is ms.BinOp:
            e.left = self.hx(e.left)
            e.right = self.hx(e.right)
        elif t is ms.UnaryOp:
            e.operand = self.hx(e.operand)
        elif t is ms.Power:
            e.left = self.hx(e.left)
            e.right = self.hx(e.right)
        elif t is ms.IsA:
            e.obj = self.hx(e.obj)
            e.type_expr = self.hx(e.type_expr)
        elif t is ms.CompareChain:
            e.operands = [self.hx(x) for x in e.operands]
        elif t is ms.New:
            e.parent = self.hx(e.parent)
        return e

    def hoist_stmt(self, s):
        """Hoist FuncLits in this statement's own expressions (nested
        statement lists hoist when they themselves are compiled)."""
        t = type(s)
        if t is ms.ExprStmt:
            s.expr = self.hx(s.expr)
        elif t is ms.Assign:
            s.value = self.hx(s.value)
        elif t is ms.AugAssign:
            s.value = self.hx(s.value)
        elif t is ms.MultiAssign:
            s.values = [self.hx(v) for v in s.values]
        elif t is ms.If:
            s.branches = [(self.hx(c), b) for c, b in s.branches]
        elif t is ms.While:
            s.cond = self.hx(s.cond)
        elif t is ms.For:
            s.iterable = self.hx(s.iterable)
        elif t is ms.Return:
            s.value = self.hx(s.value)
        return s

    # -- bodies and functions ------------------------------------------------

    def compile_body(self, stmts):
        outer_pending = self.pending_defs
        self.pending_defs = []
        for s in stmts:
            self.hoist_stmt(s)
        defs = self.pending_defs
        self.pending_defs = outer_pending
        for name, fl in defs:
            self.compile_function_def(name, fl)
        if not stmts and not defs:
            self.emit("pass")
            return
        for s in stmts:
            self.compile_stmt(s)

    def collect_nonlocals(self, stmts, acc):
        for s in stmts:
            t = type(s)
            if t is ms.Assign or t is ms.AugAssign:
                self._nl_target(s.target, acc)
            elif t is ms.MultiAssign:
                for tgt in s.targets:
                    self._nl_target(tgt, acc)
            elif t is ms.If:
                for c, b in s.branches:
                    self.collect_nonlocals(b, acc)
                if s.else_body is not None:
                    self.collect_nonlocals(s.else_body, acc)
            elif t is ms.While:
                self.collect_nonlocals(s.body, acc)
            elif t is ms.For:
                self.collect_nonlocals(s.body, acc)
        return acc

    def _nl_target(self, tgt, acc):
        if (type(tgt) is ms.Member and type(tgt.obj) is ms.Var
                and tgt.obj.name == "outer"):
            acc.add(mangle(tgt.name))

    def compile_function_def(self, name, fl):
        params = fl.params
        pnames = [mangle(p) for p, d in params]
        if pnames:
            args = ", ".join("{}=_MS_UNSET".format(p) for p in pnames)
            args += ", *_ms_extra, _ms_self=None"
        else:
            args = "*_ms_extra, _ms_self=None"
        self.emit("def {}({}):".format(name, args))
        self.indent += 1
        nl = self.collect_nonlocals(fl.body, set())
        if nl:
            self.emit("nonlocal " + ", ".join(sorted(nl)))
        self.emit("if _ms_extra:")
        self.indent += 1
        disp = name[4:] if name.startswith("_ms_") else name
        if disp.endswith("_u"):
            disp = disp[:-2]
        self.emit(
            "raise _MSArityError({!r}, {}, _pyb.len(_ms_extra) + {})".format(
                disp, len(params), len(params)))
        self.indent -= 1
        for (pname, dflt), mp in zip(params, pnames):
            self.emit("if {} is _MS_UNSET:".format(mp))
            self.indent += 1
            if dflt is None:
                self.emit("{} = None".format(mp))
            else:
                self.emit("{} = {}".format(mp, self.expr(self.hx(dflt))))
            self.indent -= 1
        saved_loop, saved_fn = self.loop_depth, self.in_function
        self.loop_depth = 0
        self.in_function = True
        self.compile_body(fl.body)
        self.emit("return None")
        self.loop_depth, self.in_function = saved_loop, saved_fn
        self.indent -= 1
        self.emit("{}._ms_user = True".format(name))
        self.emit("{}._ms_params = {}".format(
            name, repr(tuple(p for p, d in params))))

    # -- statements ----------------------------------------------------------

    def compile_stmt(self, s):
        t = type(s)
        if t is ms.ExprStmt:
            if type(s.expr) is Raw:
                self.emit(s.expr.name)
            else:
                self.emit(self.expr(s.expr))
        elif t is ms.Assign:
            self.store_target(s.target, self.expr(s.value), s.line)
        elif t is ms.AugAssign:
            self.compile_augassign(s)
        elif t is ms.MultiAssign:
            self.compile_multiassign(s)
        elif t is ms.If:
            self.compile_if(s)
        elif t is ms.While:
            self.emit("while _ms_truth({}):".format(self.expr(s.cond)))
            self.loop_depth += 1
            self.indent += 1
            self.compile_body(s.body)
            self.indent -= 1
            self.loop_depth -= 1
        elif t is ms.For:
            names = [mangle(v) for v in s.vars]
            it = self.expr(s.iterable)
            if len(names) == 1:
                self.emit("for {} in _ms_iter({}):".format(names[0], it))
            else:
                self.emit("for {} in _ms_iterm({}, {}):".format(
                    ", ".join(names), it, len(names)))
            self.loop_depth += 1
            self.indent += 1
            self.compile_body(s.body)
            self.indent -= 1
            self.loop_depth -= 1
        elif t is ms.Return:
            if not self.in_function:
                self.emit("raise _MSReturn()")
            elif s.value is None:
                self.emit("return None")
            else:
                self.emit("return {}".format(self.expr(s.value)))
        elif t is ms.Break:
            if self.loop_depth == 0:
                raise CompileError("'break' outside of a loop", s.line)
            self.emit("break")
        elif t is ms.Continue:
            if self.loop_depth == 0:
                raise CompileError("'continue' outside of a loop", s.line)
            self.emit("continue")
        elif t is ms.Import:
            for modname, alias in s.specs:
                self.emit("import {} as {}".format(modname, mangle(alias)))
                if modname == "gui":
                    self.emit(
                        "if _pyb.hasattr({}, '__ms_init__'):".format(
                            mangle(alias)))
                    self.indent += 1
                    self.emit(
                        "{}.__ms_init__(_ms_GuiInterp())".format(
                            mangle(alias)))
                    self.indent -= 1
        elif t is ms.FromImport:
            if s.module == "gui":
                self.emit("import gui as _ms_gui_init_mod")
                self.emit("if _pyb.hasattr(_ms_gui_init_mod, '__ms_init__'):")
                self.indent += 1
                self.emit("_ms_gui_init_mod.__ms_init__(_ms_GuiInterp())")
                self.indent -= 1
            parts = ["{} as {}".format(a, mangle(b)) for a, b in s.names]
            self.emit("from {} import {}".format(s.module, ", ".join(parts)))
        else:
            raise CompileError("unsupported statement {}".format(t.__name__),
                               getattr(s, "line", None))

    def compile_if(self, s):
        first = True
        for cond, body in s.branches:
            kw = "if" if first else "elif"
            self.emit("{} _ms_truth({}):".format(kw, self.expr(cond)))
            self.indent += 1
            self.compile_body(body)
            self.indent -= 1
            first = False
        if s.else_body is not None:
            self.emit("else:")
            self.indent += 1
            self.compile_body(s.else_body)
            self.indent -= 1

    def store_target(self, target, val, line=None):
        t = type(target)
        if t is ms.Var:
            n = target.name
            if n in _SCOPE_NAMES:
                raise CompileError(
                    "cannot assign to reserved name '{}'".format(n), line)
            self.emit("{} = {}".format(mangle(n), val))
        elif t is ms.Member:
            o = target.obj
            if type(o) is ms.Var and o.name == "globals":
                self.emit("_ms_Globals[{}] = {}".format(
                    repr(target.name), val))
            elif type(o) is ms.Var and o.name in ("locals", "outer"):
                self.emit("{} = {}".format(mangle(target.name), val))
            else:
                self.emit("_ms_setmember({}, {}, {})".format(
                    self.expr(o), repr(target.name), val))
        elif t is ms.Index:
            self.emit("_ms_setindex({}, {}, {})".format(
                self.expr(target.obj), self.expr(target.index), val))
        else:
            raise CompileError("invalid assignment target", line)

    def compile_augassign(self, s):
        opfn = _AUG_FN[s.op]
        val = self.expr(s.value)
        tgt = s.target
        t = type(tgt)
        if t is ms.Var:
            n = tgt.name
            if n in _SCOPE_NAMES:
                raise CompileError(
                    "cannot assign to reserved name '{}'".format(n), s.line)
            m = mangle(n)
            self.emit("{} = {}(_ms_ns_get(lambda: {}), {})".format(
                m, opfn, m, val))
        elif t is ms.Member:
            o = tgt.obj
            if type(o) is ms.Var and o.name == "globals":
                key = repr(tgt.name)
                self.emit(
                    "_ms_Globals[{k}] = {fn}(_ms_Globals[{k}], {v})".format(
                        k=key, fn=opfn, v=val))
            elif type(o) is ms.Var and o.name in ("locals", "outer"):
                m = mangle(tgt.name)
                self.emit("{} = {}(_ms_ns_get(lambda: {}), {})".format(
                    m, opfn, m, val))
            else:
                to = self.tmp()
                self.emit("{} = {}".format(to, self.expr(o)))
                key = repr(tgt.name)
                self.emit(
                    "_ms_setmember({o}, {k}, {fn}(_ms_member_soft({o}, {k}), {v}))"
                    .format(o=to, k=key, fn=opfn, v=val))
        elif t is ms.Index:
            to = self.tmp()
            ti = self.tmp()
            self.emit("{} = {}".format(to, self.expr(tgt.obj)))
            self.emit("{} = {}".format(ti, self.expr(tgt.index)))
            self.emit(
                "_ms_setindex({o}, {i}, {fn}(_ms_index_soft({o}, {i}), {v}))"
                .format(o=to, i=ti, fn=opfn, v=val))
        else:
            raise CompileError("invalid assignment target", s.line)

    def compile_multiassign(self, s):
        targets = s.targets
        vals = s.values
        nt = len(targets)
        vs = self.tmp("_ms_vals")
        if nt > 1 and len(vals) == 1:
            tv = self.tmp()
            self.emit("{} = {}".format(tv, self.expr(vals[0])))
            self.emit(
                "{} = _pyb.list({v}) if type({v}) is _pyb.list else [{v}]".format(
                    vs, v=tv))
            self.emit("if _pyb.len({}) != {}:".format(vs, nt))
            self.indent += 1
            self.emit(
                "raise TypeError("
                "\"multiple assignment count mismatch: {} targets, {{}} values\""
                ".format(_pyb.len({})))".format(nt, vs))
            self.indent -= 1
        else:
            self.emit("{} = [{}]".format(
                vs, ", ".join(self.expr(v) for v in vals)))
        for i, tgt in enumerate(targets):
            self.store_target(tgt, "{}[{}]".format(vs, i), s.line)

    # -- expressions ---------------------------------------------------------

    def expr(self, e):
        t = type(e)
        if t is ms.Num:
            return repr(e.value)
        if t is ms.Str:
            return repr(e.value)
        if t is ms.NullLit:
            return "None"
        if t is Raw:
            return e.name
        if t is ms.Var:
            n = e.name
            if n == "self":
                return "_ms_self" if self.in_function else "None"
            if n == "globals":
                return "_ms_Globals"
            if n in ("locals", "outer"):
                return "None"
            return "_ms_auto({})".format(mangle(n))
        if t is ms.ListLit:
            return "[{}]".format(
                ", ".join(self.expr(x) for x in e.elements))
        if t is ms.MapLit:
            parts = []
            for k, v in e.pairs:
                ks = self.expr(k)
                if type(k) not in (ms.Num, ms.Str):
                    ks = "(" + ks + ")"
                vs = self.expr(v)
                if type(v) not in (ms.Num, ms.Str, ms.NullLit):
                    vs = "(" + vs + ")"
                parts.append("{}: {}".format(ks, vs))
            return "{" + ", ".join(parts) + "}"
        if t is ms.Index:
            return "_ms_index({}, {})".format(
                self.expr(e.obj), self.expr(e.index))
        if t is ms.Slice:
            start = "None" if e.start is None else self.expr(e.start)
            end = "None" if e.end is None else self.expr(e.end)
            return "_ms_slice({}, {}, {})".format(
                self.expr(e.obj), start, end)
        if t is ms.Member:
            return self.member_read(e)
        if t is ms.Call:
            return self.call_expr(e)
        if t is ms.FuncRef:
            return self.ref_expr(e.operand)
        if t is ms.BinOp:
            return self.binop_expr(e)
        if t is ms.UnaryOp:
            if e.op == "-":
                return "_ms_neg({})".format(self.expr(e.operand))
            return "_ms_not({})".format(self.expr(e.operand))
        if t is ms.Power:
            return "_ms_pow({}, {})".format(
                self.expr(e.left), self.expr(e.right))
        if t is ms.IsA:
            return "_ms_isa({}, {})".format(
                self.expr(e.obj), self.expr(e.type_expr))
        if t is ms.CompareChain:
            thunks = ", ".join(
                "lambda: {}".format(self.expr(o)) for o in e.operands)
            return "_ms_chain([{}], {})".format(thunks, repr(list(e.ops)))
        if t is ms.New:
            return "_ms_new({})".format(self.expr(e.parent))
        raise CompileError("unsupported expression {}".format(t.__name__),
                           getattr(e, "line", None))

    def member_read(self, e):
        o = e.obj
        if type(o) is ms.Var and o.name == "globals":
            return "_ms_Globals[{}]".format(repr(e.name))
        if type(o) is ms.Var and o.name in ("locals", "outer"):
            return "_ms_ns_get(lambda: {})".format(mangle(e.name))
        return "_ms_mauto({}, {})".format(self.expr(o), repr(e.name))

    def ref_expr(self, e):
        """``@e`` -- reference without auto-invoke."""
        t = type(e)
        if t is ms.Var:
            n = e.name
            if n == "self":
                return "_ms_self" if self.in_function else "None"
            if n == "globals":
                return "_ms_Globals"
            if n in ("locals", "outer"):
                return "None"
            return mangle(n)
        if t is ms.Member:
            return "_ms_member({}, {})".format(
                self.expr(e.obj), repr(e.name))
        if t is ms.FuncRef:
            return self.ref_expr(e.operand)
        return self.expr(e)

    def call_expr(self, e):
        f = e.func
        if type(f) is ms.Var:
            args = ", ".join(self.expr(a) for a in e.args)
            return "_ms_call_direct({}, {})".format(mangle(f.name), args)
        return self.call_from_callee(f, e.args)

    def call_from_callee(self, f, args):
        if type(f) is ms.FuncRef:
            return self.call_from_callee(f.operand, args)
        alist = "[" + ", ".join(
            "lambda: {}".format(self.expr(a)) for a in args) + "]"
        t = type(f)
        if t is ms.Member:
            o = f.obj
            if type(o) is ms.Var and o.name == "globals":
                return "_ms_call_expr(lambda: _ms_Globals[{}], {})".format(
                    repr(f.name), alist)
            if type(o) is ms.Var and o.name in ("locals", "outer"):
                return ("_ms_call_expr(lambda: _ms_ns_get(lambda: {}), {})"
                        .format(mangle(f.name), alist))
            return "_ms_mcall(lambda: {}, {}, {})".format(
                self.expr(o), repr(f.name), alist)
        if t is ms.Index:
            return "_ms_icall(lambda: {}, lambda: {}, {})".format(
                self.expr(f.obj), self.expr(f.index), alist)
        return "_ms_call_expr(lambda: {}, {})".format(self.expr(f), alist)

    def binop_expr(self, e):
        op = e.op
        l = self.expr(e.left)
        if op == "and":
            return "(_ms_and({}, lambda: {}))".format(l, self.expr(e.right))
        if op == "or":
            return "(_ms_or({}, lambda: {}))".format(l, self.expr(e.right))
        return "({}({}, {}))".format(_BIN_FN[op], l, self.expr(e.right))


def compile_ms_to_py(source, source_name="<input>"):
    """Compile MiniScript ``source`` to a standalone Python program string."""
    try:
        stmts = ms.parse(source)
    except ms.MiniScriptError as e:
        raise CompileError(str(e), getattr(e, "line", None))
    c = Compiler(source_name)
    c.emit("# --- MiniScript runtime prelude ---")
    for line in PRELUDE.split("\n"):
        c.out.append(line)
    c.emit("")
    c.emit("# --- program (from {}) ---".format(source_name))
    # Match the --jit runtime: allow deep (compiled) recursion instead of
    # dying with a default-limit RecursionError in standalone output.
    c.emit("_sys.setrecursionlimit(100000)")
    c.emit("try:")
    c.indent += 1
    c.compile_body(stmts)
    c.indent -= 1
    c.emit("except _MSReturn:")
    c.emit("    pass")
    c.emit("except (_MSBreak, _MSContinue):")
    c.emit("    _pyb.print(\"'break' or 'continue' outside of a loop\", "
           "file=_sys.stderr)")
    return c.result()


def compile_file(src_path, out_path):
    with open(src_path, "r", encoding="utf-8-sig") as f:
        source = f.read()
    source = source.replace("\r\n", "\n").replace("\r", "\n")
    program = compile_ms_to_py(source, src_path)
    header = "\n".join([
        "#!/usr/bin/env python3",
        "# Generated by mscompiler.py from {} on {}".format(
            src_path, datetime.now().strftime("%Y-%m-%d %H:%M:%S")),
        "# Run: python {}".format(out_path),
        "",
    ])
    with open(out_path, "w", encoding="utf-8") as f:
        f.write(header + program + "\n")


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    if not argv or argv[0] in ("-h", "--help"):
        print("usage: python mscompiler.py <script.ms> [output.py]")
        return 2 if not argv else 0
    src = argv[0]
    if not os.path.exists(src):
        print("cannot read {}: file not found".format(src), file=sys.stderr)
        return 1
    if len(argv) > 1:
        out = argv[1]
    else:
        base, ext = os.path.splitext(src)
        out = base + ".py" if ext != ".py" else src + ".py"
    try:
        compile_file(src, out)
    except CompileError as e:
        print("compile error: {}".format(e), file=sys.stderr)
        return 1
    print("compiled {} -> {}".format(src, out))
    return 0




# ---------------------------------------------------------------------------
# runtime prelude emitted into every compiled program
# ---------------------------------------------------------------------------

PRELUDE = r'''import builtins as _pyb
import math as _math
import random as _random
import time as _time
import sys as _sys
import importlib as _importlib
import functools as _functools

_MODULE_DICT = _sys.modules[__name__].__dict__

_MS_UNSET = object()
_MS_NOTFOUND = object()
_MS_START = _time.monotonic()
_ms_rng = None


class _MSReturn(Exception):
    pass


class _MSBreak(Exception):
    pass


class _MSContinue(Exception):
    pass


class _MSArityError(TypeError):
    def __init__(self, name, maxargs, got):
        TypeError.__init__(
            self,
            "Too Many Arguments to function {}: expected at most {}, got {}".format(
                name, maxargs, got))


class _ms_GuiInterp(object):
    # Minimal interpreter shim passed to gui.__ms_init__ so compiled programs
    # can drive gui.py.  Compiled user functions are plain Python callables
    # taking Python values, so the bridge only needs .call(fn, args).
    def call(self, fn, args):
        return fn(*args)


class _MsType(object):
    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return "<type {}>".format(self.name)


_MS_NUMBER = _MsType("number")
_MS_STRING = _MsType("string")
_MS_LIST = _MsType("list")
_MS_MAP = _MsType("map")
_MS_FUNCTION = _MsType("function")


_MS_TYPE_EXT = {"string": {}, "list": {}, "map": {}, "number": {}}


class _MsGlobals(object):
    """The ``globals`` namespace: item access maps to module globals."""

    def __getitem__(self, name):
        return _MODULE_DICT.get(name)

    def __setitem__(self, name, value):
        _MODULE_DICT[name] = value


_ms_Globals = _MsGlobals()


def _ms_ns_get(thunk):
    """Read through a namespace thunk; unresolved names read as null."""
    try:
        return thunk()
    except NameError:
        return None


def _ms_num(v):
    t = type(v)
    if t is int:
        return v
    if t is float:
        if v == int(v) and _pyb.abs(v) < 1e15:
            return int(v)
        return v
    if t is bool:
        return int(v)
    return v


def _ms_isnum(v):
    t = type(v)
    return t is int or t is float


def _ms_type_name(v):
    if v is None:
        return "null"
    t = type(v)
    if t is bool or t is int or t is float:
        return "number"
    if t is _pyb.str:
        return "string"
    if t is _pyb.list:
        return "list"
    if t is dict:
        return "map"
    if getattr(v, "_ms_intrinsic", False) or getattr(v, "_ms_user", False):
        return "function"
    if isinstance(v, _MsType):
        return v.name
    return "python"


def _ms_asnum(v, ctx="numeric operation"):
    if v is None:
        return 0
    t = type(v)
    if t is int or t is float:
        return v
    if t is bool:
        return int(v)
    raise TypeError("expected a number in {}, got {}".format(
        ctx, _ms_type_name(v)))


def _ms_asindex(v):
    return int(_ms_asnum(v, "index"))


def _ms_format_number(n):
    if isinstance(n, bool):
        return "1" if n else "0"
    if isinstance(n, int):
        return _pyb.str(n)
    if n != n:
        return "nan"
    if n == 0.0:
        return "0"
    if n % 1.0 == 0.0 and _pyb.abs(n) < 1e15:
        return _pyb.str(int(n))
    if n == _math.inf:
        return "Infinity"
    if n == -_math.inf:
        return "-Infinity"
    if n > 1e10 or n < -1e10 or (-1e-6 < n < 1e-6):
        s = "{:.6e}".format(n)
        mant, expstr = s.split("e")
        exp = int(expstr)
        sign = "+" if exp >= 0 else "-"
        result = "{}E{}{:03d}".format(mant, sign, _pyb.abs(exp))
        return result.replace("E-00", "E-0")
    s = "%.6f" % n
    s = s.rstrip("0")
    if s[-1] == ".":
        s += "0"
    if s == "-0":
        s = "0"
    return s


def _ms_code_form(v, depth=3):
    if v is None:
        return "null"
    t = type(v)
    if t is bool:
        return "1" if v else "0"
    if t is int or t is float:
        return _ms_format_number(v)
    if t is _pyb.str:
        return '"' + v.replace('"', '""') + '"'
    if t is _pyb.list:
        if depth <= 0:
            return "[...]"
        parts = []
        for e in v:
            parts.append("null" if e is None else _ms_code_form(e, depth - 1))
        return "[" + ", ".join(parts) + "]"
    if t is dict:
        if depth <= 0:
            return "{...}"
        parts = []
        for k, val in v.items():
            ks = "null" if k is None else _ms_code_form(k, depth - 1)
            vs = "null" if val is None else _ms_code_form(val, depth - 1)
            parts.append("{}: {}".format(ks, vs))
        return "{" + ", ".join(parts) + "}"
    p = getattr(v, "_ms_params", None)
    if p is not None:
        return "FUNCTION(" + ", ".join(p) + ")"
    return _pyb.str(v)


def _ms_display(v):
    if v is None:
        return "null"
    t = type(v)
    if t is _pyb.str:
        return v
    if t is int:
        return _pyb.str(v)
    if t is float:
        return _ms_format_number(v)
    return _ms_code_form(v, 3)


def _ms_truth(v):
    if v is None:
        return False
    t = type(v)
    if t is int or t is float:
        return v != 0
    if t is _pyb.str:
        return _pyb.len(v) > 0
    if t is _pyb.list or t is dict:
        return _pyb.len(v) > 0
    if t is bool:
        return v
    return _pyb.bool(v)


def _ms_prob(v):
    if v is None:
        return 0
    if _ms_isnum(v):
        return v
    return 1 if _ms_truth(v) else 0


def _ms_clamp01(x):
    if x != x:
        return 0
    if x < 0:
        x = -x
    if x > 1:
        return 1
    if x < 0:
        return 0
    return x


def _ms_truly(v):
    if v is None:
        return False
    if _ms_isnum(v):
        return int(v) != 0
    return _ms_truth(v)


def _ms_and(a, bthunk):
    fa = _ms_prob(a)
    if fa == 0:
        return 0
    return _ms_clamp01(fa * _ms_prob(bthunk()))


def _ms_or(a, bthunk):
    if _ms_truly(a):
        return 1
    fa = _ms_prob(a)
    fb = _ms_prob(bthunk())
    return _ms_clamp01(fa + fb - fa * fb)


def _ms_not(v):
    if _ms_isnum(v):
        return 1 - _ms_clamp01(v)
    return 0 if _ms_truth(v) else 1


def _ms_neg(v):
    return -_ms_asnum(v)


def _ms_eq(a, b):
    if a is None or b is None:
        return 1 if (a is None and b is None) else 0
    ta = type(a)
    tb = type(b)
    an = ta is int or ta is float
    bn = tb is int or tb is float
    if an and bn:
        return 1 if a == b else 0
    if ta is _pyb.str and tb is _pyb.str:
        return 1 if a == b else 0
    if ta is _pyb.list and tb is _pyb.list:
        if _pyb.len(a) != _pyb.len(b):
            return 0
        for x, y in _pyb.zip(a, b):
            if _ms_eq(x, y) != 1:
                return 0
        return 1
    if ta is dict and tb is dict:
        if _pyb.len(a) != _pyb.len(b):
            return 0
        for k in a:
            if k not in b:
                return 0
            if _ms_eq(a[k], b[k]) != 1:
                return 0
        return 1
    if getattr(a, "_ms_intrinsic", False) or getattr(a, "_ms_user", False):
        if getattr(b, "_ms_intrinsic", False) or getattr(b, "_ms_user", False):
            return 1 if a is b else 0
        return 0
    if isinstance(a, _MsType) and isinstance(b, _MsType):
        return 1 if a is b else 0
    return 0


def _ms_ne(a, b):
    return 1 - _ms_eq(a, b)


def _ms_cmp(a, b):
    ta = type(a)
    tb = type(b)
    an = ta is int or ta is float
    bn = tb is int or tb is float
    if an and bn:
        return -1 if a < b else (1 if a > b else 0)
    if ta is _pyb.str and tb is _pyb.str:
        return -1 if a < b else (1 if a > b else 0)
    return None


def _ms_lt(a, b):
    c = _ms_cmp(a, b)
    return None if c is None else (1 if c < 0 else 0)


def _ms_gt(a, b):
    c = _ms_cmp(a, b)
    return None if c is None else (1 if c > 0 else 0)


def _ms_le(a, b):
    c = _ms_cmp(a, b)
    return None if c is None else (1 if c <= 0 else 0)


def _ms_ge(a, b):
    c = _ms_cmp(a, b)
    return None if c is None else (1 if c >= 0 else 0)


def _ms_compare(op, a, b):
    if op == "==":
        return _ms_eq(a, b)
    if op == "!=":
        return 1 - _ms_eq(a, b)
    c = _ms_cmp(a, b)
    if c is None:
        return None
    if op == "<":
        return 1 if c < 0 else 0
    if op == ">":
        return 1 if c > 0 else 0
    if op == "<=":
        return 1 if c <= 0 else 0
    return 1 if c >= 0 else 0


def _ms_chain(thunks, ops):
    prev = thunks[0]()
    result = None
    for i, op in _pyb.enumerate(ops):
        nxt = thunks[i + 1]()
        c = _ms_compare(op, prev, nxt)
        if i == 0:
            result = c
        else:
            a = 0 if result is None else result
            b = 0 if c is None else c
            result = _ms_num(a * b)
        prev = nxt
    return result if result is not None else None


def _ms_add(a, b):
    if _ms_isnum(a) and _ms_isnum(b):
        return _ms_num(a + b)
    if isinstance(a, _pyb.str) or isinstance(b, _pyb.str):
        if a is None:
            return b
        if b is None:
            return a
        return _ms_display(a) + _ms_display(b)
    if isinstance(a, _pyb.list):
        if not isinstance(b, _pyb.list):
            raise TypeError("Type Error: list concatenation requires a list")
        r = _pyb.list(a)
        r.extend(b)
        return r
    if isinstance(a, dict):
        if not isinstance(b, dict):
            raise TypeError("Type Error: map combination requires a map")
        r = {}
        r.update(a)
        r.update(b)
        return r
    if a is None and _ms_isnum(b):
        return _ms_num(b)
    if b is None and _ms_isnum(a):
        return _ms_num(a)
    return None


def _ms_sub(a, b):
    if _ms_isnum(a) and _ms_isnum(b):
        return _ms_num(a - b)
    if isinstance(a, _pyb.str):
        if b is None:
            return a
        sb = b if isinstance(b, _pyb.str) else _ms_display(b)
        if a.endswith(sb):
            return a[:_pyb.len(a) - _pyb.len(sb)]
        return a
    if a is None and _ms_isnum(b):
        return _ms_num(-b)
    if b is None and _ms_isnum(a):
        return _ms_num(a)
    return None


def _ms_replicate_str(s, factor):
    if factor != factor or factor in (_math.inf, -_math.inf):
        return None
    if factor <= 0:
        return ""
    repeats = int(factor)
    extra = int(_pyb.len(s) * (factor - repeats))
    return s * repeats + s[:extra]


def _ms_replicate_list(lst, factor):
    if factor != factor or factor in (_math.inf, -_math.inf):
        return None
    if factor <= 0:
        return []
    if _pyb.len(lst) == 0:
        return []
    count = int(_pyb.len(lst) * factor)
    out = []
    for i in _pyb.range(count):
        out.append(lst[i % _pyb.len(lst)])
    return out


def _ms_mul(a, b):
    if _ms_isnum(a) and _ms_isnum(b):
        return _ms_num(a * b)
    if isinstance(a, _pyb.str):
        if not _ms_isnum(b):
            raise TypeError("Type Error: string replication requires a number")
        return _ms_replicate_str(a, b)
    if isinstance(a, _pyb.list):
        if not _ms_isnum(b):
            raise TypeError("Type Error: list replication requires a number")
        return _ms_replicate_list(a, b)
    if _ms_isnum(a) and isinstance(b, (_pyb.str, _pyb.list)):
        return None
    return None


def _ms_div(a, b):
    if _ms_isnum(a) and _ms_isnum(b):
        if b == 0:
            if a > 0:
                return _math.inf
            if a < 0:
                return -_math.inf
            return _math.nan
        return _ms_num(a / b)
    if isinstance(a, _pyb.str):
        if not _ms_isnum(b):
            raise TypeError("Type Error: string division requires a number")
        if b == 0:
            return None
        return _ms_replicate_str(a, 1.0 / b)
    if isinstance(a, _pyb.list):
        if not _ms_isnum(b):
            raise TypeError("Type Error: list division requires a number")
        if b == 0:
            return None
        return _ms_replicate_list(a, 1.0 / b)
    return None


def _ms_mod(a, b):
    if _ms_isnum(a) and _ms_isnum(b):
        if b == 0:
            return _math.nan
        return _ms_num(_math.fmod(a, b))
    return None


def _ms_pow(a, b):
    if _ms_isnum(a) and _ms_isnum(b):
        try:
            return _math.pow(a, b)
        except (ValueError, OverflowError):
            return None
    return None


def _ms_isa(x, tt):
    if tt is None:
        return 1 if x is None else 0
    if isinstance(tt, _MsType):
        if tt is _MS_NUMBER:
            return 1 if _ms_isnum(x) else 0
        if tt is _MS_STRING:
            return 1 if type(x) is _pyb.str else 0
        if tt is _MS_LIST:
            return 1 if type(x) is _pyb.list else 0
        if tt is _MS_MAP:
            return 1 if type(x) is dict else 0
        if tt is _MS_FUNCTION:
            return 1 if (getattr(x, "_ms_intrinsic", False)
                         or getattr(x, "_ms_user", False)
                         or callable(x)) else 0
        return 0
    if type(tt) is dict:
        if type(x) is not dict:
            return 0
        depth = 0
        parent = x.get("__isa")
        while parent is not None:
            if parent is tt:
                return 1
            if type(parent) is not dict:
                return 0
            if depth > 100:
                raise RuntimeError("__isa depth exceeded (reference loop?)")
            parent = parent.get("__isa")
            depth += 1
        return 0
    return 0


def _ms_new(parent):
    if type(parent) is not dict:
        raise TypeError("new: parent must be a map")
    return {"__isa": parent}


def _ms_map_lookup(m, key):
    cur = m
    depth = 0
    while type(cur) is dict:
        if key in cur:
            return cur[key]
        parent = cur.get("__isa")
        if parent is None:
            break
        cur = parent
        depth += 1
        if depth > 100:
            raise RuntimeError("__isa depth exceeded (reference loop?)")
    return _MS_NOTFOUND


def _ms_index(o, idx):
    t = type(o)
    if t is _pyb.list:
        i = _ms_asindex(idx)
        n = _pyb.len(o)
        if i < 0:
            i += n
        if i < 0 or i >= n:
            raise IndexError(
                "Index Error (list index {} out of range; length {})"
                .format(idx, n))
        return o[i]
    if t is _pyb.str:
        i = _ms_asindex(idx)
        n = _pyb.len(o)
        if i < 0:
            i += n
        if i < 0 or i >= n:
            raise IndexError(
                "Index Error (string index {} out of range; length {})"
                .format(idx, n))
        return o[i]
    if t is dict:
        v = _ms_map_lookup(o, idx)
        if v is _MS_NOTFOUND:
            raise KeyError("Key Error: {} not found"
                           .format(_ms_code_form(idx, 1)))
        return v
    if o is None:
        raise TypeError("Null Reference Exception: can't index into null")
    try:
        return o[idx]
    except Exception as e:
        raise TypeError("Index Error: {}".format(e))


def _ms_index_soft(o, idx):
    try:
        return _ms_index(o, idx)
    except Exception:
        return None


def _ms_setindex(o, idx, v):
    t = type(o)
    if t is _pyb.list:
        i = _ms_asindex(idx)
        if i < 0:
            i += _pyb.len(o)
        if i < 0 or i >= _pyb.len(o):
            raise IndexError(
                "Index Error (list index {} out of range)".format(idx))
        o[i] = v
        return
    if t is dict:
        o[idx] = v
        return
    if o is None:
        raise TypeError("Null Reference Exception: can't index into null")
    try:
        o[idx] = v
    except Exception as e:
        raise TypeError("Index Error: {}".format(e))


def _ms_member(o, name):
    t = type(o)
    if t is _MsType:
        v = _MS_TYPE_EXT.get(o.name, {}).get(name, _MS_NOTFOUND)
        if v is not _MS_NOTFOUND:
            return v
        raise KeyError("Key Error: '{}' not found".format(name))
    if t is dict:
        v = _ms_map_lookup(o, name)
        if v is not _MS_NOTFOUND:
            return v
        v = _MS_TYPE_EXT["map"].get(name, _MS_NOTFOUND)
        if v is not _MS_NOTFOUND:
            return v
        if name in _MS_MAP_METHODS:
            return _MS_INTRINSICS[name]
        if name == "__isa":
            return None
        raise KeyError("Key Error: '{}' not found".format(name))
    if t is _pyb.list:
        v = _MS_TYPE_EXT["list"].get(name, _MS_NOTFOUND)
        if v is not _MS_NOTFOUND:
            return v
        if name in _MS_LIST_METHODS:
            return _MS_INTRINSICS[name]
        raise KeyError("Key Error: '{}' not found in list".format(name))
    if t is _pyb.str:
        v = _MS_TYPE_EXT["string"].get(name, _MS_NOTFOUND)
        if v is not _MS_NOTFOUND:
            return v
        if name in _MS_STRING_METHODS:
            return _MS_INTRINSICS[name]
        raise KeyError("Key Error: '{}' not found in string".format(name))
    if t is int or t is float:
        v = _MS_TYPE_EXT["number"].get(name, _MS_NOTFOUND)
        if v is not _MS_NOTFOUND:
            return v
        if name == "toString":
            return toString
        raise KeyError("Key Error: '{}' not found in number".format(name))
    if o is None:
        raise TypeError(
            "Null Reference Exception: can't access member of null")
    try:
        return getattr(o, name)
    except AttributeError:
        raise KeyError("Key Error: '{}' not found".format(name))


def _ms_member_soft(o, name):
    try:
        return _ms_member(o, name)
    except Exception:
        return None


def _ms_setmember(o, name, v):
    t = type(o)
    if t is _MsType:
        _MS_TYPE_EXT[o.name][name] = v
        return
    if t is dict:
        o[name] = v
        return
    if o is None:
        raise TypeError(
            "Null Reference Exception: can't access member of null")
    try:
        setattr(o, name, v)
    except Exception as e:
        raise TypeError("cannot set member '{}': {}".format(name, e))


def _ms_auto(v):
    """Bare variable read: auto-invoke function values."""
    if getattr(v, "_ms_user", False):
        return v(_ms_self=None)
    if getattr(v, "_ms_intrinsic", False):
        return v()
    return v


def _ms_mauto(o, name):
    """Member read: auto-invoke zero-arg function values with self=o."""
    v = _ms_member(o, name)
    if getattr(v, "_ms_intrinsic", False):
        if getattr(v, "_ms_selfstyle", False):
            return v(o)
        return v()
    if getattr(v, "_ms_user", False):
        return v(_ms_self=o)
    return v


def _ms_call_raw(fn, args):
    # Mirrors the interpreter's invoke() for non-function values:
    # calling a non-callable with 0 args returns the value itself;
    # with args it is an error (E_CALL, or E_NULL for null).
    if callable(fn):
        return fn(*args)
    if not args:
        return fn
    if fn is None:
        raise TypeError("Null Reference Exception: calling null")
    raise TypeError("Too Many Arguments (value is not callable)")


def _ms_call_direct(fn, *args):
    if getattr(fn, "_ms_user", False):
        return fn(*args, _ms_self=None)
    return _ms_call_raw(fn, _pyb.list(args))


def _ms_call_value(fn, args):
    if getattr(fn, "_ms_user", False):
        return fn(*args, _ms_self=None)
    return _ms_call_raw(fn, args)


def _ms_mcall(obj_thunk, name, argthunks):
    o = obj_thunk()
    fn = _ms_member(o, name)
    args = [t() for t in argthunks]
    if getattr(fn, "_ms_intrinsic", False):
        if getattr(fn, "_ms_selfstyle", False):
            return fn(o, *args)
        return fn(*args)
    if getattr(fn, "_ms_user", False):
        return fn(*args, _ms_self=o)
    return _ms_call_raw(fn, args)


def _ms_icall(obj_thunk, idx_thunk, argthunks):
    o = obj_thunk()
    i = idx_thunk()
    fn = _ms_index(o, i)
    args = [t() for t in argthunks]
    if getattr(fn, "_ms_user", False):
        return fn(*args, _ms_self=o)
    return _ms_call_raw(fn, args)


def _ms_call_expr(fn_thunk, argthunks):
    fn = fn_thunk()
    args = [t() for t in argthunks]
    return _ms_call_value(fn, args)


def _ms_slice(o, f, t):
    if isinstance(o, _pyb.list):
        n = _pyb.len(o)
        fv = int(_ms_asnum(f)) if f is not None else 0
        if fv < 0:
            fv += n
        if fv < 0:
            fv = 0
        if fv > n:
            fv = n
        if t is None:
            tv = n - 1
        else:
            tv = int(_ms_asnum(t))
            if tv < 0:
                tv += n
        if tv >= n:
            tv = n - 1
        out = []
        if fv < n and tv >= fv and tv >= 0:
            out.extend(o[fv:tv + 1])
        return out
    if isinstance(o, _pyb.str):
        n = _pyb.len(o)
        fv = int(_ms_asnum(f)) if f is not None else 0
        if fv < 0:
            fv += n
        if fv < 0:
            fv = 0
        if fv > n:
            fv = n
        if t is None:
            tv = n - 1
        else:
            tv = int(_ms_asnum(t))
            if tv < 0:
                tv += n
        if tv >= n:
            tv = n - 1
        if fv >= n or tv < fv or tv < 0:
            return ""
        return o[fv:tv + 1]
    raise TypeError("cannot slice {}".format(_ms_type_name(o)))


def _ms_iter(it):
    t = type(it)
    if t is _pyb.list or t is _pyb.str:
        return _pyb.list(it)
    if t is dict:
        return [{"key": k, "value": v} for k, v in it.items()]
    if it is None:
        return []
    raise TypeError("cannot iterate over {}".format(_ms_type_name(it)))


def _ms_unpack_item(item, n):
    if isinstance(item, _pyb.list):
        vals = _pyb.list(item)
    elif isinstance(item, dict) and "key" in item and "value" in item:
        vals = [item["key"], item["value"]]
    elif isinstance(item, dict):
        vals = _pyb.list(item.values())
    else:
        vals = [item]
    if _pyb.len(vals) >= n:
        return tuple(vals[:n])
    return tuple(vals + [None] * (n - _pyb.len(vals)))


def _ms_iterm(it, n):
    t = type(it)
    if t is dict:
        out = []
        for k, v in it.items():
            tup = [k, v]
            if _pyb.len(tup) >= n:
                out.append(tuple(tup[:n]))
            else:
                out.append(tuple(tup + [None] * (n - _pyb.len(tup))))
        return out
    if t is _pyb.list:
        return [_ms_unpack_item(item, n) for item in it]
    if t is _pyb.str:
        if n == 1:
            return [(c,) for c in it]
        return [(c,) + (None,) * (n - 1) for c in it]
    if it is None:
        return []
    raise TypeError("cannot iterate over {}".format(_ms_type_name(it)))


def _ms_pyimport(name):
    if name is None:
        raise ImportError("import: module name required")
    if not isinstance(name, _pyb.str):
        raise ImportError("import: module name must be a string")
    return _importlib.import_module(name)


def _ms_value_compare(x, y):
    if x is None:
        return 0 if y is None else 1
    if y is None:
        return -1
    if isinstance(x, _pyb.str) or isinstance(y, _pyb.str):
        sx, sy = _ms_display(x), _ms_display(y)
        return -1 if sx < sy else (1 if sx > sy else 0)
    if _ms_isnum(x) and _ms_isnum(y):
        return -1 if x < y else (1 if x > y else 0)
    return 0


def _ms_to_double(v):
    if v is None:
        return 0.0
    if isinstance(v, bool):
        return float(v)
    if isinstance(v, (int, float)):
        return float(v)
    return 0.0


def _ms_hash_value(v):
    if v is None:
        return 0
    if isinstance(v, _pyb.list):
        h = 0
        for e in v:
            h = (h * 31 + _ms_hash_value(e)) & 0xFFFFFFFF
        return h
    if isinstance(v, dict):
        h = 0
        for k in v:
            h = (h * 31 + _ms_hash_value(k) ^ _ms_hash_value(v[k])) & 0xFFFFFFFF
        return h
    try:
        return _pyb.hash(v) & 0x7FFFFFFF
    except TypeError:
        return 0


def _ms_bit(op, x, y):
    x = _ms_asnum(x)
    y = _ms_asnum(y)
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


def _ms_write(text):
    _sys.stdout.write(text)


def _ms_intr(name, params, selfstyle=False):
    def deco(fn):
        fn._ms_intrinsic = True
        fn._ms_selfstyle = selfstyle
        fn._ms_params = tuple(params)
        fn._ms_name = name
        return fn
    return deco


@_ms_intr("abs", ("x",))
def abs(x=0):
    return _ms_num(_pyb.abs(_ms_asnum(x)))


@_ms_intr("acos", ("x",))
def acos(x=0):
    return _math.acos(_ms_asnum(x))


@_ms_intr("asin", ("x",))
def asin(x=0):
    return _math.asin(_ms_asnum(x))


@_ms_intr("atan", ("y", "x"))
def atan(y=0, x=1):
    y = _ms_asnum(y)
    x = _ms_asnum(x)
    if x == 1.0:
        return _math.atan(y)
    return _math.atan2(y, x)


@_ms_intr("ceil", ("x",))
def ceil(x=0):
    return _ms_num(_math.ceil(_ms_asnum(x)))


@_ms_intr("cos", ("radians",))
def cos(radians=0):
    return _math.cos(_ms_asnum(radians))


@_ms_intr("floor", ("x",))
def floor(x=0):
    return _ms_num(_math.floor(_ms_asnum(x)))


@_ms_intr("sin", ("radians",))
def sin(radians=0):
    return _math.sin(_ms_asnum(radians))


@_ms_intr("sqrt", ("x",))
def sqrt(x=0):
    return _math.sqrt(_ms_asnum(x))


@_ms_intr("pow", ("x", "y"))
def pow(x=0, y=1):
    try:
        return _math.pow(_ms_asnum(x), _ms_asnum(y))
    except (ValueError, OverflowError):
        return None


@_ms_intr("tan", ("radians",))
def tan(radians=0):
    return _math.tan(_ms_asnum(radians))


@_ms_intr("sign", ("x",))
def sign(x=0):
    x = _ms_asnum(x)
    return (x > 0) - (x < 0)


@_ms_intr("round", ("x", "decimalPlaces"))
def round(x=0, decimalPlaces=0):
    return _ms_num(_pyb.round(_ms_asnum(x), int(_ms_asnum(decimalPlaces))))


@_ms_intr("log", ("x", "base"))
def log(x=0, base=None):
    x = _ms_asnum(x)
    b = 10.0 if base is None else _ms_asnum(base)
    if _pyb.abs(b - 2.718282) < 0.000001:
        return _math.log(x)
    return _math.log(x) / _math.log(b)


@_ms_intr("pi", ())
def pi():
    return _math.pi


@_ms_intr("rnd", ("seed",))
def rnd(seed=None):
    global _ms_rng
    if seed is not None:
        _ms_rng = _random.Random(int(_ms_asnum(seed)))
    if _ms_rng is None:
        _ms_rng = _random.Random()
    return _ms_rng.random()


@_ms_intr("char", ("code",))
def char(code=0):
    return _pyb.chr(int(_ms_asnum(code)))


@_ms_intr("str", ("x",))
def str(x=""):
    if x is None:
        return ""
    return _ms_display(x)


@_ms_intr("bitAnd", ("x", "y"))
def bitAnd(x=0, y=0):
    return _ms_bit("and", x, y)


@_ms_intr("bitOr", ("x", "y"))
def bitOr(x=0, y=0):
    return _ms_bit("or", x, y)


@_ms_intr("bitXor", ("x", "y"))
def bitXor(x=0, y=0):
    return _ms_bit("xor", x, y)


@_ms_intr("hash", ("x",))
def hash(x=None):
    return _ms_hash_value(x)


@_ms_intr("refEquals", ("a", "b"))
def refEquals(a=None, b=None):
    if _ms_isnum(a) and _ms_isnum(b):
        return 1 if _ms_eq(a, b) == 1 else 0
    return 1 if a is b else 0


@_ms_intr("time", ())
def time():
    return _time.monotonic() - _MS_START


@_ms_intr("wait", ("seconds",))
def wait(seconds=0):
    secs = _ms_asnum(seconds)
    if secs > 0:
        _time.sleep(secs)
    return None


@_ms_intr("version", ())
def version():
    return "miniscript-py 1.0 (language 1.6-compatible)"


@_ms_intr("stackTrace", ())
def stackTrace():
    return []


@_ms_intr("yield", ())
def yield_u():
    return None


@_ms_intr("pyimport", ("name",))
def pyimport(name=None):
    return _ms_pyimport(name)


@_ms_intr("funcRef", ())
def funcRef():
    return _MS_FUNCTION


@_ms_intr("number", ())
def number():
    return _MS_NUMBER


@_ms_intr("string", ())
def string():
    return _MS_STRING


@_ms_intr("list", ())
def list():
    return _MS_LIST


@_ms_intr("map", ())
def map():
    return _MS_MAP


@_ms_intr("range", ("from", "to", "step"))
def range(fv=0, tv=0, step=None):
    fv = _ms_asnum(fv)
    tv = _ms_asnum(tv)
    st = 1 if tv >= fv else -1
    if step is not None:
        st = _ms_asnum(step)
    if st == 0:
        raise ValueError("range() error (step==0)")
    out = []
    v = fv
    if st > 0:
        while v <= tv:
            out.append(_ms_num(v))
            v += st
    else:
        while v >= tv:
            out.append(_ms_num(v))
            v += st
    return out


@_ms_intr("print", ("s", "delimiter"))
def print(s="", delimiter=None):
    text = "null" if s is None else _ms_display(s)
    if delimiter is None:
        _ms_write(text + "\n")
    else:
        _ms_write(text + _ms_display(delimiter))
    return None


@_ms_intr("input", ("prompt",))
def input(prompt=None):
    if prompt is not None and prompt != "":
        _ms_write(_ms_display(prompt))
    _sys.stdout.flush()
    line = _sys.stdin.readline()
    if line == "":
        return None
    return line.rstrip("\n").rstrip("\r")


@_ms_intr("fileRead", ("path",))
def fileRead(path=""):
    if path is None:
        raise TypeError("fileRead: path is required")
    try:
        with _pyb.open(_ms_display(path), "r", encoding="utf-8") as f:
            return f.read()
    except OSError:
        return None


@_ms_intr("fileWrite", ("path", "text"))
def fileWrite(path="", text=""):
    if path is None:
        raise TypeError("fileWrite: path is required")
    text = "" if text is None else _ms_display(text)
    with _pyb.open(_ms_display(path), "w", encoding="utf-8") as f:
        f.write(text)
    return None


@_ms_intr("val", ("x",), True)
def val(*a):
    x = a[0] if a else None
    if x is None:
        return None
    if not isinstance(x, _pyb.str):
        return _ms_asnum(x) if isinstance(x, (int, float)) else None
    t = x.strip()
    if t == "":
        return None
    try:
        return _ms_num(int(t))
    except ValueError:
        pass
    try:
        return _ms_num(float(t))
    except ValueError:
        return None


@_ms_intr("code", ("x",), True)
def code(*a):
    x = a[0] if a else None
    if not isinstance(x, _pyb.str) or _pyb.len(x) == 0:
        return None
    return _pyb.ord(x[0])


@_ms_intr("len", (), True)
def len(*a):
    s = a[0] if a else None
    if isinstance(s, (_pyb.list, _pyb.str, dict)):
        return _pyb.len(s)
    return None


@_ms_intr("toString", (), True)
def toString(*a):
    s = a[0] if a else None
    return "" if s is None else _ms_display(s)


@_ms_intr("indexes", (), True)
def indexes(*a):
    s = a[0] if a else None
    if isinstance(s, dict):
        return _pyb.list(s.keys())
    if isinstance(s, (_pyb.str, _pyb.list)):
        return _pyb.list(_pyb.range(_pyb.len(s)))
    return None


@_ms_intr("values", (), True)
def values(*a):
    s = a[0] if a else None
    if isinstance(s, dict):
        return _pyb.list(s.values())
    if isinstance(s, (_pyb.str, _pyb.list)):
        return _pyb.list(s)
    return None


@_ms_intr("sum", (), True)
def sum(*a):
    s = a[0] if a else None
    total = 0.0
    if isinstance(s, _pyb.list):
        for v in s:
            total += _ms_to_double(v)
    elif isinstance(s, dict):
        for v in s.values():
            total += _ms_to_double(v)
    return _ms_num(total)


@_ms_intr("hasIndex", ("index",), True)
def hasIndex(*a):
    s = a[0] if a else None
    idx = a[1] if _pyb.len(a) > 1 else None
    if isinstance(s, (_pyb.list, _pyb.str)):
        n = _pyb.len(s)
        k = int(_ms_asnum(idx))
        return 1 if (-n <= k < n) else 0
    if isinstance(s, dict):
        return 1 if idx in s else 0
    return None


@_ms_intr("indexOf", ("value", "after"), True)
def indexOf(*a):
    s = a[0] if a else None
    value = a[1] if _pyb.len(a) > 1 else None
    after = a[2] if _pyb.len(a) > 2 else None
    if isinstance(s, _pyb.list):
        start = 0
        if after is not None:
            ai = int(_ms_asnum(after))
            if ai < -1:
                ai += _pyb.len(s)
            if ai < -1 or ai >= _pyb.len(s) - 1:
                return None
            start = ai + 1
        for k in _pyb.range(start, _pyb.len(s)):
            if _ms_eq(s[k], value) == 1:
                return k
        return None
    if isinstance(s, _pyb.str):
        if value is None or not isinstance(value, _pyb.str):
            return None
        start = 0
        if after is not None:
            ai = int(_ms_asnum(after))
            if ai < -1:
                ai += _pyb.len(s)
            if ai < -1 or ai >= _pyb.len(s) - 1:
                return None
            start = ai + 1
        idx = s.find(value, start)
        return idx if idx >= 0 else None
    if isinstance(s, dict):
        saw = after is None
        for k in s:
            if not saw:
                if _ms_eq(k, after) == 1:
                    saw = True
            else:
                if _ms_eq(s[k], value) == 1:
                    return k
        return None
    return None


@_ms_intr("insert", ("index", "value"), True)
def insert(*a):
    s = a[0] if a else None
    index = a[1] if _pyb.len(a) > 1 else None
    value = a[2] if _pyb.len(a) > 2 else None
    if index is None:
        raise TypeError("insert: index argument required")
    if isinstance(s, _pyb.list):
        idx = int(_ms_asnum(index))
        if idx < 0:
            idx += _pyb.len(s) + 1
        if idx < 0 or idx > _pyb.len(s):
            raise IndexError("insert: index out of range")
        s.insert(idx, value)
        return s
    if isinstance(s, _pyb.str):
        idx = int(_ms_asnum(index))
        if idx < 0:
            idx += _pyb.len(s) + 1
        if idx < 0 or idx > _pyb.len(s):
            raise IndexError("insert: index out of range")
        ins = _ms_display(value)
        return s[:idx] + ins + s[idx:]
    if isinstance(s, dict):
        s[index] = value
        return s
    raise TypeError("insert called on invalid type")


@_ms_intr("remove", ("key",), True)
def remove(*a):
    s = a[0] if a else None
    k = a[1] if _pyb.len(a) > 1 else None
    if isinstance(s, dict):
        if k in s:
            del s[k]
            return 1
        return 0
    if isinstance(s, _pyb.list):
        if k is None:
            raise TypeError("argument to 'remove' must not be null")
        idx = int(_ms_asnum(k))
        if idx < 0:
            idx += _pyb.len(s)
        if idx < 0 or idx >= _pyb.len(s):
            raise IndexError("Index Error (list index out of range)")
        del s[idx]
        return None
    if isinstance(s, _pyb.str):
        if k is None:
            raise TypeError("argument to 'remove' must not be null")
        sub = _ms_display(k)
        pos = s.find(sub)
        if pos < 0:
            return s
        return s[:pos] + s[pos + _pyb.len(sub):]
    raise TypeError("Type Error: 'remove' requires map, _pyb.list, or string")


@_ms_intr("replace", ("oldval", "newval", "maxCount"), True)
def replace(*a):
    s = a[0] if a else None
    oldval = a[1] if _pyb.len(a) > 1 else None
    newval = a[2] if _pyb.len(a) > 2 else None
    maxcount = a[3] if _pyb.len(a) > 3 else None
    mc = -1
    if maxcount is not None:
        mc = int(_ms_asnum(maxcount))
        if mc < 1:
            return s
    count = 0
    if isinstance(s, dict):
        changes = []
        for key in s:
            if _ms_eq(s[key], oldval) == 1:
                changes.append(key)
                count += 1
                if mc > 0 and count == mc:
                    break
        for key in changes:
            s[key] = newval
        return s
    if isinstance(s, _pyb.list):
        for idx in _pyb.range(_pyb.len(s)):
            if _ms_eq(s[idx], oldval) == 1:
                s[idx] = newval
                count += 1
                if mc > 0 and count == mc:
                    break
        return s
    if isinstance(s, _pyb.str):
        oldstr = "" if oldval is None else _ms_display(oldval)
        if oldstr == "":
            raise TypeError("replace: oldval argument is empty")
        newstr = "" if newval is None else _ms_display(newval)
        out = s
        idx = 0
        while True:
            pos = out.find(oldstr, idx)
            if pos < 0:
                break
            out = out[:pos] + newstr + out[pos + _pyb.len(oldstr):]
            idx = pos + _pyb.len(newstr)
            count += 1
            if mc > 0 and count == mc:
                break
        return out
    raise TypeError("Type Error: 'replace' requires map, _pyb.list, or string")


@_ms_intr("join", ("delimiter",), True)
def join(*a):
    s = a[0] if a else None
    delim = a[1] if _pyb.len(a) > 1 else " "
    if delim is None:
        delim = " "
    else:
        delim = _ms_display(delim)
    if not isinstance(s, _pyb.list):
        return s
    parts = []
    for v in s:
        parts.append("" if v is None else _ms_display(v))
    return delim.join(parts)


@_ms_intr("split", ("delimiter", "maxCount"), True)
def split(*a):
    s = a[0] if a else None
    delim = a[1] if _pyb.len(a) > 1 else " "
    if delim is None:
        delim = " "
    else:
        delim = _ms_display(delim)
    maxcount = a[2] if _pyb.len(a) > 2 else -1
    mc = -1
    if maxcount is not None:
        mc = int(_ms_asnum(maxcount))
    st = s if isinstance(s, _pyb.str) else _ms_display(s)
    result = []
    pos = 0
    n = _pyb.len(st)
    while pos < n:
        if mc >= 0 and _pyb.len(result) == mc - 1:
            next_pos = n
        elif delim == "":
            next_pos = pos + 1
        else:
            next_pos = st.find(delim, pos)
            if next_pos < 0:
                next_pos = n
        result.append(st[pos:next_pos])
        pos = next_pos + _pyb.len(delim)
        if pos == n and _pyb.len(delim) > 0:
            result.append("")
    return result


@_ms_intr("lower", (), True)
def lower(*a):
    s = a[0] if a else None
    if isinstance(s, _pyb.str):
        return s.lower()
    return s


@_ms_intr("upper", (), True)
def upper(*a):
    s = a[0] if a else None
    if isinstance(s, _pyb.str):
        return s.upper()
    return s


@_ms_intr("slice", ("from", "to"), True)
def slice(*a):
    s = a[0] if a else None
    fr = a[1] if _pyb.len(a) > 1 else 0
    to = a[2] if _pyb.len(a) > 2 else None
    return _ms_slice(s, fr, to)


@_ms_intr("sort", ("byKey", "ascending"), True)
def sort(*a):
    s = a[0] if a else None
    bykey = a[1] if _pyb.len(a) > 1 else None
    ascending = a[2] if _pyb.len(a) > 2 else 1
    if not isinstance(s, _pyb.list) or _pyb.len(s) < 2:
        return s
    asc = _ms_truth(ascending) if ascending is not None else True

    def kv(item):
        if bykey is None:
            return item
        return _ms_member_soft(item, bykey)

    def cmpf(x, y):
        c = _ms_value_compare(kv(x), kv(y))
        return c if asc else -c

    s[:] = _pyb.sorted(s, key=_functools.cmp_to_key(cmpf))
    return s


@_ms_intr("shuffle", (), True)
def shuffle(*a):
    global _ms_rng
    s = a[0] if a else None
    if _ms_rng is None:
        _ms_rng = _random.Random()
    if isinstance(s, _pyb.list):
        _ms_rng.shuffle(s)
    elif isinstance(s, dict):
        keys = _pyb.list(s.keys())
        vals = [s[k] for k in keys]
        _ms_rng.shuffle(vals)
        for k, v in _pyb.zip(keys, vals):
            s[k] = v
    return s


@_ms_intr("push", ("value",), True)
def push(*a):
    s = a[0] if a else None
    value = a[1] if _pyb.len(a) > 1 else None
    if isinstance(s, _pyb.list):
        s.append(value)
        return s
    if isinstance(s, dict):
        s[value] = 1
        return s
    raise TypeError("push called on invalid type")


@_ms_intr("pop", (), True)
def pop(*a):
    s = a[0] if a else None
    if isinstance(s, _pyb.list):
        if _pyb.len(s) < 1:
            return None
        return s.pop()
    if isinstance(s, dict):
        if _pyb.len(s) < 1:
            return None
        key = next(iter(s.keys()))
        del s[key]
        return key
    return None


@_ms_intr("pull", (), True)
def pull(*a):
    s = a[0] if a else None
    if isinstance(s, _pyb.list):
        if _pyb.len(s) < 1:
            return None
        return s.pop(0)
    if isinstance(s, dict):
        if _pyb.len(s) < 1:
            return None
        key = next(iter(s.keys()))
        del s[key]
        return key
    return None


colorReset = _ms_intr("colorReset", ())(lambda: "\033[0m")
colorBold = _ms_intr("colorBold", ())(lambda: "\033[1m")
colorDim = _ms_intr("colorDim", ())(lambda: "\033[2m")
colorUnderline = _ms_intr("colorUnderline", ())(lambda: "\033[4m")
colorBlink = _ms_intr("colorBlink", ())(lambda: "\033[5m")
colorReverse = _ms_intr("colorReverse", ())(lambda: "\033[7m")
colorHidden = _ms_intr("colorHidden", ())(lambda: "\033[8m")
colorBlack = _ms_intr("colorBlack", ())(lambda: "\033[30m")
colorRed = _ms_intr("colorRed", ())(lambda: "\033[31m")
colorGreen = _ms_intr("colorGreen", ())(lambda: "\033[32m")
colorYellow = _ms_intr("colorYellow", ())(lambda: "\033[33m")
colorBlue = _ms_intr("colorBlue", ())(lambda: "\033[34m")
colorMagenta = _ms_intr("colorMagenta", ())(lambda: "\033[35m")
colorCyan = _ms_intr("colorCyan", ())(lambda: "\033[36m")
colorWhite = _ms_intr("colorWhite", ())(lambda: "\033[37m")
colorBgBlack = _ms_intr("colorBgBlack", ())(lambda: "\033[40m")
colorBgRed = _ms_intr("colorBgRed", ())(lambda: "\033[41m")
colorBgGreen = _ms_intr("colorBgGreen", ())(lambda: "\033[42m")
colorBgYellow = _ms_intr("colorBgYellow", ())(lambda: "\033[43m")
colorBgBlue = _ms_intr("colorBgBlue", ())(lambda: "\033[44m")
colorBgMagenta = _ms_intr("colorBgMagenta", ())(lambda: "\033[45m")
colorBgCyan = _ms_intr("colorBgCyan", ())(lambda: "\033[46m")
colorBgWhite = _ms_intr("colorBgWhite", ())(lambda: "\033[47m")
colorBrightBlack = _ms_intr("colorBrightBlack", ())(lambda: "\033[90m")
colorBrightRed = _ms_intr("colorBrightRed", ())(lambda: "\033[91m")
colorBrightGreen = _ms_intr("colorBrightGreen", ())(lambda: "\033[92m")
colorBrightYellow = _ms_intr("colorBrightYellow", ())(lambda: "\033[93m")
colorBrightBlue = _ms_intr("colorBrightBlue", ())(lambda: "\033[94m")
colorBrightMagenta = _ms_intr("colorBrightMagenta", ())(lambda: "\033[95m")
colorBrightCyan = _ms_intr("colorBrightCyan", ())(lambda: "\033[96m")
colorBrightWhite = _ms_intr("colorBrightWhite", ())(lambda: "\033[97m")
colorBgBrightBlack = _ms_intr("colorBgBrightBlack", ())(lambda: "\033[100m")
colorBgBrightRed = _ms_intr("colorBgBrightRed", ())(lambda: "\033[101m")
colorBgBrightGreen = _ms_intr("colorBgBrightGreen", ())(lambda: "\033[102m")
colorBgBrightYellow = _ms_intr("colorBgBrightYellow", ())(lambda: "\033[103m")
colorBgBrightBlue = _ms_intr("colorBgBrightBlue", ())(lambda: "\033[104m")
colorBgBrightMagenta = _ms_intr("colorBgBrightMagenta", ())(lambda: "\033[105m")
colorBgBrightCyan = _ms_intr("colorBgBrightCyan", ())(lambda: "\033[106m")
colorBgBrightWhite = _ms_intr("colorBgBrightWhite", ())(lambda: "\033[107m")


@_ms_intr("colorFg256", ("n",))
def colorFg256(n=0):
    return "\033[38;5;{}m".format(int(_ms_asnum(n)))


@_ms_intr("colorBg256", ("n",))
def colorBg256(n=0):
    return "\033[48;5;{}m".format(int(_ms_asnum(n)))


@_ms_intr("colorFgRgb", ("r", "g", "b"))
def colorFgRgb(r=0, g=0, b=0):
    return "\033[38;2;{};{};{}m".format(
        int(_ms_asnum(r)), int(_ms_asnum(g)), int(_ms_asnum(b)))


@_ms_intr("colorBgRgb", ("r", "g", "b"))
def colorBgRgb(r=0, g=0, b=0):
    return "\033[48;2;{};{};{}m".format(
        int(_ms_asnum(r)), int(_ms_asnum(g)), int(_ms_asnum(b)))


color = {
    "reset": colorReset,
    "bold": colorBold, "dim": colorDim, "underline": colorUnderline,
    "blink": colorBlink, "reverse": colorReverse, "hidden": colorHidden,
    "black": colorBlack, "red": colorRed, "green": colorGreen,
    "yellow": colorYellow, "blue": colorBlue, "magenta": colorMagenta,
    "cyan": colorCyan, "white": colorWhite,
    "bgBlack": colorBgBlack, "bgRed": colorBgRed, "bgGreen": colorBgGreen,
    "bgYellow": colorBgYellow, "bgBlue": colorBgBlue,
    "bgMagenta": colorBgMagenta, "bgCyan": colorBgCyan,
    "bgWhite": colorBgWhite,
    "brightBlack": colorBrightBlack, "brightRed": colorBrightRed,
    "brightGreen": colorBrightGreen, "brightYellow": colorBrightYellow,
    "brightBlue": colorBrightBlue, "brightMagenta": colorBrightMagenta,
    "brightCyan": colorBrightCyan, "brightWhite": colorBrightWhite,
    "bgBrightBlack": colorBgBrightBlack, "bgBrightRed": colorBgBrightRed,
    "bgBrightGreen": colorBgBrightGreen,
    "bgBrightYellow": colorBgBrightYellow,
    "bgBrightBlue": colorBgBrightBlue,
    "bgBrightMagenta": colorBgBrightMagenta,
    "bgBrightCyan": colorBgBrightCyan,
    "bgBrightWhite": colorBgBrightWhite,
    "fg256": colorFg256, "bg256": colorBg256,
    "fgRgb": colorFgRgb, "bgRgb": colorBgRgb,
}


_MS_INTRINSICS = {}
for _n, _f in _pyb.list(_MODULE_DICT.items()):
    if getattr(_f, "_ms_intrinsic", False):
        _MS_INTRINSICS[getattr(_f, "_ms_name", _n)] = _f


@_ms_intr("intrinsics", ())
def intrinsics():
    return dict(_MS_INTRINSICS)


_MS_STRING_METHODS = _pyb.frozenset((
    "len", "upper", "lower", "val", "code", "indexOf", "insert", "remove",
    "replace", "split", "hasIndex", "slice", "indexes", "values"))
_MS_LIST_METHODS = _MS_STRING_METHODS | _pyb.frozenset(
    ("sum", "sort", "shuffle", "push", "pop", "pull", "join"))
_MS_MAP_METHODS = _pyb.frozenset((
    "len", "indexes", "values", "hasIndex", "indexOf", "insert", "push",
    "pop", "pull", "remove", "replace"))
'''


if __name__ == "__main__":
    sys.exit(main())
