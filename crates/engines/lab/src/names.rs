use super::*;

#[derive(Deserialize, Serialize, TS, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum RecordingSource {
    Mic,
    Render,
    Song,
    Stems,
}

#[derive(Serialize, TS)]
pub struct RecordingInfo {
    pub recording: String,
    pub name: String,
    pub frames: u32,
    pub source: RecordingSource,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    #[ts(optional)]
    pub recording: Option<String>,
    #[ts(optional)]
    pub project: Option<String>,
    pub name: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Label {
    pub name: String,
    pub source: RecordingSource,
}

fn valid(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 160 && !name.contains(char::is_control)
}

pub(super) fn song(row: &Value) -> Label {
    let clean = |v: &Value| {
        v.as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(75)
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let title = [
        clean(&row["tags"]["title"]),
        clean(&row["title"]),
        clean(&row["name"]),
    ]
    .into_iter()
    .find(|s| !s.is_empty() && !s.contains(['/', '\\']))
    .unwrap_or_else(|| "Imported song".into());
    let artist = clean(&row["tags"]["artist"]);
    Label {
        name: if artist.is_empty() {
            title
        } else {
            format!("{title} – {artist}")
        },
        source: RecordingSource::Song,
    }
}

pub(super) fn mic() -> Label {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Label {
        name: format!(
            "Microphone {:02}:{:02}:{:02} UTC",
            seconds / 3600 % 24,
            seconds / 60 % 60,
            seconds % 60
        ),
        source: RecordingSource::Mic,
    }
}

fn read(path: &Path) -> Option<Label> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 4096) {
        return None;
    }
    let label: Label = serde_json::from_reader(fs::File::open(path).ok()?).ok()?;
    valid(&label.name).then_some(label)
}

pub(super) fn write(dir: &Path, id: &str, label: Label, replace: bool) -> Result<(), ApiError> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    serde_json::to_writer(&mut tmp, &label).map_err(|_| failed())?;
    tmp.as_file().sync_all().map_err(|_| failed())?;
    let path = dir.join(format!("{id}.json"));
    if replace {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|_| failed())?;
    Ok(())
}

pub(super) fn info(dir: &Path, recording: String) -> Option<RecordingInfo> {
    let frames = editor::reader(dir, &recording).ok()?.duration();
    let label = read(&dir.join(format!("{recording}.json"))).unwrap_or_else(|| Label {
        name: format!("Recording {}", &recording[..8]),
        source: RecordingSource::Mic,
    });
    Some(RecordingInfo {
        recording,
        name: label.name,
        frames,
        source: label.source,
    })
}

pub(super) fn rename(dir: &Path, req: Rename) -> Result<Value, ApiError> {
    let name = req.name.trim().to_owned();
    if !valid(&name) {
        return Err(bad());
    }
    match (req.recording, req.project) {
        (Some(id), None) => {
            editor::reader(dir, &id)?;
            // A/B trials share the directory and suffix. Only replace our own labels.
            let label = read(&dir.join(format!("{id}.json")));
            let replace = label.is_some();
            let source = label.map_or(RecordingSource::Mic, |l| l.source);
            write(dir, &id, Label { name, source }, replace)?;
        }
        (None, Some(id)) => editor::rename_project(dir, id, name)?,
        _ => return Err(bad()),
    }
    Ok(Value::Null)
}
