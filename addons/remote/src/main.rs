#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux_vault;

fn main() -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    linux_vault::prepare()?;
    amp_standalone::run("remote", amp_addon_remote::engines())
}
