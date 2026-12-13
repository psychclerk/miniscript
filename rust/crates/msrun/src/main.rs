use ms_core::interp::Interp;
use std::process::ExitCode;
use std::rc::Rc;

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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut gui = false;
    let mut _unbuffered = false;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--gui" => gui = true,
            "--help" | "-h" => {
                println!("usage: msrun program.ms [--gui]");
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
        Ok(s) => s,
        Err(e) => {
            eprintln!("msrun: cannot read {}: {}", path, e);
            return ExitCode::from(2);
        }
    };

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
            Ok(h) => h.join().unwrap_or(Err(ms_core::error::MsErr::new(
                "E_RECURSION",
                "maximum recursion depth exceeded",
            ))),
            Err(_) => run_program(&src, &path, &positional[1..], gui),
        }
    };

    match result {
        Ok(()) => ExitCode::from(0),
        Err(e) => {
            print_err(&path, &e, &src);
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
