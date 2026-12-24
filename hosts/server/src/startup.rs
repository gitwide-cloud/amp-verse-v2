use std::io;
pub fn configure(change: Option<bool>) -> io::Result<bool> {
    if std::env::var_os("AMP_TEST_PROFILE").is_some() {
        return if change.is_none() {
            Ok(false)
        } else {
            Err(io::Error::other("Startup disabled in test profiles"))
        };
    }
    startup(change)
}
#[cfg(windows)]
fn startup(change: Option<bool>) -> io::Result<bool> {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE},
    };
    const PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "AMP Verse Server";
    let hive = RegKey::predef(HKEY_CURRENT_USER);
    let expected = format!("\"{}\" --background", std::env::current_exe()?.display());
    if let Some(on) = change {
        let (key, _) = hive.create_subkey_with_flags(PATH, KEY_READ | KEY_WRITE)?;
        if on {
            key.set_value(NAME, &expected)?;
        } else if let Err(e) = key.delete_value(NAME)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
    }
    Ok(hive
        .open_subkey(PATH)
        .and_then(|k| k.get_value::<String, _>(NAME))
        .is_ok_and(|s| s.eq_ignore_ascii_case(&expected)))
}
#[cfg(not(windows))]
fn startup(change: Option<bool>) -> io::Result<bool> {
    use std::{fs, path::PathBuf};
    let home = PathBuf::from(
        std::env::var_os("HOME").ok_or_else(|| io::Error::other("Home unavailable"))?,
    );
    let exe = std::env::current_exe()?;
    let path = exe
        .to_str()
        .ok_or_else(|| io::Error::other("Invalid executable path"))?;
    if path.contains(['\n', '\r', '"', '\\', '$', '\x60']) {
        return Err(io::Error::other("Invalid executable path"));
    }
    let (file, body) = if cfg!(target_os = "macos") {
        let path = path
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        (
            home.join("Library/LaunchAgents/cloud.gitwide.ampverse.server.plist"),
            format!(
                "<plist version=\"1.0\"><dict><key>Label</key><string>cloud.gitwide.ampverse.server</string><key>ProgramArguments</key><array><string>{path}</string><string>--background</string></array><key>RunAtLoad</key><true/></dict></plist>"
            ),
        )
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let path = path.replace('%', "%%");
        (
            config.join("autostart/amp-verse-server.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=AMP Verse server\nExec=\"{path}\" --background\n"
            ),
        )
    };
    match change {
        Some(true) => {
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(&file, body)?
        }
        Some(false) if file.exists() => fs::remove_file(&file)?,
        _ => {}
    }
    Ok(file.is_file())
}
