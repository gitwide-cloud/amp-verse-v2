#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    amp_standalone::run("remote", amp_addon_remote::engines())
}
