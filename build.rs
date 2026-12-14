//! Embeds the app icon into the Windows .exe so Explorer and the taskbar show it.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/dogit.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon/dogit.ico");
        res.compile().expect("embedding the Windows icon failed");
    }
}
