#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    amp_standalone::run("bookshelf", amp_addon_bookshelf::engines())
}
