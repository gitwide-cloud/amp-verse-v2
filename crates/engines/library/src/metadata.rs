use amp_library_data::{Preparation, genres, preparation, resolve, storage};
use serde_json::{Value, json};
use std::path::Path;

const TAGS: &[(&str, &str, &str)] = &[
    ("title", "title", "TrackTitle"),
    ("artist", "artist", "TrackArtist"),
    ("album", "album", "AlbumTitle"),
    ("year", "year", "RecordingDate"),
    ("track", "track_number", "TrackNumber"),
    ("genre", "genre", "Genre"),
    ("rating", "rating", ""),
];

fn edit(
    root: &Path,
    relative: &Path,
    apply: impl FnOnce(&mut Preparation) -> Result<(), String>,
) -> Result<(), String> {
    let audio = resolve(root, relative).map_err(|_| "Song unavailable.")?;
    storage::register(root);
    let (mut p, revision) =
        preparation::load_with_revision(&audio).map_err(|_| "Cannot read preparation.")?;
    apply(&mut p)?;
    p.schema_version = Some(1);
    p.validate().map_err(|_| "Invalid preparation fields.")?;
    preparation::save_if_unchanged(root, relative, &p, revision.as_deref())
        .map_err(|_| "Cannot save changes. Reload the song and retry.".into())
}

pub(crate) fn set_tags(root: &Path, relative: &Path, tags: Value) -> Result<(), String> {
    edit(root, relative, |p| apply_tags(p, &tags))
}

pub(super) fn apply_tags(p: &mut Preparation, tags: &Value) -> Result<(), String> {
    let tags = tags.as_object().ok_or("Expected a tag object.")?;
    for (name, value) in tags {
        let &(_, field, _) = TAGS
            .iter()
            .find(|(key, _, _)| *key == name.as_str())
            .ok_or("Unknown tag.")?;
        if value.is_null() {
            p.extensions.remove(field);
        } else if (field == "rating" && value.as_u64().is_some_and(|n| n <= 5))
            || (field != "rating" && value.as_str().is_some_and(|s| s.len() <= 4096))
        {
            p.extensions.insert(field.into(), value.clone());
        } else {
            return Err("Invalid tag value.".into());
        }
    }
    Ok(())
}

pub(crate) fn add_cue(root: &Path, relative: &Path, value: Value) -> Result<(), String> {
    let mut cue: preparation::Cue = serde_json::from_value(value).map_err(|_| "Invalid cue.")?;
    edit(root, relative, |p| {
        if p.manual_cues.len() >= 128
            || !matches!(cue.number, Some(1..=7))
            || cue.label.trim().is_empty()
            || cue.label.chars().count() > 48
            || cue.label.chars().any(char::is_control)
        {
            return Err("Invalid pad or label.".into());
        }
        cue.extensions.clear();
        cue.extensions.insert("set_by".into(), json!("user"));
        cue.extensions.insert("locked".into(), json!(true));
        p.manual_cues.push(cue);
        Ok(())
    })
}

pub(crate) fn set_cues(root: &Path, relative: &Path, cues: Value) -> Result<(), String> {
    if !cues.as_array().is_some_and(|a| a.len() <= 128) {
        return Err("Expected up to 128 cues.".into());
    }
    edit(root, relative, |p| {
        let mut manual: Vec<preparation::Cue> =
            serde_json::from_value(cues).map_err(|_| "Invalid cue.")?;
        for cue in &mut manual {
            let prior = p.manual_cues.iter().find(|c| c.id == cue.id);
            let original = prior
                .filter(|c| {
                    c.seconds == cue.seconds
                        && c.number == cue.number
                        && c.kind == cue.kind
                        && c.label == cue.label
                })
                .and_then(|c| c.extensions.get("set_by"))
                .cloned()
                .unwrap_or_else(|| json!("user"));
            cue.extensions.insert("set_by".into(), original);
            cue.extensions.insert("locked".into(), json!(true));
            if let Some(previous) = p.manual_cues.iter().find(|c| c.id == cue.id) {
                for (k, v) in &previous.extensions {
                    cue.extensions.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        }
        p.manual_cues = manual;
        preparation::assign_numbers(p);
        p.manual_override = true;
        Ok(())
    })
}

pub(crate) fn read(root: &Path, relative: &Path) -> Result<Value, String> {
    let audio = resolve(root, relative).map_err(|_| "Song unavailable.")?;
    storage::register(root);
    let mut p = preparation::load(&audio).map_err(|_| "Cannot read preparation.")?;
    genres::read_embedded(&audio, &mut p);
    Ok(indexed(&p))
}

pub(crate) fn indexed(p: &Preparation) -> Value {
    let mut tags = json!({});
    for &(name, field, embedded) in TAGS {
        if let Some(v) = p
            .extensions
            .get(field)
            .or_else(|| p.extensions.get("embedded_tags")?.get(embedded))
        {
            tags[name] = match v {
                Value::Array(values) => json!(
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                Value::Number(_) if field != "rating" => json!(v.to_string()),
                _ => v.clone(),
            };
        }
    }
    if tags["genre"].is_null() && p.extensions.contains_key("embedded_genres") {
        tags["genre"] = json!(genres::values(p).join("; "));
    }
    json!({"tags":tags,"cues":p.manual_cues,"dj_pads":super::basic_cues::pads(p),"preparation":{"energy":amp_library_data::show::energy(p),"bpm":p.bpm,"key":p.harmonic_key.as_ref().or(p.key.as_ref()),"cue_in":p.cue_in,"cue_out":p.cue_out}})
}

#[test]
fn edits_round_trip_through_legacy_reader() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = Path::new("fixture.wav");
    let audio = root.join(path);
    std::fs::write(&audio, b"fixture").unwrap();
    let tags = json!({"artist":"Test","rating":4,"track":"3"});
    set_tags(&root, path, tags.clone()).unwrap();
    let cue = json!({"id":"cue-1","number":1,"label":"Drop","seconds":1.5,"kind":"hot_cue"});
    set_cues(&root, path, json!([cue])).unwrap();
    assert!(set_tags(&root, path, json!({"analysis":null})).is_err());
    assert!(set_cues(&root, path, json!([cue, cue])).is_err());
    let p = preparation::load(&audio).unwrap();
    assert_eq!(p.extensions["artist"], "Test");
    assert_eq!(p.extensions["track_number"], "3");
    assert_eq!(p.manual_cues[0].seconds, 1.5);
    assert!(p.manual_override);
    assert!(root.join("ampdj").exists());
    assert_eq!(indexed(&p), read(&root, path).unwrap());
    assert_eq!(read(&root, path).unwrap()["tags"], tags);
    set_tags(&root, path, json!({"artist":null})).unwrap();
    let after = preparation::load(&audio).unwrap();
    assert!(!after.extensions.contains_key("artist"));
    assert_eq!(after.extensions["rating"], 4);
    assert_eq!(p.manual_cues, after.manual_cues);
    assert!(
        add_cue(
            &root,
            path,
            json!({"id":"clash","number":1,"label":"New","kind":"hot_cue","seconds":2.})
        )
        .is_err()
    );
    add_cue(
        &root,
        path,
        json!({"id":"extra","number":5,"label":"My build","kind":"hot_cue","seconds":2.}),
    )
    .unwrap();
    let saved = preparation::load(&audio).unwrap();
    assert_eq!(saved.manual_cues[0], p.manual_cues[0]);
    assert_eq!(saved.manual_cues[1].label, "My build");
    assert_eq!(std::fs::read(audio).unwrap(), b"fixture");
}
