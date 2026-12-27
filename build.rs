//! Bettet Icon und Versionsinfos in die Windows-EXE ein
//! (sichtbar im Explorer, in der Taskleiste und unter Eigenschaften → Details).

fn main() {
    println!("cargo:rerun-if-changed=assets/ferrotasks.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/ferrotasks.ico")
        .set("ProductName", "FerroTasks")
        .set("FileDescription", "FerroTasks")
        .set("InternalName", "FerroTasks")
        .set("OriginalFilename", "FerroTasks.exe")
        .set("LegalCopyright", "MIT License");
    if let Err(e) = res.compile() {
        // Ohne Resource-Compiler trotzdem bauen – nur eben ohne EXE-Icon.
        println!("cargo:warning=Icon konnte nicht eingebettet werden: {e}");
    }
}
