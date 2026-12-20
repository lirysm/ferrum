// Intègre l'icône et les informations de version dans ferrum.exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/ferrum.ico");
    println!("cargo:rerun-if-changed=ui");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/ferrum.ico")
            .set("ProductName", "Ferrum")
            .set("FileDescription", "Ferrum — navigateur web léger")
            .set("LegalCopyright", "Licence MIT");
        res.compile().expect("ressources Windows");
    }
}
