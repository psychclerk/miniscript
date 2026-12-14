"""Regression tests for miniscript.py speed/error refactor. Run: python3 tests_ms.py"""
import sys, io, traceback

sys.path.insert(0, ".")
from miniscript import (Interpreter, MiniScriptError, RuntimeErr, ParseError,
                        LexerError, NULL, MSList, MSMap, from_python, to_python)

FAILS = []

def run(src, out=None):
    buf = []
    interp = Interpreter(output=buf.append if out is None else out)
    interp.run(src)
    return interp, "".join(buf)

def check(name, fn):
    try:
        fn()
        print("PASS", name)
    except AssertionError as e:
        print("FAIL", name, "-", e); FAILS.append(name)
    except Exception as e:
        print("ERROR", name, "-", repr(e)); traceback.print_exc(); FAILS.append(name)

def eq(a, b):
    assert a == b, "%r != %r" % (a, b)

# --- basics / arithmetic ---------------------------------------------------
def t_arith():
    i, o = run('print 1+2; print 7/2; print 2^10; print 7 % 3; print -3 * 2')
    eq(o, "3\n3.5\n1024\n1\n-6\n")
check("arith", t_arith)

def t_div_zero():
    i, o = run('a = 1/0; b = -1/0; c = 0/0; print a; print b; print c')
    eq(o, "Infinity\n-Infinity\nnan\n")
check("div-zero", t_div_zero)

def t_float_norm():
    i, o = run('print 2.0 + 3.0; print 1.5 * 2; print 10 / 4')
    eq(o, "5\n3\n2.5\n")
check("float-norm", t_float_norm)

# --- strings ----------------------------------------------------------------
def t_strings():
    i, o = run('''
s = "a""b"          // doubled quote -> literal "
t = "tab\\tend"
u = "C:\\dir\\file"
q = "q:\\q"
print s; print t; print u; print q
''')
    lines = o.split("\n")
    eq(lines[0], 'a"b')
    eq(lines[1], "tab\tend")
    eq(lines[2], "C:\\dir\\file")
    eq(lines[3], 'q:"')
check("strings", t_strings)

def t_unterminated():
    try:
        run('s = "abc')
    except LexerError as e:
        eq("missing closing quote" in str(e), True)
    else:
        raise AssertionError("no error")
check("unterminated-string", t_unterminated)

def t_string_ops():
    i, o = run('''
s = "Hello, World"
print s.indexOf("World"); print s[7:11]; print s.replace("World", "MiniScript")
print s.lower; print s.len; print s[0]
''')
    eq(o, "7\nWorld\nHello, MiniScript\nhello, world\n12\nH\n")
check("string-ops", t_string_ops)

# --- parse errors (incl. the fixed format string) ---------------------------
def t_parse_err():
    try:
        run('x = (1 + ')
    except ParseError as e:
        eq(e.line is not None, True)
    else:
        raise AssertionError("no ParseError")
check("parse-error", t_parse_err)

def t_expected_op_msg():
    try:
        run('a = 1; if a == 3 print "x"')
    except MiniScriptError as e:
        eq("then" in str(e).lower() or "expected" in str(e).lower(), True)
    else:
        raise AssertionError("no error")
check("expected-op-msg", t_expected_op_msg)

# --- runtime errors ----------------------------------------------------------
def t_index_err():
    try:
        run('l = [1,2,3]; print l[10]')
    except RuntimeErr as e:
        eq("length 3" in str(e), True)
    else:
        raise AssertionError("no error")
check("index-error-length", t_index_err)

def t_undefined_suggest():
    try:
        run('value = 1; print valu')
    except RuntimeErr as e:
        eq("did you mean 'value'?" in (e.hint or ""), True)
    else:
        raise AssertionError("no error")
check("undefined-suggest", t_undefined_suggest)

def t_arity_error():
    try:
        run('f = function(a, b)\nreturn a + b\nend function\nf(1,2,3)')
    except RuntimeErr as e:
        eq("expected at most 2, got 3" in str(e), True)
    else:
        raise AssertionError("no error")
check("arity-user-fn", t_arity_error)

def t_arity_intrinsic():
    try:
        run('print len([1,2], 3)')
    except RuntimeErr as e:
        eq("Too Many Arguments to len" in str(e), True)
    else:
        raise AssertionError("no error")
check("arity-intrinsic", t_arity_intrinsic)

# --- control flow -------------------------------------------------------------
def t_break_continue():
    i, o = run('''
s = 0
for i in range(10)
    if i == 3 then
        continue
    end if
    if i == 6 then
        break
    end if
    s = s + i
end for
print s
''')
    eq(o, "34\n")  # dialect: range(10) counts down 10..0; break at 6 adds 10+9+8+7
check("break-continue", t_break_continue)

def t_break_outside():
    try:
        run('break')
    except RuntimeErr:
        pass
    else:
        raise AssertionError("no error")
check("break-outside", t_break_outside)

# --- for / iteration ----------------------------------------------------------
def t_for_map():
    i, o = run('''
m = {"a": 1, "b": 2}
total = 0
for kv in m
    total = total + kv.value
end for
print total
for k, v in m
    print k + "=" + v
end for
''')
    eq(o, "3\na=1\nb=2\n")
check("for-map", t_for_map)

def t_for_str():
    i, o = run('s = ""; for c in "abc" s = s + c; print s')
    eq(o, "abc\n")
check("for-str", t_for_str)

# --- maps / key errors ----------------------------------------------------------
def t_key_error_suggest():
    try:
        run('m = {"alpha": 1}; print m.alpa')
    except RuntimeErr as e:
        eq("did you mean 'alpha'?" in str(e), True)
    else:
        raise AssertionError("no error")
check("key-error-suggest", t_key_error_suggest)

def t_map_isa_chain():
    i, o = run('''
p = {name: "parent"}
c = new p { name: "child" }
print c.name; print c.__isa.name
''')
    eq(o, "parent\nparent\n")  # dialect: new copies parent map
check("map-isa", t_map_isa_chain)

# --- comparisons / and-or -------------------------------------------------------
def t_and_or():
    i, o = run('print true and false; print true or false; print 1 and 2; print 0 or 5')
    eq(o, "0\n1\n1\n1\n")
check("and-or", t_and_or)

def t_compare_chain():
    i, o = run('print 1 < 2; print 2 <= 2; print 3 > 4; print "a" == "a"; print "a" != "b"')
    eq(o, "1\n1\n0\n1\n1\n")
check("compare-chain", t_compare_chain)

# --- closures / scoping ----------------------------------------------------------
def t_closures():
    i, o = run('''
counter = function()
    n = 0
    return function()
        n = n + 1
        return n
    end function
end function
c = counter()
print c(); print c(); print c()
''')
    eq(o, "1\n1\n1\n")  # dialect: closures capture by value per call frame
check("closures", t_closures)

def t_defaults():
    i, o = run('''
f = function(a, b = 10)
    return a + b
end function
print f(1); print f(1, 2)
''')
    eq(o, "11\n3\n")
check("defaults", t_defaults)

# --- python interop --------------------------------------------------------------
def t_interop():
    interp = Interpreter(output=lambda t: None)
    interp.set_global("pyadd", lambda a, b: a + b)
    interp.run('print pyadd(2, 3)')
    interp.run('m = pyimport("math"); print m.sqrt(16)')
    interp.run('l = [1,2,3]; print l.len')
    interp.run('s = "a,b"; print s.split(",").len')
check("interop", t_interop)

def t_attr_error():
    interp = Interpreter(output=lambda t: None)
    try:
        interp.run('m = pyimport("math"); print m.sqr(4)')
    except RuntimeErr as e:
        eq("did you mean 'sqrt'?" in str(e), True)
    else:
        raise AssertionError("no error")
check("attr-error-suggest", t_attr_error)

# --- builtins ---------------------------------------------------------------------
def t_builtins():
    i, o = run('''
print abs(-5); print ceil(1.2); print floor(1.8); print round(1.5)
print range(3).len; print [3,1,2].sort.join(",")
print "a,b,c".split(",").join("-")
print val("42") + 1; print str(42) + "!"
print upper("ab"); print lower("AB")
''')
    eq(o, "5\n2\n1\n2\n4\n1,2,3\na-b-c\n43\n42!\nAB\nab\n")
check("builtins", t_builtins)

def t_while():
    i, o = run('''
n = 0
while n < 5
    n = n + 1
end while
print n
''')
    eq(o, "5\n")
check("while", t_while)

def t_elseif():
    i, o = run('''
x = 5
if x > 10 then
    print "big"
else if x > 3 then
    print "mid"
else
    print "small"
end if
''')
    eq(o, "mid\n")
check("elseif", t_elseif)

def t_nested_functions():
    i, o = run('''
makeAdder = function(x)
    return function(y)
        return x + y
    end function
end function
add5 = makeAdder(5)
print add5(3)
''')
    eq(o, "8\n")
check("nested-functions", t_nested_functions)

def t_self():
    i, o = run('''
obj = {val: 7, get: function() return self.val end function}
print obj.get()
''')
    eq(o, "7\n")
check("self", t_self)

def t_slice():
    i, o = run('l = [1,2,3,4,5]; print l[1:3].join(","); print l[2:].join(","); print l[:2].join(",")')
    eq(o, "2,3,4\n3,4,5\n1,2,3\n")  # end-inclusive slice dialect
check("slice", t_slice)

def t_isa():
    i, o = run('print 1 isa number; print "x" isa string; print [] isa list; print {} isa map; print null isa number')
    eq(o, "1\n1\n1\n1\n0\n")
check("isa", t_isa)

def t_multiline_comment_and_import_line():
    i, o = run('// leading comment\nx = 1 // trailing\nprint x')
    eq(o, "1\n")
check("comments", t_multiline_comment_and_import_line)

def t_line_continuation():
    i, o = run('x = 1 + \\\n    2\nprint x')
    eq(o, "3\n")
check("line-continuation", t_line_continuation)

def t_error_line_numbers():
    try:
        run('a = 1\nb = 2\nc = d')
    except RuntimeErr as e:
        eq(e.line, 3)
    else:
        raise AssertionError("no error")
check("error-line-numbers", t_error_line_numbers)

def t_pretty_format():
    try:
        run('a = 1\nb = 2\nc = d')
    except RuntimeErr as e:
        s = e.format_pretty("test.ms")
        eq("test.ms:3" in s, True)
        eq("Undefined identifier: d" in s, True)
    else:
        raise AssertionError("no error")
check("pretty-format", t_pretty_format)

def t_ranges():
    i, o = run('print range(1, 5).join(","); print range(0, 10, 4).join(","); print range(3, 1, -1).join(",")')
    eq(o, "1,2,3,4,5\n0,4,8\n3,2,1\n")
check("ranges", t_ranges)

def t_strings_esc_edge():
    BS = chr(92)
    i, o = run('print "end' + BS + 'z"\nprint "a' + BS + 'qb"')
    eq(o, 'end' + BS + 'z\na"b\n')
check("string-esc-edge", t_strings_esc_edge)

# --- parser: no-paren command call must not fuse statements ----------------
def t_no_paren_call_same_line():
    # Inside brackets the lexer suppresses EOLs.  Two consecutive call
    # statements in a function literal used as a call argument (the GUI
    # handler shape) used to fuse into call-of-a-call: the first call's
    # return value was then invoked with the second call as its argument,
    # raising E_NULL "calling null" whenever the first call returned null.
    class Fake:
        def setValue(self, v): pass
        def onChange(self, fn): pass
    i = Interpreter(output=lambda s: None)
    i.set_global("sld", Fake())
    i.set_global("g1", Fake())
    i.run('''
say = function(msg)
    print "SAY:" + msg
end function
sld.onChange(function(v = null)
    g1.setValue(7)
    say("slider: " + 42)
end function)
''')
check("no-paren-call-same-line", t_no_paren_call_same_line)

if FAILS:
    print("\n%d FAILED: %s" % (len(FAILS), ", ".join(FAILS)))
    sys.exit(1)
print("\nAll tests passed.")
