fn tag(t: &amp_library_data::Track, manual: &str, embedded: &str) -> String {
    let p = &t.preparation;
    let value = p
        .extensions
        .get(manual)
        .or_else(|| p.extensions.get("embedded_tags")?.get(embedded));
    value.map(display).unwrap_or_default()
}
pub fn display(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        // Files often repeat a value across tag frames (e.g. ID3v2 and ID3v1),
        // which used to show as "Artist; Artist". Keep each value once.
        serde_json::Value::Array(a) => {
            let mut seen: Vec<String> = Vec::new();
            for value in a.iter().map(display) {
                let value = value.trim();
                if !value.is_empty() && !seen.iter().any(|s| s.eq_ignore_ascii_case(value)) {
                    seen.push(value.to_string());
                }
            }
            seen.join("; ")
        }
        _ => v.to_string(),
    }
}
pub fn cell(t: &amp_library_data::Track, key: &str) -> String {
    let p = &t.preparation;
    let analysis = p.analysis.as_ref();
    let ext = |key| p.extensions.get(key).map(display).unwrap_or_default();
    match key {
        "title" => {
            let title = tag(t, "title", "TrackTitle");
            if title.is_empty() {
                t.title.clone()
            } else {
                title
            }
        }
        "artist" => tag(t, "artist", "TrackArtist"),
        "album" => tag(t, "album", "AlbumTitle"),
        "album_artist" => tag(t, "album_artist", "AlbumArtist"),
        "comment" => tag(t, "comment", "Comment"),
        "grouping" => tag(t, "grouping", "ContentGroup"),
        "year" => tag(t, "year", "RecordingDate"),
        "track" => tag(t, "track_number", "TrackNumber"),
        "genre" => amp_library_data::genres::values(p).join("; "),
        "bpm" => p.bpm.map(|b| format!("{b:.1}")).unwrap_or_default(),
        "key" => p.harmonic_key.clone().or(p.key.clone()).unwrap_or_default(),
        "length" => analysis
            .map(|a| a.duration)
            .or_else(|| {
                p.extensions
                    .get("audio_properties")?
                    .get("duration")?
                    .as_f64()
            })
            .or(p.cue_out)
            .map(|v| format!("{:02}:{:02}", v as u64 / 60, v as u64 % 60))
            .unwrap_or_default(),
        "grid" => amp_library_data::grid_review::status(p).label().into(),
        "analysis" => if analysis.is_some_and(|a| a.reviewed) {
            "Reviewed"
        } else if analysis.is_some() {
            "Analyzed"
        } else {
            "Not analyzed"
        }
        .into(),
        "energy" => p
            .extensions
            .get("energy")
            .and_then(|v| v.as_f64())
            .map(|v| format!("{:.0}%", v * 100.))
            .unwrap_or_default(),
        "rating" => ext("rating"),
        "cues" => (p.cues.len() + p.manual_cues.len()).to_string(),
        "beat_offset" => p
            .beat_offset
            .map(|v| format!("{v:.3}s"))
            .unwrap_or_default(),
        "tempo_confidence" => analysis
            .map(|a| format!("{:.0}%", a.tempo_confidence * 100.))
            .unwrap_or_default(),
        "key_confidence" => analysis
            .map(|a| format!("{:.0}%", a.key_confidence * 100.))
            .unwrap_or_default(),
        "engine" => analysis.map(|a| a.engine.clone()).unwrap_or_default(),
        "path" => p
            .extensions
            .get("library_source")
            .and_then(|source| source["path"].as_str())
            .map_or_else(
                || t.path.display().to_string(),
                |path| format!("Server Library / {path}"),
            ),
        "bitrate" | "sample_rate" | "channels" => p
            .extensions
            .get("audio_properties")
            .and_then(|v| v.get(key))
            .map(display)
            .unwrap_or_default(),
        _ => String::new(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn columns_show_embedded_artist_and_manual_override_without_inventing_analysis() {
        let mut t = amp_library_data::Track {
            path: "song.mp3".into(),
            title: "filename".into(),
            preparation: Default::default(),
        };
        t.preparation.extensions.insert(
            "embedded_tags".into(),
            serde_json::json!({"TrackArtist":["Singer"],"AlbumTitle":["Album"]}),
        );
        assert_eq!(cell(&t, "artist"), "Singer");
        assert_eq!(cell(&t, "analysis"), "Not analyzed");
        t.preparation
            .extensions
            .insert("artist".into(), serde_json::json!("Edited"));
        assert_eq!(cell(&t, "artist"), "Edited");
        assert_eq!(cell(&t, "album"), "Album");
        assert_eq!(cell(&t, "bpm"), "");
    }
}

#[cfg(test)]
mod display_tests {
    use super::display;
    use serde_json::json;

    #[test]
    fn repeated_tag_values_show_once() {
        assert_eq!(
            display(&json!(["Justin Timberlake", "Justin Timberlake"])),
            "Justin Timberlake"
        );
        assert_eq!(
            display(&json!(["Cry Me a River", "cry me a river "])),
            "Cry Me a River"
        );
        assert_eq!(
            display(&json!(["Lil Jon", "Ludacris", "Lil Jon"])),
            "Lil Jon; Ludacris"
        );
        assert_eq!(display(&json!(["", "Usher"])), "Usher");
        assert_eq!(display(&json!("Usher")), "Usher");
    }
}
