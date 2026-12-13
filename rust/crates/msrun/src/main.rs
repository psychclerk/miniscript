use ms_core::interp::Interp;
use std::process::ExitCode;
use std::rc::Rc;

/// Append a line to %TEMP%\\msrun.log.  Diagnostics survive even when the
/// process is launched without a console or dies before printing anything.
fn log_line(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("msrun.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{}] {}", ts, msg);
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

/// True if the program imports the `gui` module. The Python interpreter
/// always provides `gui`, so the native binary matches that behavior by
/// enabling GUI mode automatically; scripts that never import `gui` keep
/// running on the big-stack worker thread.
fn wants_gui(src: &str) -> bool {
    src.lines().any(|l| {
        let rest = match l.trim_start().strip_prefix("import ") {
            Some(r) => r,
            None => return false,
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        name == "gui"
    })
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
    dbg("process start");
    let args: Vec<String> = std::env::args().skip(1).collect();
    dbg(&format!("args: {:?}", args));
    let mut gui = false;
    let mut _unbuffered = false;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--gui" => gui = true,
            "--help" | "-h" => {
                println!("usage: msrun program.ms [--gui] (gui auto-enabled for `import gui`)");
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
    let gui = gui || wants_gui(&src);
    dbg(&format!("gui mode: {}", gui));

    // Run the interpreter on a worker thread with a large stack so deep
    // recursion hits the interpreter's MAX_DEPTH limit (a clean E_RECURSION
    // error) instead of overflowing the native stack.
    let result = if gui {
        run_program(&src, &path, &positional[1..], gui)
    } else {
        let src2 = src.clone();
        let path2 = path.clone();
        let extra2 = positional[1..].to_vec();
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || run_program(&src2, &path2, &extra2, false));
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
            Err(_) => run_program(&src, &path, &positional[1..], gui),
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

fn run_program(src: &str, script: &str, extra: &[String], gui: bool) -> Result<(), ms_core::error::MsErr> {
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
    let r = interp.borrow_mut().run(src);
    drop(interp);
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn gui_import_detection() {
        assert!(super::wants_gui("import gui\nx = 1"));
        assert!(super::wants_gui("  import gui; gui.frame()"));
        assert!(super::wants_gui("import gui as g"));
        assert!(!super::wants_gui("import math\n// import gui"));
        assert!(!super::wants_gui("import gui2"));
        assert!(!super::wants_gui("x = \"import gui\""));
    }
}
