use ms_core::interp::Interp;
use std::process::ExitCode;
use std::rc::Rc;

/// Append a line to the run debug log(s).  Primary: msrun-debug.log next to
/// the exe (easy to find, survives console-less launches); secondary:
/// %TEMP%\\msrun.log (writable even if the exe directory is read-only).
/// Every stage of a run is logged, so a fully silent failure leaves an exact
/// record of the last stage reached -- or nothing at all if main() never ran.
fn log_line(msg: &str) {
    use std::io::Write;
    let stamp = {
        let d = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_secs())
            .unwrap_or(0);
        let (h, m, s) = ((d / 3600 % 24), (d / 60 % 60), (d % 60));
        format!("{}s ({:02}:{:02}:{:02} UTC)", d, h, m, s)
    };
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("msrun-debug.log"));
        }
    }
    paths.push(std::env::temp_dir().join("msrun.log"));
    for path in paths {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "[{}] {}", stamp, msg);
        }
    }
}

fn dbg(msg: &str) {
    if std::env::var_os("MSRUN_DEBUG").is_some() {
        eprintln!("[msrun] {}", msg);
    }
    log_line(msg);
}

fn flush_out() {
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let _ = std::io::Write::flush(&mut std::io::stderr());
}

fn print_err(path: &str, e: &ms_core::error::MsErr, src: &str) {
    if e.code == "E_RECURSION" {
        eprintln!("error [E_RECURSION]: {}", e.msg);
        return;
    }
    let loc = match e.line {
        Some(l) => format!("{}:{}", path, l),
        None => path.to_string(),
    };
    eprintln!("{}: error [{}]: {}", loc, e.code, e.msg);
    if let Some(l) = e.line {
        let lines: Vec<&str> = src.lines().collect();
        let idx = l as usize;
        if idx >= 1 && idx <= lines.len() {
            eprintln!("    {}", lines[idx - 1]);
        }
    }
    for name in e.stack.iter().rev() {
        if name.is_empty() {
            eprintln!("  in <anonymous>");
        } else {
            eprintln!("  in {}", name);
        }
    }
}

fn main() -> ExitCode {
    // Make any crash visible even when launched without a console (stderr is
    // discarded for double-clicked GUI programs on Windows).
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("msrun crashed: {}", info);
        eprintln!("{}", msg);
        log_line(&msg);
        flush_out();
        ms_gui::show_error_dialog(&msg);
    }));
    dbg(&format!(
        "process start: msrun {} ({} {}), exe={:?}, cwd={:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        std::env::current_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
    ));
    let args: Vec<String> = std::env::args().skip(1).collect();
    dbg(&format!("args: {:?}", args));
    let mut gui = false;
    let mut vm = false;
    let mut compile_out: Option<String> = None;
    let mut _unbuffered = false;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--gui" => gui = true,
            "--vm" => vm = true,
            "--compile" => {
                // msrun --compile program.ms [out.msb]
                let src_path = match args.get(i + 1) {
                    Some(p) => p.clone(),
                    None => {
                        eprintln!("usage: msrun --compile program.ms [out.msb]");
                        return ExitCode::from(2);
                    }
                };
                let out_path = match args.get(i + 2) {
                    Some(p) if !p.starts_with('-') => Some(p.clone()),
                    _ => None,
                };
                let explicit_out = out_path.is_some();
                compile_out = Some(match out_path {
                    Some(p) => p,
                    None => {
                        let mut pb = std::path::PathBuf::from(&src_path);
                        pb.set_extension("msb");
                        pb.to_string_lossy().to_string()
                    }
                });
                i += if explicit_out { 2 } else { 1 };
                positional.push(src_path);
            }
            "--help" | "-h" => {
                println!("usage: msrun program.ms [--gui] [--vm]");
                println!("       msrun --compile program.ms [out.msb]");
                println!("       msrun program.msb [--gui]   (runs compiled bytecode)");
                println!("debug log: msrun-debug.log next to this exe (and %TEMP%\\msrun.log)");
                return ExitCode::from(0);
            }
            "--version" | "-V" => {
                println!(
                    "msrun {} ({} {})",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                );
                return ExitCode::from(0);
            }
            "-u" | "--unbuffered" => {
                _unbuffered = true;
                // Mirrors `python -u interp.py script ...`: with two or more
                // positionals after -u, the first is an "interpreter script"
                // (ignored by a native binary) and the next is the program.
                let next = args.get(i + 1);
                let after = args.get(i + 2);
                if next.map(|a| !a.starts_with('-')).unwrap_or(false)
                    && after.map(|a| !a.starts_with('-')).unwrap_or(false)
                {
                    i += 1;
                }
            }
            other => {
                if !other.starts_with('-') {
                    positional.push(other.to_string());
                }
            }
        }
        i += 1;
    }
    let path = match positional.first() {
        Some(p) => p.clone(),
        None => {
            eprintln!("usage: msrun program.ms [--gui]");
            return ExitCode::from(2);
        }
    };
    // Compile mode: parse + compile to bytecode and write a .msb file.
    if let Some(out_path) = compile_out {
        let src = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("msrun: cannot read {}: {}", path, e);
                eprintln!("{}", msg);
                return ExitCode::from(2);
            }
        };
        match ms_core::vm::compile_source(&src) {
            Ok(bytes) => {
                if let Err(e) = std::fs::write(&out_path, &bytes) {
                    eprintln!("msrun: cannot write {}: {}", out_path, e);
                    return ExitCode::from(2);
                }
                println!("compiled {} -> {} ({} bytes)", path, out_path, bytes.len());
                return ExitCode::from(0);
            }
            Err(e) => {
                eprintln!("compile error: {}", e);
                return ExitCode::from(1);
            }
        }
    }

    // Bytecode files (.msb or MSBC magic) run directly on the VM.
    let is_msb = path.ends_with(".msb");
    if is_msb {
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("msrun: cannot read {}: {}", path, e);
                eprintln!("{}", msg);
                log_line(&msg);
                flush_out();
                return ExitCode::from(2);
            }
        };
        dbg(&format!("read bytecode {}: {} bytes", path, bytes.len()));
        let prog = match ms_core::bc::BcProgram::from_bytes(&bytes) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("msrun: {}: {}", path, e);
                return ExitCode::from(2);
            }
        };
        dbg("bytecode loaded");
        let result = if gui {
            run_bytecode_program(prog, &path, &positional[1..], true)
        } else {
            let extra2 = positional[1..].to_vec();
            let path2 = path.clone();
            let handle = std::thread::Builder::new()
                .stack_size(256 * 1024 * 1024)
                .spawn(move || match ms_core::bc::BcProgram::from_bytes(&bytes) {
                    Ok(p) => run_bytecode_program(p, &path2, &extra2, false),
                    Err(e) => Err(ms_core::error::MsErr::new("E_INTERNAL", e)),
                });
            match handle {
                Ok(h) => match h.join() {
                    Ok(r) => r,
                    Err(_) => {
                        log_line("worker thread panicked");
                        Err(ms_core::error::MsErr::new(
                            "E_RECURSION",
                            "maximum recursion depth exceeded",
                        ))
                    }
                },
                Err(_) => run_bytecode_program(prog, &path, &positional[1..], false),
            }
        };
        return match result {
            Ok(()) => {
                dbg("run completed ok");
                flush_out();
                ExitCode::from(0)
            }
            Err(e) => {
                print_err(&path, &e, "");
                log_line(&format!("run failed: {} {}", e.code, e.msg));
                flush_out();
                ExitCode::from(1)
            }
        };
    }
    let src = match std::fs::read_to_string(&path) {
        Ok(s) => {
            dbg(&format!("read {}: {} bytes", path, s.len()));
            s
        }
        Err(e) => {
            let msg = format!("msrun: cannot read {}: {}", path, e);
            eprintln!("{}", msg);
            log_line(&msg);
            flush_out();
            return ExitCode::from(2);
        }
    };
    // GUI mode is enabled only by the explicit --gui flag (the previously
    // working behaviour); a script that `import gui` without --gui fails
    // with a clear E_GUI error instead of silently opening a window.
    let gui = gui;
    dbg(&format!("gui mode: {}", gui));

    // Run the interpreter on a worker thread with a large stack so deep
    // recursion hits the interpreter's MAX_DEPTH limit (a clean E_RECURSION
    // error) instead of overflowing the native stack.
    let result = if gui {
        run_program(&src, &path, &positional[1..], gui, vm)
    } else {
        let src2 = src.clone();
        let path2 = path.clone();
        let extra2 = positional[1..].to_vec();
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || run_program(&src2, &path2, &extra2, false, vm));
        match handle {
            Ok(h) => match h.join() {
                Ok(r) => r,
                Err(_) => {
                    log_line("worker thread panicked");
                    Err(ms_core::error::MsErr::new(
                        "E_RECURSION",
                        "maximum recursion depth exceeded",
                    ))
                }
            },
            Err(_) => run_program(&src, &path, &positional[1..], gui, vm),
        }
    };

    match result {
        Ok(()) => {
            dbg("run completed ok");
            flush_out();
            ExitCode::from(0)
        }
        Err(e) => {
            print_err(&path, &e, &src);
            log_line(&format!("run failed: {} {}", e.code, e.msg));
            flush_out();
            ExitCode::from(1)
        }
    }
}

fn run_program(src: &str, script: &str, extra: &[String], gui: bool, vm: bool) -> Result<(), ms_core::error::MsErr> {
    let interp: Rc<std::cell::RefCell<Interp>> = Interp::new();
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut argv = vec![exe, script.to_string()];
    argv.extend_from_slice(extra);
    if gui {
        ms_gui::install(&mut interp.borrow_mut(), argv);
    } else {
        ms_gui::install_bridge(&mut interp.borrow_mut(), argv);
    }
    let r = if vm {
        ms_core::vm::run_vm(&mut interp.borrow_mut(), src)
    } else {
        interp.borrow_mut().run(src)
    };
    drop(interp);
    r
}

fn run_bytecode_program(
    prog: ms_core::bc::BcProgram,
    script: &str,
    extra: &[String],
    gui: bool,
) -> Result<(), ms_core::error::MsErr> {
    let interp: Rc<std::cell::RefCell<Interp>> = Interp::new();
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut argv = vec![exe, script.to_string()];
    argv.extend_from_slice(extra);
    if gui {
        ms_gui::install(&mut interp.borrow_mut(), argv);
    } else {
        ms_gui::install_bridge(&mut interp.borrow_mut(), argv);
    }
    let r = ms_core::vm::run_bytecode(&mut interp.borrow_mut(), prog);
    drop(interp);
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn sanity() {
        assert_eq!(1 + 1, 2);
    }
}
