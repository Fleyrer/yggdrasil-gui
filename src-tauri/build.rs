fn main() {
    // Windows: Wintun needs administrator rights, so the app asks for them once at launch (UAC)
    let win = tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows-app-manifest.xml"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(win)).expect("tauri build");
}
