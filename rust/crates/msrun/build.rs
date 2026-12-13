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

    // rfd's common-controls-v6 feature only enables the TaskDialog API
    // declarations; without a manifest the Windows loader binds comctl32
    // 5.82, which has no TaskDialogIndirect export, so the process dies
    // with STATUS_ENTRYPOINT_NOT_FOUND before main() runs. Embed a manifest
    // requesting common-controls v6 so the import binds to the WinSxS v6 DLL.
    println!("cargo:rerun-if-changed=msrun.manifest");
    if std::env::var("TARGET")
        .map(|t| t.ends_with("windows-msvc"))
        .unwrap_or(false)
    {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("msrun.manifest");
        if let Ok(abs) = manifest.canonicalize() {
            println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
            println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", abs.display());
        }
    }
}
