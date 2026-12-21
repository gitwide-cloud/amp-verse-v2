use crate::{bad, failed, missing};
use amp_engine_sdk::ApiError;
use amp_library_data::{self as data, Library, Playlist, playlist_text_import as text};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 4 * 1024 * 1024;

fn format_for(path: &Path) -> Result<String, ApiError> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or_else(bad)?
        .to_ascii_lowercase();
    if !path.is_absolute() || !matches!(ext.as_str(), "m3u" | "m3u8" | "pls" | "txt") {
        return Err(bad());
    }
    Ok(ext)
}

fn pls_entries(input: &str) -> Result<String, ApiError> {
    let mut files = BTreeMap::new();
    for line in input.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        if let Some(index) = key.strip_prefix("file") {
            let index = index.parse::<usize>().map_err(|_| bad())?;
            if index == 0 || value.trim().is_empty() || files.insert(index, value.trim()).is_some()
            {
                return Err(bad());
            }
        }
    }
    Ok(files.into_values().collect::<Vec<_>>().join("\n"))
}

pub fn import(root: &Path, path: &Path, library: &Library) -> Result<Playlist, ApiError> {
    let ext = format_for(path)?;
    if !path.is_file() {
        return Err(missing());
    }
    let mut input = String::new();
    File::open(path)
        .map_err(|_| failed())?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut input)
        .map_err(|_| bad())?;
    if input.len() as u64 > MAX_BYTES {
        return Err(bad());
    }
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(bad)?
        .trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(bad());
    }
    let input = input.trim_start_matches('\u{feff}');
    let pls;
    let body = if ext == "pls" {
        pls = pls_entries(input)?;
        &pls
    } else {
        input
    };
    // Only match existing library entries. Never open a path or URL supplied by a playlist.
    let mut known = HashMap::new();
    for track in &library.tracks {
        known.insert(
            data::music_sources::audio_path(root, &track.path),
            &track.path,
        );
        known.insert(track.path.clone(), &track.path);
    }
    let lines: Vec<_> = body
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .collect();
    let wanted = text::parse(body);
    let matches = text::match_library(library, &wanted);
    let mut tracks = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let entry = Path::new(line);
        if let Some(found) = known
            .get(entry)
            .or_else(|| known.get(&path.parent()?.join(entry)))
        {
            tracks.push((*found).clone());
        } else if matches.len() == lines.len()
            && let Some(index) = matches[i].track
        {
            tracks.push(library.tracks[index].path.clone());
        }
    }
    if tracks.is_empty() {
        return Err(missing());
    }
    Ok(Playlist {
        version: 1,
        name: name.into(),
        tracks,
        song_references: vec![],
        companion_available: false,
        sync: None,
    })
}

pub fn export(root: &Path, path: &Path, format: &str, playlist: &Playlist) -> Result<(), ApiError> {
    let ext = format_for(path)?;
    if !(format.eq_ignore_ascii_case(&ext) || ext == "txt" && format == "text") {
        return Err(bad());
    }
    let mut output = match ext.as_str() {
        "pls" => "[playlist]\n".to_owned(),
        "txt" => String::new(),
        _ => "#EXTM3U\n".to_owned(),
    };
    for (i, track) in playlist.tracks.iter().enumerate() {
        data::resolve(root, track).map_err(|_| missing())?;
        let file = data::music_sources::audio_path(root, track);
        let line = file.to_str().ok_or_else(bad)?;
        if line.chars().any(char::is_control) {
            return Err(bad());
        }
        if ext == "pls" {
            output.push_str(&format!("File{}=", i + 1));
        }
        output.push_str(line);
        output.push('\n');
    }
    if ext == "pls" {
        output.push_str(&format!(
            "NumberOfEntries={}\nVersion=2\n",
            playlist.tracks.len()
        ));
    }
    if output.len() as u64 > MAX_BYTES {
        return Err(bad());
    }
    File::create_new(path)
        .and_then(|mut f| f.write_all(output.as_bytes()))
        .map_err(|_| failed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_files_round_trip_without_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let canonical = temp.path().canonicalize().unwrap();
        let root = canonical.as_path();
        std::fs::write(root.join("tone.wav"), b"audio").unwrap();
        let library = Library {
            tracks: vec![data::Track {
                path: "tone.wav".into(),
                title: "Tone".into(),
                preparation: Default::default(),
            }],
            tree: data::Folder {
                name: String::new(),
                folders: vec![],
                tracks: vec![],
            },
        };
        let source = root.join("source.txt");
        std::fs::write(&source, "Tone\nTone\n").unwrap();
        let playlist = import(root, &source, &library).unwrap();
        assert_eq!(playlist.tracks.len(), 2);
        for format in ["m3u", "m3u8", "pls", "txt"] {
            let dest = root.join(format!("copy.{format}"));
            export(root, &dest, format, &playlist).unwrap();
            assert!(export(root, &dest, format, &playlist).is_err());
            assert_eq!(
                import(root, &dest, &library).unwrap().tracks,
                playlist.tracks
            );
        }
        assert!(export(root, &root.join("a.exe"), "txt", &playlist).is_err());
        assert_eq!(pls_entries("File2=b\nFile1=a").unwrap(), "a\nb");
    }
}
