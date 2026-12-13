# MiniScript in Rust

A native Rust port of the MiniScript interpreter (`miniscript.py`), with a
native GUI (no Python, no wx). The implementation is validated by differential
conformance testing against the Python interpreter: every test program must
produce byte-identical stdout (and error reports) under both runtimes.

## Workspace

| Crate        | Purpose                                                              |
|--------------|----------------------------------------------------------------------|
| `ms-core`    | Lexer, parser, tree-walking interpreter, intrinsics, MT19937 RNG     |
| `ms-gui`     | Native GUI module (`egui`/`eframe`) exposing the `gui` API to scripts |
| `msrun`      | CLI binary: `msrun program.ms [--gui]`                               |

## Build

```bash
cd rust
cargo build --release
./target/release/msrun program.ms        # console program
./target/release/msrun program.ms --gui  # program that imports gui
```

## Conformance parity highlights

- Dialect details: paren-less command calls, statement-start unary minus,
  whitespace-sensitive postfix `[`/`(`, single-line and block `if ... then`,
  `else if` chains, multi-variable `for k, v in ...` unpacking (`_iterate_multi`
  semantics), bracket line continuations, `@funcRef` without auto-invoke.
- Runtime: MT19937 byte-for-byte compatible with CPython's `random.Random`
  (including tempering and `init_by_array`), ties-even `round(x, d)`,
  `bitAnd/bitOr/bitXor` sign semantics, `hash` fold order, `refEquals`
  identity rules, and the full `color*` ANSI intrinsic family.
- Errors: `path:line: error [CODE]: message` reports with source snippet and
  call stack, `E_ARITY` on excess arguments, clean `E_RECURSION` (interpreter
  runs on a 256 MB-stack worker like the Python runtime).

## Demo

`demo/hello_gui.ms` — a small window with a label, text field and button:

```bash
./target/release/msrun demo/hello_gui.ms --gui
```

## IDE

The MiniScript IDE (`ide.txt`, a MiniScript program) runs unchanged under
`msrun ide.txt --gui`.  Two pieces make that possible:

- **Native bridge modules** (`ms-gui/src/bridge.rs`): `sys`, `os`,
  `subprocess`, `builtins` and `tempfile` are registered as native modules,
  which the `pyimport` intrinsic already consults.  `sys.argv` mirrors
  CPython (`[interpreter, script, extra...]`), and `subprocess.Popen` spawns
  real child processes (stdout/stderr can be redirected to `builtins.open`
  file handles).  `msrun -u interp script` also mirrors `python -u`:
  with two positionals after `-u`, the first ("interpreter script") is
  skipped, so the IDE's Run button works.
- **Extended `gui` API**: `scintillaEditor` (code editor with cursor
  control: `gotoLine`, `getRange`, `getSelectionRange`/`setSelectionRange`,
  `getInsertionPoint`, `appendText`, `setReadOnly`, `setLineNumbers`,
  `setTabWidth`, `clearAll`, `bind`, `onEnter`), `notebook` (alias of
  `tabs`, plus `getPageCount`/`removePage`/`setPageTitle`), `toolBar`
  (`addTool`/`enableTool`/`addSeparator`), `menuBar`
  (`addMenu`/`addItem`/`addSeparator`, attached with `frame.setMenuBar`),
  `statusBar` (multi-field `setText`), `searchCtrl`
  (`setDescriptiveText`), `fileOpen`/`fileSave` dialogs, splitter
  `splitHorizontally`/`splitVertically` with wx pixel-sash semantics
  (negative = from the end), dialog `showModal`/`endModal`, and
  `app.onIdle`/`app.callAfter`.

## Dependencies

- `eframe`/`egui` 0.29 (native GUI)
- `rfd` (native file dialogs on Windows/macOS; on Linux a `zenity`/`kdialog`
  fallback is used so no GTK dev packages are needed)
