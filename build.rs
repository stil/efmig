//! Embeds the icon and version information into the Windows executable.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let result = winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .compile();
    if let Err(err) = result {
        // Cross-compiling without a resource compiler still gives a working executable.
        println!("cargo::warning=The executable will have no icon: {err}");
    }
}
