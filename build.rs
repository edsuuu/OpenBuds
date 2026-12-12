//! The exe's icon and version (Explorer, shortcuts, Installed apps).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "OpenBuds")
            .set("FileDescription", "OpenBuds")
            .compile()
            .expect("icon");
    }
}
