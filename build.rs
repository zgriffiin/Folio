//! Puts the icon and the version information into folio.exe, so Windows shows the Folio icon
//! and the name "Folio" in the taskbar, Explorer, and Task Manager.

fn main() {
    println!("cargo:rerun-if-changed=assets/folio.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/folio.ico")
            .set_language(0x0409) // English (United States)
            .set("FileDescription", "Folio")
            .set("ProductName", "Folio")
            .set("InternalName", "folio")
            .set("OriginalFilename", "folio.exe");
        if let Err(error) = resource.compile() {
            panic!("Could not add the icon and version information to folio.exe: {error}");
        }
        // Windows loads WinHTTP only at the first update check, not at every start (#33).
        // `update::net` loads it from System32 before that first call.
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winhttp.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
}
