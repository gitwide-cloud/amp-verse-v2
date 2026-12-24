#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    amp_standalone::run("lab", amp_addon_lab::engines())
}
