fn main() {
    // GUI scripts run the interpreter on the main thread (the winit event
    // loop requires it), so give the main thread the same large stack the
    // headless worker uses; otherwise deep recursion crashes with a bare
    // stack overflow instead of a clean E_RECURSION error.
    #[cfg(all(target_os = "windows", target_env = "msvc"))]
    {
        println!("cargo:rustc-link-arg-bins=/STACK:268435456");
    }
    #[cfg(all(target_os = "windows", not(target_env = "msvc")))]
    {
        println!("cargo:rustc-link-arg-bins=-Wl,--stack,268435456");
    }
}
