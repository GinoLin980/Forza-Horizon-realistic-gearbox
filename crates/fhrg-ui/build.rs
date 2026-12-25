fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    // GPUI takes the icon of the window from resource 1. The manifest is its
    // own. For other systems than Windows this does nothing.
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("cannot compile the icon");
    // This program can run as administrator. Load the libraries of Windows from
    // Windows only, not from the folder of the program.
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
