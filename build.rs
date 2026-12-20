//! Windows: puts the icon and the file details (name, version) into the .exe files, for the
//! Explorer, the taskbar and the installer. Nothing to do on the other systems.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon/regbee.ico");
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon/regbee.ico").set("ProductName", "Regbee").set("FileDescription", "Regbee").set("LegalCopyright", "GPL-3.0-or-later");
    res.compile().expect("Windows resources (icon, version)");
}
