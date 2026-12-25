#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    #[cfg(windows)]
    amp_lab::m4b::initialize_media();
    amp_standalone::run("lab", amp_addon_lab::engines())
}
