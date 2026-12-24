use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct History {
    lines: VecDeque<Value>,
    sent: VecDeque<Instant>,
}

// Never interpolate arbitrary child text. Even a short, innocuous-looking
// string can be a credential. Only recognized status messages may pass.
fn sanitize(bytes: &[u8]) -> &'static str {
    let mut plain = Vec::new();
    let mut iter = bytes.iter().copied();
    while let Some(c) = iter.next() {
        if c == 27 && iter.next() == Some(b'[') {
            for code in iter.by_ref() {
                if (0x40..=0x7e).contains(&code) {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    match plain.strip_suffix(b"\r").unwrap_or(&plain) {
        b"Starting add-on" => "Starting add-on",
        b"Ready" => "Ready",
        b"Stopping add-on" => "Stopping add-on",
        b"Startup failed" => "Startup failed",
        _ => "[redacted]",
    }
}

impl Core {
    pub fn addon_output(&self, id: &EngineId, limit: usize) -> Vec<Value> {
        let map = self.0.output.lock().unwrap();
        let Some(history) = map.get(id) else {
            return vec![];
        };
        history
            .lines
            .iter()
            .skip(history.lines.len().saturating_sub(limit))
            .cloned()
            .collect()
    }

    /// Called on the blocking pool, once per bounded read from stderr.
    pub fn record_output(&self, id: &EngineId, lines: Vec<Vec<u8>>) {
        let mut batch = Vec::new();
        {
            let mut map = self.0.output.lock().unwrap();
            let history = map.entry(id.clone()).or_default();
            for bytes in lines {
                let line = json!({"t":unix_ms(),"text":sanitize(&bytes)});
                if history.lines.len() == 500 {
                    history.lines.pop_front();
                }
                history.lines.push_back(line.clone());
                history
                    .sent
                    .retain(|when| when.elapsed() < Duration::from_secs(1));
                if history.sent.len() < 10 {
                    history.sent.push_back(Instant::now());
                    self.announce(
                        &"addons".parse().unwrap(),
                        "addons.output",
                        json!({"id":id,"line":line}),
                    );
                }
                let _ = writeln!(batch, "{line}");
            }
        }
        // Diagnostics are best effort. A full disk must not break the protocol.
        let _ = self.append_output(id, &batch);
    }

    fn append_output(&self, id: &EngineId, batch: &[u8]) -> io::Result<()> {
        let folder = self.0.profile.join("logs/addons");
        fs::create_dir_all(&folder)?;
        let file = folder.join(format!("{}.log", id.as_str()));
        if fs::symlink_metadata(&folder)?.file_type().is_symlink() || file.is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if file
            .metadata()
            .is_ok_and(|m| m.len() + batch.len() as u64 > 1_000_000)
        {
            let previous = file.with_extension("log.1");
            if previous.exists() {
                fs::rename(&previous, file.with_extension("log.2"))?;
            }
            fs::rename(&file, previous)?;
        }
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)?
            .write_all(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_redacted() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Core::new(tmp.path().to_owned()).unwrap();
        let id = "lab".parse().unwrap();
        core.record_output(&id, vec![b"untrusted".to_vec(); 501]);
        assert_eq!(core.addon_output(&id, 501).len(), 500);
        assert_eq!(core.0.output.lock().unwrap()[&id].sent.len(), 10);
        let path = tmp.path().join("logs/addons/lab.log");
        assert!(!fs::read_to_string(&path).unwrap().contains("untrusted"));
        for _ in 0..3 {
            fs::File::create(&path).unwrap().set_len(1_000_000).unwrap();
            core.record_output(&id, vec![b"\x1b[32mReady\x1b[0m\r".to_vec()]);
        }
        assert_eq!(core.addon_output(&id, 1)[0]["text"], "Ready");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 3);
    }
}
