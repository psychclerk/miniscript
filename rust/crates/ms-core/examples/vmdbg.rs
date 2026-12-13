fn main() {
    let src = std::env::args().nth(1).unwrap();
    let ast = ms_core::parser::parse(&src).unwrap();
    let prog = ms_core::compile::compile(&ast).unwrap();
    for (fi, f) in prog.funcs.iter().enumerate() {
        println!("== proto {} name={:?} params={:?}", fi, f.name, f.params);
        for (i, instr) in f.code.iter().enumerate() {
            println!("  {:4} {:?}", i, instr);
        }
        println!("  consts: {:?}", f.consts.iter().map(|c| c.display()).collect::<Vec<_>>());
    }
    let interp = ms_core::Interp::new();
    let r = ms_core::vm::run_bytecode(&mut interp.borrow_mut(), prog);
    match r {
        Ok(()) => println!("[ok]"),
        Err(e) => println!("[err] {}: {} line={:?}", e.code, e.msg, e.line),
    }
}
