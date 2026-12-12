"""Differential + perf test for gui_idehelper.tokenize_miniscript.

Compares the regex-driven tokenizer against a verbatim copy of the original
character-scanner implementation on real and adversarial inputs, then times
both.  Run: python3 tests_tokenizer.py
"""
import sys, time

sys.path.insert(0, ".")
import gui_idehelper as H


def tokenize_original(text, keywords=H.MINISCRIPT_KEYWORDS,
                      builtins=H.MINISCRIPT_BUILTINS,
                      gui_factories=H.GUI_FACTORIES,
                      gui_methods=H.GUI_METHODS,
                      module_api=frozenset()):
    """Verbatim copy of the original char-scanner (reference semantics)."""
    def _is_ident_start(c):
        return c == "_" or (c.isalpha() and c.isascii())

    def _is_ident_part(c):
        return c == "_" or (c.isalnum() and c.isascii())

    n = len(text)
    i = 0
    after_dot = False
    out = []
    while i < n:
        c = text[i]
        if c in " \t\r\n":
            j = i
            while j < n and text[j] in " \t\r\n":
                j += 1
            out.append((i, j - i, H.STYLE_DEFAULT))
            i = j
            continue
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            j = i
            while j < n and text[j] != "\n":
                j += 1
            out.append((i, j - i, H.STYLE_COMMENT))
            i = j
            continue
        if c == '"':
            j = i + 1
            while j < n:
                ch = text[j]
                if ch == "\n" or ch == "\r":
                    break
                if ch == "\\":
                    nxt = text[j + 1] if j + 1 < n else ""
                    if nxt == "" or nxt == "\n" or nxt == "\r":
                        break
                    j += 2
                    continue
                if ch == '"':
                    if j + 1 < n and text[j + 1] == '"':
                        j += 2
                        continue
                    j += 1
                    break
                j += 1
            out.append((i, j - i, H.STYLE_STRING))
            i = j
            after_dot = False
            continue
        if c.isdigit():
            j = i
            while j < n and text[j].isdigit():
                j += 1
            if j < n and text[j] == "." and j + 1 < n and text[j + 1].isdigit():
                j += 1
                while j < n and text[j].isdigit():
                    j += 1
            out.append((i, j - i, H.STYLE_NUMBER))
            i = j
            after_dot = False
            continue
        if _is_ident_start(c):
            j = i
            while j < n and _is_ident_part(text[j]):
                j += 1
            word = text[i:j]
            if after_dot:
                if word in gui_methods or word in gui_factories:
                    st = H.STYLE_GUI_API
                elif word in module_api:
                    st = H.STYLE_MODULE_API
                else:
                    st = H.STYLE_IDENTIFIER
            else:
                if word in keywords:
                    st = H.STYLE_KEYWORD
                elif word in builtins:
                    st = H.STYLE_BUILTIN
                elif word in module_api:
                    st = H.STYLE_MODULE_API
                else:
                    st = H.STYLE_IDENTIFIER
            out.append((i, j - i, st))
            i = j
            after_dot = False
            continue
        two = text[i:i + 2]
        if len(two) == 2 and two in H.TWO_CHAR_OPS:
            out.append((i, 2, H.STYLE_OPERATOR))
            i += 2
            after_dot = False
            continue
        if c in H.ONE_CHAR_OPS:
            out.append((i, 1, H.STYLE_OPERATOR))
            i += 1
            after_dot = (c == ".")
            continue
        out.append((i, 1, H.STYLE_DEFAULT))
        i += 1
        after_dot = False
    return out


BS = chr(92)
CASES = [
    'print "hello"',
    'if x >= 3 and y != 2 then print x',
    'gui.frame("T", 400, 300)',
    'f.setTitle("a""b")',
    's = "escaped ' + BS + 'q quote and ' + BS + 't tab"',
    'p = "C:' + BS + BS + 'dir' + BS + BS + 'file"',
    'u = "unterminated at eol',
    'v = "ends with backslash' + BS,
    'w = "str ends at cr',
    'x = 12; y = 12.5; z = 1e5; q = .5; r = 12.',
    'a = obj.count + list.add // comment "with quote',
    'm = {"key": "value", "n": 1}',
    'value = @"no triple quotes"',
    'f . setTitle("space after dot")',
    'a.b.c.d',
    '$ ^ @ ; ~',
    '',
    '\n\n  \t \r\n',
    'for i in range(10)\n    s += "x"\nend for',
    'a=1;b=2;c=a+b',
    'import "gui"\nfrom "math" import sqrt as root\npyimport("json")',
    'x ^= 2',
    'n = 10000\nwhile n > 0\n    n = n - 1\nend while',
]

notepad = open("notepad_ide.txt").read()
CASES.append(notepad)
CASES.append(notepad.replace("gui.", "gui."))

fails = 0
for idx, src in enumerate(CASES):
    old = tokenize_original(src)
    new = list(H.tokenize_miniscript(src))
    if old != new:
        fails += 1
        print("MISMATCH case", idx, repr(src[:60]))
        for a, b in zip(old, new):
            if a != b:
                print("  old:", a, "new:", b, "ctx:", repr(src[max(0, a[0]-15):a[0]+15]))
                break
        if len(old) != len(new):
            print("  lens:", len(old), len(new))
print("differential cases:", len(CASES), "mismatches:", fails)

with open("/tmp/modapi_probe.txt", "w") as f:
    pass
modapi = H.collect_module_api('import "gui"\nfrom "math" import sqrt as root, floor\npyimport("json")\nimport time')
print("module api sample:", sorted(modapi)[:6], "sqrt" in modapi, "root" in modapi)

perf_src = notepad
t0 = time.perf_counter()
for _ in range(20):
    tokenize_original(perf_src)
t_old = time.perf_counter() - t0
t0 = time.perf_counter()
for _ in range(20):
    list(H.tokenize_miniscript(perf_src))
t_new = time.perf_counter() - t0
print("perf (20x notepad, %d chars): original %.3fs  regex %.3fs  speedup %.1fx"
      % (len(perf_src), t_old, t_new, t_old / t_new))

sys.exit(1 if fails else 0)
