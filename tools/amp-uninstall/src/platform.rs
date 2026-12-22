use super::*;
pub struct Native;
fn checked(c: &mut Command) -> io::Result<()> {
    let output = c.output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}
#[cfg(windows)]
fn powershell() -> Command {
    let mut cmd = Command::new(
        PathBuf::from(env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    cmd.args(["-NoProfile", "-NonInteractive", "-Command"]);
    cmd
}
fn ask(profile: &Path, server: bool) -> io::Result<()> {
    use std::net::{Ipv4Addr, TcpStream};
    let file = profile.join("uninstall-session");
    if !check(&file)? {
        return Ok(());
    }
    let token = fs::read_to_string(file)?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(unsafe_path(profile));
    }
    let port = if server { 18790 } else { 18791 };
    if let Ok(mut s) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)) {
        write!(
            s,
            "POST /_amp/shutdown HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
    }
    Ok(())
}
impl System for Native {
    fn stop(&self, exe: &Path, profile: &Path, server: bool) -> io::Result<()> {
        ask(profile, server)?;
        #[cfg(windows)]
        {
            checked(powershell().env("AMP_TARGET",exe).env("AMP_ADDONS",profile.join("addons")).arg(r#"
 $ErrorActionPreference='Stop'
 function Active { Get-Process | Where-Object { $_.Path -and ($_.Path -eq $env:AMP_TARGET -or $_.Path.StartsWith($env:AMP_ADDONS+'\', [StringComparison]::OrdinalIgnoreCase)) } }
 $end=[DateTime]::UtcNow.AddSeconds(10)
 while ((Active) -and [DateTime]::UtcNow -lt $end) { Start-Sleep -Milliseconds 200 }
 Active | Stop-Process -Force
 if (Active) { throw 'AMP Verse is still running' }
 "#))
        }
        #[cfg(unix)]
        {
            let active = || -> io::Result<Vec<String>> {
                let mut pids = vec![];
                for entry in fs::read_dir("/proc")? {
                    let e = entry?;
                    if let Ok(path) = fs::read_link(e.path().join("exe"))
                        && (path == exe || path.starts_with(profile.join("addons")))
                    {
                        pids.push(e.file_name().to_string_lossy().into_owned())
                    }
                }
                Ok(pids)
            };
            for _ in 0..50 {
                if active()?.is_empty() {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            for pid in active()? {
                checked(Command::new("/bin/kill").args(["-KILL", &pid]))?
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            if active()?.is_empty() {
                Ok(())
            } else {
                Err(io::Error::other("AMP Verse is still running"))
            }
        }
    }
    fn startup(&self, server: bool) -> io::Result<()> {
        #[cfg(windows)]
        {
            checked(powershell().env("AMP_NAME",if server{"AMP Verse v2 Server"}else{"AMP Verse v2"}).arg(r#"
 $ErrorActionPreference='Stop'
 $key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
 if (Get-ItemProperty -LiteralPath $key -Name $env:AMP_NAME -ErrorAction SilentlyContinue) { Remove-ItemProperty -LiteralPath $key -Name $env:AMP_NAME }
 Get-ScheduledTask -TaskPath '\AMP Verse\' -ErrorAction SilentlyContinue | Where-Object TaskName -eq $env:AMP_NAME | Unregister-ScheduledTask -Confirm:$false
 exit 0"#))
        }
        #[cfg(unix)]
        {
            let root = dirs::config_dir().ok_or_else(|| io::Error::other("No config directory"))?;
            let unit = if server {
                "amp-verse-v2-server"
            } else {
                "amp-verse-v2"
            };
            let file = root.join(format!("autostart/{unit}.desktop"));
            if check(&file)? {
                fs::remove_file(file)?
            }
            let name = format!("{unit}.service");
            let file = root.join("systemd/user").join(&name);
            if check(&file)? {
                checked(Command::new("systemctl").args(["--user", "disable", "--now", &name]))?;
                fs::remove_file(file)?;
                checked(Command::new("systemctl").args(["--user", "daemon-reload"]))?
            }
            Ok(())
        }
    }
    fn firewall(&self) -> io::Result<()> {
        #[cfg(windows)]
 checked(powershell().arg(r#"
 $ErrorActionPreference='Stop'
 $action={Get-NetFirewallRule -Group 'AMP Verse' -ErrorAction SilentlyContinue | Where-Object Name -like 'AMPVerse-v2-Server-*'}
 if (& $action) {
 $code="& { $action } | Remove-NetFirewallRule -ErrorAction Stop"
 $encoded=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
 $p=Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -Wait -PassThru -ArgumentList "-NoProfile -EncodedCommand $encoded"
 if ($p.ExitCode -ne 0) {exit 1}
 }
 exit 0"#)).map_err(|_|io::Error::other("Firewall rules left: run the uninstaller as administrator to remove them."))?;
        Ok(())
    }
    fn secret(&self, name: &str) -> io::Result<()> {
        match keyring::Entry::new(secrets::SERVICE, name).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }
    fn delete(&self, p: &Path) -> io::Result<()> {
        check(p)?;
        inspect(p)?;
        fs::remove_dir_all(p)
    }
    fn program(&self, dir: &Path, server: bool, _remove: bool) -> io::Result<()> {
        if !server {
            Command::new(dir.join("uninstall.exe"))
                .arg("/S")
                .env("AMP_ALREADY_CLEANED", "1")
                .spawn()?;
            return Ok(());
        }
        let exe = env::current_exe()?;
        fs::remove_file(
            dir.join("amp-server")
                .with_extension(env::consts::EXE_EXTENSION),
        )?;
        #[cfg(windows)]
 powershell().current_dir(env::temp_dir()).env("AMP_SELF",exe).env("AMP_DIR",dir).arg("Start-Sleep -Seconds 3; Remove-Item -LiteralPath $env:AMP_SELF; [IO.Directory]::Delete($env:AMP_DIR)").spawn()?;
        #[cfg(unix)]
        {
            fs::remove_file(exe)?;
            fs::remove_dir(dir)?
        }
        Ok(())
    }
}
