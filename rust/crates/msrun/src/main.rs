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
    let mut path: Option<String> = None;
    for a in &args {
        match a.as_str() {
            "--gui" => gui = true,
            "--help" | "-h" => {
                println!("usage: msrun program.ms [--gui]");
                return ExitCode::from(0);
            }
            other => {
                if path.is_none() && !other.starts_with('-') {
                    path = Some(other.to_string());
                }
            }
        }
    }
    let path = match path {
        Some(p) => p,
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
        run_program(&src, gui)
    } else {
        let src2 = src.clone();
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || run_program(&src2, false));
        match handle {
            Ok(h) => h.join().unwrap_or(Err(ms_core::error::MsErr::new(
                "E_RECURSION",
                "maximum recursion depth exceeded",
            ))),
            Err(_) => run_program(&src, gui),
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

fn run_program(src: &str, gui: bool) -> Result<(), ms_core::error::MsErr> {
    let interp: Rc<std::cell::RefCell<Interp>> = Interp::new();
    if gui {
        ms_gui::install(&mut interp.borrow_mut());
    }
    let r = interp.borrow_mut().run(src);
    drop(interp);
    r
}
