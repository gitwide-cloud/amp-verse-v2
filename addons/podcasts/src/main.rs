#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    #[cfg(windows)]
    init_network()?;
    amp_standalone::run("podcasts", amp_addon_podcasts::engines())
}

// The add-on host clears the environment. Windows needs SystemRoot to resolve
// registered network providers. Ask Windows directly, as Lab does for AAC.
#[cfg(windows)]
fn init_network() -> std::io::Result<()> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut path = [0u16; 32768];
    // SAFETY: the writable buffer has exactly the supplied capacity in UTF-16 units.
    let n = unsafe { GetWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if n == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if n >= path.len() {
        return Err(std::io::Error::other("Windows directory is too long."));
    }
    let root = std::ffi::OsString::from_wide(&path[..n]);
    // SAFETY: Windows permits environment changes. Startup precedes worker threads.
    unsafe { std::env::set_var("SystemRoot", root) };
    Ok(())
}

#[cfg(all(windows, test))]
#[test]
fn clean_process_restores_only_the_windows_directory() {
    if std::env::var_os("AMP_NETWORK_TEST").is_some() {
        assert!(std::env::var_os("SystemRoot").is_none());
        init_network().unwrap();
        let root = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(root.join("System32").is_dir());
        assert!(std::env::var_os("PATH").is_none());
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .env("AMP_NETWORK_TEST", "1")
        .args([
            "--exact",
            "clean_process_restores_only_the_windows_directory",
        ])
        .status()
        .unwrap();
    assert!(status.success());
}
