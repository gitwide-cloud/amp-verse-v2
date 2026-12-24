#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    amp_standalone::run("cast", amp_addon_cast::engines())
}
