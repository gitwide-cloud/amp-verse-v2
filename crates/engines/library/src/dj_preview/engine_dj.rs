//! Read-only Engine DJ Database2. The media paths are compared as strings only.
use super::*;
use rusqlite::{Connection, Row};
pub(super) struct EngineDj;
fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Choose a closed Engine DJ Database2 export with supported track, playlist and performance data.",
    )
}
fn db_err(_: rusqlite::Error) -> ApiError {
    invalid()
}
impl DjSource for EngineDj {
    fn app(&self) -> &'static str {
        "engine_dj"
    }
    fn name(&self) -> &'static str {
        "Engine DJ"
    }
    fn detect(&self) -> Option<PathBuf> {
        let dir = dirs::audio_dir()?.join("Engine Library").join("Database2");
        plain(&dir.join("m.db")).ok()?.is_file().then_some(dir)
    }
    fn scan(&self, root: &Path) -> R<Export> {
        let dir = if plain(root)?.is_file() {
            if root.file_name() != Some(std::ffi::OsStr::new("m.db")) {
                return Err(invalid());
            }
            root.parent().ok_or_else(invalid)?.to_owned()
        } else if root.join("m.db").is_file() {
            root.to_owned()
        } else {
            root.join("Database2")
        };
        let base = dir.parent().ok_or_else(invalid)?;
        if !plain(base)?.is_dir() {
            return Err(invalid());
        }
        snapshot(&dir, "m.db", invalid, |db| read(db, base))
    }
}
fn identifier(base: &Path, path: &str) -> R<String> {
    if path.is_empty() || path.len() > 4096 || path.contains('\0') {
        return Err(invalid());
    }
    let raw = path.replace('\\', "/");
    if raw.starts_with('/') || raw.as_bytes().get(1) == Some(&b':') {
        return Ok(raw);
    }
    let mut full = base.to_owned();
    for part in raw.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                if !full.pop() {
                    return Err(invalid());
                }
            }
            s if s.contains(':') => return Err(invalid()),
            s => full.push(s),
        }
    }
    Ok(full.to_string_lossy().into_owned())
}
fn bytes<'a>(row: &'a Row<'_>, idx: usize) -> R<&'a [u8]> {
    match row.get_ref(idx).map_err(db_err)? {
        rusqlite::types::ValueRef::Null => Ok(&[]),
        rusqlite::types::ValueRef::Blob(b) if b.len() <= 2_097_152 => Ok(b),
        _ => Err(invalid()),
    }
}
fn take<const N: usize>(data: &mut &[u8]) -> R<[u8; N]> {
    let (v, rest) = data.split_first_chunk::<N>().ok_or_else(invalid)?;
    *data = rest;
    Ok(*v)
}
fn unpack(mut blob: &[u8], budget: &mut usize) -> R<Vec<u8>> {
    if blob.is_empty() {
        return Ok(vec![]);
    }
    let n = u32::from_be_bytes(take(&mut blob)?) as usize;
    if n > 1024 * 1024 {
        return Err(invalid());
    }
    *budget = budget.checked_sub(n).ok_or_else(invalid)?;
    let mut data = Vec::with_capacity(n + 1);
    let mut decoder = flate2::Decompress::new(true);
    let status = decoder
        .decompress_vec(blob, &mut data, flate2::FlushDecompress::Finish)
        .map_err(|_| invalid())?;
    if status != flate2::Status::StreamEnd
        || data.len() != n
        || decoder.total_in() != blob.len() as u64
    {
        return Err(invalid());
    }
    Ok(data)
}
fn markers(t: &mut Track, mut data: &[u8], rate: f64, is_loop: bool) -> R<()> {
    if data.is_empty() {
        return Ok(());
    }
    let raw = take(&mut data)?;
    let count = if is_loop {
        u64::from_le_bytes(raw)
    } else {
        u64::from_be_bytes(raw)
    };
    if count > 8 {
        return Err(invalid());
    }
    for i in 1..=count {
        let n = take::<1>(&mut data)?[0] as usize;
        let (name, rest) = data.split_at_checked(n).ok_or_else(invalid)?;
        let name = std::str::from_utf8(name).map_err(|_| invalid())?;
        data = rest;
        let (start, end) = if is_loop {
            let start = f64::from_le_bytes(take(&mut data)?);
            let end = f64::from_le_bytes(take(&mut data)?);
            let set = take::<2>(&mut data)?;
            (if set == [1, 1] { start } else { -1. }, Some(end))
        } else {
            (f64::from_be_bytes(take(&mut data)?), None)
        };
        let [_, r, g, b] = take::<4>(&mut data)?;
        if start < 0. {
            continue;
        }
        if !start.is_finite() || end.is_some_and(|v| !v.is_finite() || v <= start) {
            return Err(invalid());
        }
        // Loop pads have their own bank. They must not replace hot pads 1..8.
        t.cues.push(json!({"slot":if is_loop{i+8}else{i},"position":start/rate,"kind":if is_loop{"loop"}else{"hot"},"length":end.map(|x|(x-start)/rate),"name":name,"color":format!("#{r:02X}{g:02X}{b:02X}"),"set_by":"import:engine_dj"}));
    }
    if !is_loop && !data.is_empty() {
        let adjusted = f64::from_be_bytes(take(&mut data)?);
        take::<1>(&mut data)?;
        let default = f64::from_be_bytes(take(&mut data)?);
        if !adjusted.is_finite() || !default.is_finite() {
            return Err(invalid());
        }
        let main = if adjusted >= 0. { adjusted } else { default };
        // Leave the two pad banks available, even when some pads are currently empty.
        if main >= 0. && !(adjusted == 0. && default == 0.) {
            t.cues.push(json!({"slot":17,"position":main/rate,"kind":"main","name":"Main cue","set_by":"import:engine_dj"}));
        }
    }
    Ok(())
}
fn grid(mut data: &[u8]) -> R<(f64, Vec<f64>)> {
    let rate = f64::from_be_bytes(take(&mut data)?);
    take::<9>(&mut data)?;
    let mut best = Vec::new();
    for _ in 0..2 {
        let n = u64::from_be_bytes(take(&mut data)?);
        if n > 32768 {
            return Err(invalid());
        }
        let mut grid = Vec::new();
        for _ in 0..n {
            let sample = f64::from_le_bytes(take(&mut data)?);
            take::<16>(&mut data)?;
            if !sample.is_finite() {
                return Err(invalid());
            }
            if sample >= 0. {
                grid.push(sample / rate)
            }
        }
        if !grid.is_empty() {
            best = grid
        }
    }
    Ok((rate, best))
}
fn performance(row: &Row<'_>, t: &mut Track, budget: &mut usize) -> R<()> {
    let beats = unpack(bytes(row, 1)?, budget)?;
    let hot = unpack(bytes(row, 2)?, budget)?;
    let loops = bytes(row, 3)?;
    let rate = if !beats.is_empty() {
        let (rate, grids) = grid(&beats)?;
        t.grids = grids;
        rate
    } else if hot.is_empty() && loops.is_empty() {
        return Ok(());
    } else {
        let track = unpack(bytes(row, 4)?, budget)?;
        f64::from_be_bytes(take(&mut track.as_slice())?)
    };
    if !(8000.0..=768000.0).contains(&rate) {
        return Err(invalid());
    }
    markers(t, &hot, rate, false)?;
    markers(t, loops, rate, true)
}
fn read(db: &Connection, base: &Path) -> R<Export> {
    let mut tables = db
        .prepare(
            "SELECT name FROM pragma_table_list WHERE schema='main' AND type='table' LIMIT 512",
        )
        .map_err(db_err)?;
    let names = tables
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    if [
        "Track",
        "PerformanceData",
        "Playlist",
        "PlaylistEntity",
        "Information",
    ]
    .iter()
    .any(|n| !names.iter().any(|name| name == n))
    {
        return Err(invalid());
    }
    let mut out = Export::default();
    let mut ids = HashMap::new();
    let mut budget = 128 * 1024 * 1024usize;
    let mut query = db
        .prepare("SELECT id,path,title,artist,bpm FROM Track LIMIT 100001")
        .map_err(db_err)?;
    let mut rows = query.query([]).map_err(db_err)?;
    while let Some(r) = rows.next().map_err(db_err)? {
        let id = r.get::<_, i64>(0).map_err(db_err)?;
        let path = identifier(
            base,
            r.get_ref(1)
                .map_err(db_err)?
                .as_str()
                .map_err(|_| invalid())?,
        )?;
        let text = |i: usize| -> R<String> {
            match r.get_ref(i).map_err(db_err)? {
                rusqlite::types::ValueRef::Null => Ok(String::new()),
                rusqlite::types::ValueRef::Text(b) if b.len() <= 4096 => {
                    Ok(std::str::from_utf8(b).map_err(|_| invalid())?.to_owned())
                }
                _ => Err(invalid()),
            }
        };
        let t = Track {
            path,
            title: text(2)?,
            artist: text(3)?,
            bpm: r
                .get::<_, Option<f64>>(4)
                .map_err(db_err)?
                .filter(|v| v.is_finite() && *v > 0.),
            ..Default::default()
        };
        let key = normalized(&t.path);
        budget = budget
            .checked_sub(key.len() * 3 + t.title.len() + t.artist.len())
            .ok_or_else(invalid)?;
        if key.is_empty()
            || out.tracks.len() >= 100_000
            || ids.insert(id, key.clone()).is_some()
            || out.tracks.insert(key, t).is_some()
        {
            return Err(invalid());
        }
    }
    let mut query = db
        .prepare(
            "SELECT trackId,beatData,quickCues,loops,trackData FROM PerformanceData LIMIT 100001",
        )
        .map_err(db_err)?;
    let mut rows = query.query([]).map_err(db_err)?;
    let mut seen = std::collections::HashSet::new();
    while let Some(r) = rows.next().map_err(db_err)? {
        let id = r.get::<_, i64>(0).map_err(db_err)?;
        if !seen.insert(id) || seen.len() > 100_000 {
            return Err(invalid());
        }
        if let Some(t) = ids.get(&id).and_then(|key| out.tracks.get_mut(key)) {
            performance(r, t, &mut budget)?;
            budget = budget
                .checked_sub(t.cues.len() * 1024)
                .ok_or_else(invalid)?;
        }
    }
    lists(db, &ids, &mut out, &mut budget)?;
    Ok(out)
}
fn lists(
    db: &Connection,
    ids: &HashMap<i64, String>,
    out: &mut Export,
    budget: &mut usize,
) -> R<()> {
    let mut lists = BTreeMap::new();
    let mut query = db
        .prepare("SELECT id,title,parentListId FROM Playlist LIMIT 4097")
        .map_err(db_err)?;
    let mut rows = query.query([]).map_err(db_err)?;
    while let Some(r) = rows.next().map_err(db_err)? {
        let id = r.get::<_, i64>(0).map_err(db_err)?;
        let title = r
            .get_ref(1)
            .map_err(db_err)?
            .as_str()
            .map_err(|_| invalid())?;
        let parent = r
            .get::<_, Option<i64>>(2)
            .map_err(db_err)?
            .unwrap_or_default();
        if title.len() > 1024
            || lists.len() >= 4096
            || lists.insert(id, (title.to_owned(), parent)).is_some()
        {
            return Err(invalid());
        }
    }
    let mut entries = BTreeMap::<i64, HashMap<i64, (Option<i64>, i64)>>::new();
    let mut query = db
        .prepare("SELECT id,listId,CASE WHEN databaseUuid=(SELECT uuid FROM Information LIMIT 1) THEN trackId END,nextEntityId FROM PlaylistEntity LIMIT 200001")
        .map_err(db_err)?;
    let mut rows = query.query([]).map_err(db_err)?;
    let mut count = 0;
    while let Some(r) = rows.next().map_err(db_err)? {
        count += 1;
        let id = r.get::<_, i64>(0).map_err(db_err)?;
        let list = r.get::<_, i64>(1).map_err(db_err)?;
        let track = r.get::<_, Option<i64>>(2).map_err(db_err)?;
        let next = r
            .get::<_, Option<i64>>(3)
            .map_err(db_err)?
            .unwrap_or_default();
        if count > 200_000
            || id <= 0
            || entries
                .entry(list)
                .or_default()
                .insert(id, (track, next))
                .is_some()
        {
            return Err(invalid());
        }
    }
    // PlaylistEntity has no rows for empty lists. A folder has children.
    let parents = lists
        .values()
        .map(|(_, parent)| *parent)
        .collect::<std::collections::HashSet<_>>();
    for (&id, (title, _)) in &lists {
        if id > 0 && !title.trim().is_empty() && !parents.contains(&id) {
            entries.entry(id).or_default();
        }
    }
    let mut names = std::collections::HashSet::new();
    for (mut list, mut nodes) in entries {
        let mut parts = Vec::new();
        while list != 0 {
            let (title, parent) = lists.get(&list).ok_or_else(invalid)?;
            if parts.len() >= 32 || title.is_empty() {
                return Err(invalid());
            }
            parts.push(title.as_str());
            list = *parent;
        }
        parts.reverse();
        let name = parts.join(" / ");
        if name.is_empty() || name.len() > 1024 || !names.insert(name.clone()) {
            return Err(invalid());
        }
        let links = nodes
            .values()
            .map(|v| v.1)
            .collect::<std::collections::HashSet<_>>();
        let mut current = nodes
            .keys()
            .find(|id| !links.contains(id))
            .copied()
            .unwrap_or(0);
        let mut paths = Vec::new();
        while current != 0 {
            let (track, next) = nodes.remove(&current).ok_or_else(invalid)?;
            let path = track
                .and_then(|id| ids.get(&id))
                .cloned()
                .unwrap_or_default();
            *budget = budget.checked_sub(path.len() + 64).ok_or_else(invalid)?;
            paths.push(path);
            current = next;
        }
        if !nodes.is_empty() {
            return Err(invalid());
        }
        out.playlists.push(List {
            name,
            paths,
            note: None,
        });
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    fn compressed(input: &[u8]) -> Vec<u8> {
        let mut stream = flate2::write::ZlibEncoder::new(
            (input.len() as u32).to_be_bytes().to_vec(),
            flate2::Compression::fast(),
        );
        stream.write_all(input).unwrap();
        stream.finish().unwrap()
    }
    fn fixture(path: &Path) {
        let db = Connection::open(path).unwrap();
        db.execute_batch("CREATE TABLE Track (id INTEGER PRIMARY KEY,path TEXT,title TEXT,artist TEXT,bpm REAL);
 CREATE TABLE PerformanceData(trackId INTEGER,beatData BLOB,quickCues BLOB,loops BLOB,trackData BLOB);
 CREATE TABLE Playlist(id INTEGER,title TEXT,parentListId INTEGER);
 CREATE TABLE Information(uuid TEXT); INSERT INTO Information VALUES('local');
 CREATE TABLE PlaylistEntity(id INTEGER,listId INTEGER,trackId INTEGER,nextEntityId INTEGER,databaseUuid TEXT);
 INSERT INTO Track VALUES(2,'../Contents/b.wav','B','Test',120),(3,'../Contents/a.wav','A','Test',123);
 INSERT INTO Playlist VALUES(7,'Set',0),(9,'Main',7),(11,'Later',7);
 INSERT INTO PlaylistEntity VALUES(5,9,2,0,'local'),(6,9,3,5,'local'),(8,9,3,6,'foreign');").unwrap();
        let mut grid = 48000f64.to_be_bytes().to_vec();
        grid.extend(480000f64.to_be_bytes());
        grid.push(1);
        for offset in [0f64, 12000f64] {
            grid.extend(1u64.to_be_bytes());
            grid.extend(offset.to_le_bytes());
            grid.extend([0; 16]);
        }
        let mut hot = 8u64.to_be_bytes().to_vec();
        let mut loops = 8u64.to_le_bytes().to_vec();
        for i in 0..8 {
            hot.extend(b"\x03Cue");
            hot.extend(if i == 0 { 54000f64 } else { -1f64 }.to_be_bytes());
            hot.extend([255, 1, 2, 255]);
            loops.extend(b"\x04Loop");
            loops.extend(96000f64.to_le_bytes());
            loops.extend(204000f64.to_le_bytes());
            let enabled = u8::from(i == 0);
            loops.extend([enabled, enabled, 255, 1, 2, 3]);
        }
        hot.extend(36000f64.to_be_bytes());
        hot.push(0);
        hot.extend(12000f64.to_be_bytes());
        db.execute(
            "INSERT INTO PerformanceData VALUES (3,?1,?2,?3,NULL)",
            rusqlite::params![compressed(&grid), compressed(&hot), loops],
        )
        .unwrap();
    }
    #[test]
    fn ordered_engine_dj_export_is_read_only() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("Engine Library");
        let dir = library.join("Database2");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        fixture(&path);
        let original = fs::read(&path).unwrap();
        let key =
            |name: &str| normalized(&tmp.path().join("Contents").join(name).to_string_lossy());
        for root in [&dir, &path, &library] {
            let export = EngineDj.scan(root).unwrap();
            let t = &export.tracks[&key("a.wav")];
            assert_eq!(t.grids, vec![0.25]);
            assert_eq!(t.cues.len(), 3);
            assert_eq!(t.cues[0]["slot"], 1);
            assert_eq!(t.cues[0]["position"], 1.125);
            assert_eq!(t.cues[0]["color"], "#0102FF");
            assert_eq!(t.cues[0]["name"], "Cue");
            assert_eq!(t.cues[0]["set_by"], "import:engine_dj");
            assert_eq!(t.cues[1]["slot"], 17);
            assert_eq!(t.cues[1]["kind"], "main");
            assert_eq!(t.cues[1]["position"], 0.75);
            assert_eq!(t.cues[2]["slot"], 9);
            assert_eq!(t.cues[2]["length"], 2.25);
            assert_eq!(export.playlists.len(), 2);
            assert_eq!(export.playlists[1].name, "Set / Later");
            assert!(export.playlists[1].paths.is_empty());
            assert_eq!(export.playlists[0].name, "Set / Main");
            assert_eq!(
                export.playlists[0].paths,
                [String::new(), key("a.wav"), key("b.wav")]
            );
        }
        let export = EngineDj.scan(&dir).unwrap();
        let song = Song {
            path: tmp.path().join("Contents").join("a.wav"),
            id: "a".into(),
            hash: None,
            audio: None,
            stamp: Value::Null,
            has_cues: false,
        };
        let mut result = plan(export, vec![song], &EngineDj);
        apply::assert_roundtrip(&result["_rows"][0]);
        destination(&mut result, Some(tmp.path()));
        assert_eq!(result["_lists"][1]["root"], json!(tmp.path()));
        assert_eq!(result["_lists"][1]["empty_playlist"], true);
        let mut ambiguous = plan(EngineDj.scan(&dir).unwrap(), vec![], &EngineDj);
        assert_eq!(ambiguous["_lists"].as_array().unwrap().len(), 1);
        destination(&mut ambiguous, None);
        assert_eq!(ambiguous["_lists"], json!([]));
        assert!(ambiguous["playlists"][1]["note"].is_string());
        assert_eq!(original, fs::read(path).unwrap());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
    #[test]
    fn main_cue_fallback_and_validation() {
        let mut data = 0u64.to_be_bytes().to_vec();
        data.extend((-1f64).to_be_bytes());
        data.push(0);
        data.extend(24000f64.to_be_bytes());
        let mut track = Track::default();
        markers(&mut track, &data, 48000., false).unwrap();
        assert_eq!(track.cues[0]["position"], 0.5);
        markers(&mut track, &[0; 25], 48000., false).unwrap();
        assert_eq!(track.cues.len(), 1);
        assert!(markers(&mut track, &data[..24], 48000., false).is_err());
        data[8..16].copy_from_slice(&f64::NAN.to_be_bytes());
        assert!(markers(&mut track, &data, 48000., false).is_err());
    }
    #[test]
    fn rejects_active_cyclic_and_malformed_exports() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("m.db");
        fixture(&file);
        let wal = tmp.path().join("m.db-wal");
        fs::write(&wal, b"open").unwrap();
        assert!(EngineDj.scan(&file).is_err());
        fs::remove_file(wal).unwrap();
        for sql in [
            "UPDATE PlaylistEntity SET nextEntityId=6 WHERE id=5",
            "UPDATE PlaylistEntity SET nextEntityId=0 WHERE id=5;UPDATE PerformanceData SET quickCues=x'00100001'",
            "UPDATE PerformanceData SET quickCues=NULL,loops=x'00'",
        ] {
            Connection::open(&file).unwrap().execute_batch(sql).unwrap();
            assert!(EngineDj.scan(&file).is_err());
        }
        let mut short = compressed(&[0; 512]);
        short[..4].copy_from_slice(&1u32.to_be_bytes());
        let mut budget = 1024;
        assert!(unpack(&short, &mut budget).is_err());
        let mut truncated = compressed(&[0; 128]);
        truncated.pop();
        assert!(unpack(&truncated, &mut budget).is_err());
    }
}
