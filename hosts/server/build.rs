fn main() {
    #[cfg(windows)]
    {
        const ICON: &str = "../../hosts/desktop/icons/icon.ico";
        println!("cargo:rerun-if-changed={ICON}");
        tauri_winres::WindowsResource::new()
            .set_icon(ICON)
            .compile()
            .expect("embed the AMP Verse icon");
    }
}
