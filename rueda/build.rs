//! Icono, datos de versión y manifiesto (rutas largas) del ejecutable.
fn main() {
    println!("cargo:rerun-if-changed=../src-tauri/windows-app-manifest.xml");
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    let mut r = tauri_winres::WindowsResource::new();
    r.set_icon("../src-tauri/icons/icon.ico")
        .set("ProductName", "MXP Rueda")
        .set("FileDescription", "MXP Rueda")
        .set("CompanyName", "MXP Productions")
        .set_manifest(include_str!("../src-tauri/windows-app-manifest.xml"));
    r.compile().expect("no se pudo compilar el icono");
}
