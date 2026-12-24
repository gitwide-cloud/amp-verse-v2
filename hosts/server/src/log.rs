use crate::runtime::Shared;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use time::OffsetDateTime;
pub fn write(state: &Shared, text: &str) {
    if state.console {
        println!("{text}");
    }
    let _ = append(&state.profile.join("logs"), text, OffsetDateTime::now_utc());
}
#[cfg(feature = "lite")]
pub fn warning(root: &Path, line: &str) {
    let _ = append(root, &format!("WARN {line}"), OffsetDateTime::now_utc());
}
fn append(root: &Path, text: &str, now: OffsetDateTime) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let path = root.join("server.log");
    if let Ok(modified) = fs::metadata(&path).and_then(|m| m.modified()) {
        let day = OffsetDateTime::from(modified).date();
        if day < now.date() {
            let archive = root.join(format!("server.{day}.log"));
            if !archive.exists() {
                fs::rename(&path, archive)?;
            }
        }
    }
    let earliest = (now - time::Duration::days(6)).date().to_string();
    for entry in fs::read_dir(root)?.flatten() {
        let name = entry.file_name();
        if let Some(date) = name
            .to_str()
            .and_then(|name| name.strip_prefix("server."))
            .and_then(|name| name.strip_suffix(".log"))
            && date.len() == 10
            && date.bytes().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
            && date < earliest.as_str()
            && entry.file_type()?.is_file()
        {
            fs::remove_file(entry.path())?;
        }
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{now}  {text}")
}
#[test]
fn cleanup_keeps_unrelated_logs() {
    let root = std::env::temp_dir().join(format!(
        "amp-log-{}-{}",
        std::process::id(),
        OffsetDateTime::now_utc().unix_timestamp_nanos()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("server.2000-01-01.log"), b"old").unwrap();
    fs::write(root.join("server.custom.log"), b"keep").unwrap();
    append(&root, "start", OffsetDateTime::now_utc()).unwrap();
    assert!(!root.join("server.2000-01-01.log").exists());
    assert!(root.join("server.custom.log").exists());
    assert!(
        fs::read_to_string(root.join("server.log"))
            .unwrap()
            .contains("start")
    );
    fs::remove_dir_all(root).unwrap();
}
