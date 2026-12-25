//! Read a closed export from a private temporary copy. Never let SQLite create
//! sidecars beside somebody else's database or follow its journal.
use super::*;
use rusqlite::{Connection, OpenFlags};
use std::{fs, io::Read};

pub(super) struct Mixxx;
fn invalid() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Choose a closed, readable Mixxx database export.",
    )
}
fn db_err(_: rusqlite::Error) -> ApiError {
    invalid()
}

fn snapshot(path: &Path) -> R<Export> {
    let file = path.join("mixxxdb.sqlite");
    if !plain(path)?.is_dir() || !plain(&file)?.is_file() {
        return Err(invalid());
    }
    let stable = || -> R<()> {
        for side in ["mixxxdb.sqlite-wal", "mixxxdb.sqlite-journal"] {
            if path.join(side).try_exists().map_err(|_| invalid())? {
                return Err(invalid());
            }
        }
        Ok(())
    };
    stable()?;
    let mut src = fs::File::open(&file).map_err(|_| invalid())?;
    let before = src.metadata().map_err(|_| invalid())?;
    let size = before.len();
    if !(100..=512 * 1024 * 1024).contains(&size) {
        return Err(invalid());
    }
    let mut temp = tempfile::NamedTempFile::new().map_err(|_| failed())?;
    if std::io::copy(&mut (&mut src).take(size + 1), temp.as_file_mut()).map_err(|_| failed())?
        != size
        || plain(&file)?.modified().ok() != before.modified().ok()
    {
        return Err(invalid());
    }
    stable()?;
    let db = Connection::open_with_flags(
        temp.path(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(db_err)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")
        .map_err(db_err)?;
    read(&db)
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut out = 0;
    for shift in (0..=63).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        if shift == 63 && byte > 1 {
            return None;
        }
        out |= u64::from(byte & 127) << shift;
        if byte & 128 == 0 {
            return Some(out);
        }
    }
    None
}
fn sub<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = usize::try_from(varint(data)?).ok()?;
    let (part, rest) = data.split_at_checked(n)?;
    *data = rest;
    Some(part)
}
// Mixxx BeatGrid field 2 is the first beat. BeatMap field 1 is repeated.
fn beats(mut data: &[u8], rate: f64) -> Option<Vec<f64>> {
    let mut result = vec![];
    while !data.is_empty() {
        let field = varint(&mut data)?;
        if !matches!(field, 10 | 18) {
            return None;
        }
        let mut beat = sub(&mut data)?;
        if field == 10 && beat.first() == Some(&9) {
            continue;
        }
        let mut frame = None;
        let mut enabled = true;
        while !beat.is_empty() {
            let key = varint(&mut beat)?;
            let v = varint(&mut beat)?;
            match key {
                8 => frame = i32::try_from(v).ok(),
                16 => enabled = v != 0,
                24 => (),
                _ => return None,
            }
        }
        if enabled && let Some(n) = frame {
            result.push(f64::from(n) / rate);
        }
        if result.len() > 100000 {
            return None;
        }
    }
    Some(result)
}
fn table(db: &Connection, name: &str) -> R<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND lower(name)=lower(?1) AND rootpage>0)",[name],|r|r.get(0)).map_err(db_err)
}
fn column(db: &Connection, table: &str, name: &str) -> R<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE lower(name)=lower(?2))",
        [table, name],
        |r| r.get(0),
    )
    .map_err(db_err)
}
fn read(db: &Connection) -> R<Export> {
    if !table(db, "library")? || !table(db, "track_locations")? {
        return Err(invalid());
    }
    let mut out = Export::default();
    let mut ids = HashMap::new();
    let mut sql =
        String::from("SELECT l.id,t.location,l.samplerate,l.channels,l.title,l.artist,l.bpm,l.key");
    if column(db, "library", "beats")? {
        sql.push_str(",CASE WHEN length(l.beats)<=1048576 THEN l.beats END")
    } else {
        sql.push_str(",NULL")
    }
    sql.push_str(" FROM library l JOIN track_locations t ON t.id=l.location");
    if column(db, "library", "mixxx_deleted")? {
        sql.push_str(" WHERE coalesce(l.mixxx_deleted,0)=0")
    }
    sql.push_str(" LIMIT 250001");
    let mut stmt = db.prepare(&sql).map_err(db_err)?;
    let mut rows = stmt.query([]).map_err(db_err)?;
    while let Some(r) = rows.next().map_err(db_err)? {
        if ids.len() >= 250000 {
            return Err(invalid());
        }
        let id: i64 = r.get(0).map_err(db_err)?;
        let path: String = r.get(1).map_err(db_err)?;
        let rate = r.get::<_, f64>(2).unwrap_or(0.);
        let channels = r.get::<_, f64>(3).unwrap_or(0.);
        let valid = (1.0..=768000.).contains(&rate) && (1.0..=64.).contains(&channels);
        let key = normalized(&path);
        if key.is_empty() || out.tracks.contains_key(&key) {
            continue;
        }
        let grids = if valid {
            r.get::<_, Vec<u8>>(8)
                .ok()
                .and_then(|data| beats(&data, rate))
                .unwrap_or_default()
        } else {
            vec![]
        };
        out.tracks.insert(
            key.clone(),
            Track {
                path,
                title: r.get(4).unwrap_or_default(),
                artist: r.get(5).unwrap_or_default(),
                bpm: r.get::<_, f64>(6).ok().filter(|b| b.is_finite() && *b > 0.),
                key: r.get(7).ok(),
                grids,
                ..Default::default()
            },
        );
        ids.insert(id, (key, if valid { rate * channels } else { 0. }));
    }
    if table(db, "cues")? {
        let sql = if column(db, "cues", "color")? {
            "SELECT track_id,type,position,length,hotcue,label,color FROM cues LIMIT 500001"
        } else {
            "SELECT track_id,type,position,length,hotcue,label,NULL FROM cues LIMIT 500001"
        };
        let mut stmt = db.prepare(sql).map_err(db_err)?;
        let mut rows = stmt.query([]).map_err(db_err)?;
        let mut count = 0;
        while let Some(r) = rows.next().map_err(db_err)? {
            count += 1;
            if count > 500000 {
                return Err(invalid());
            }
            let Some((key, scale)) = ids.get(&r.get::<_, i64>(0).map_err(db_err)?) else {
                continue;
            };
            let pos = r.get::<_, f64>(2).unwrap_or(-1.);
            if *scale <= 0. || pos < 0. || !pos.is_finite() {
                continue;
            }
            let kind = match r.get::<_, i64>(1).map_err(db_err)? {
                1 => "hot",
                2 => "cue",
                4 => "loop",
                6 => "intro",
                7 => "outro",
                _ => continue,
            };
            let slot = r
                .get::<_, i64>(4)
                .ok()
                .filter(|n| (0..8).contains(n))
                .map(|n| n + 1);
            let label = r.get::<_, String>(5).unwrap_or_default();
            let color = r
                .get::<_, i64>(6)
                .ok()
                .filter(|v| *v >= 0)
                .map(|v| format!("#{:06X}", v & 0xffffff));
            let length = r
                .get::<_, f64>(3)
                .ok()
                .filter(|n| n.is_finite() && *n > 0.)
                .map(|n| n / scale);
            out.tracks.get_mut(key).ok_or_else(invalid)?.cues.push(json!({"slot":slot,"position":pos/scale,"kind":kind,"length":length,"name":label,"color":color,"set_by":"import:mixxx"}));
        }
    }
    for (table_name, links, sql) in [
        (
            "crates",
            "crate_tracks",
            "SELECT c.id,c.name,t.track_id FROM crates c LEFT JOIN crate_tracks t ON c.id=t.crate_id ORDER BY c.id,t.rowid LIMIT 500001",
        ),
        (
            "Playlists",
            "PlaylistTracks",
            "SELECT c.id,c.name,t.track_id FROM Playlists c LEFT JOIN PlaylistTracks t ON c.id=t.playlist_id ORDER BY c.id,t.position LIMIT 500001",
        ),
    ] {
        if !table(db, table_name)? || !table(db, links)? {
            continue;
        }
        let mut stmt = db.prepare(sql).map_err(db_err)?;
        let mut rows = stmt.query([]).map_err(db_err)?;
        let mut groups = BTreeMap::new();
        let mut count = 0;
        while let Some(r) = rows.next().map_err(db_err)? {
            count += 1;
            if count > 500000 {
                return Err(invalid());
            }
            let id: i64 = r.get(0).map_err(db_err)?;
            let list = groups.entry(id).or_insert_with(|| List {
                name: r.get(1).unwrap_or_default(),
                paths: vec![],
                note: None,
            });
            if let Ok(track) = r.get::<_, i64>(2)
                && let Some((path, _)) = ids.get(&track)
            {
                list.paths.push(path.clone())
            }
        }
        if table_name == "crates" {
            out.crates.extend(groups.into_values())
        } else {
            out.playlists.extend(groups.into_values())
        }
    }
    Ok(out)
}
impl DjSource for Mixxx {
    fn name(&self) -> &'static str {
        "Mixxx"
    }
    fn app(&self) -> &'static str {
        "mixxx"
    }
    fn detect(&self) -> Option<PathBuf> {
        if cfg!(windows) {
            dirs::data_local_dir().map(|d| d.join("Mixxx"))
        } else if cfg!(target_os = "macos") {
            dirs::data_dir().map(|d| d.join("Mixxx"))
        } else {
            dirs::home_dir().map(|d| d.join(".mixxx"))
        }
    }
    fn scan(&self, root: &Path) -> R<Export> {
        snapshot(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dj_preview_mixxx_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("mixxxdb.sqlite");
        {
            let db = Connection::open(&file).unwrap();
            db.execute_batch("CREATE TABLE library(id,location,samplerate,channels,title,artist,bpm,key,beats);
 CREATE TABLE track_locations(id,location);
 CREATE TABLE cues(track_id,type,position,length,hotcue,label,color);
 CREATE TABLE crates(id,name);CREATE TABLE crate_tracks(crate_id,track_id);
 CREATE TABLE Playlists(id,name);CREATE TABLE PlaylistTracks(playlist_id,track_id,position);
 INSERT INTO library VALUES(1,11,48000,2,'Song','Band',130.0,'Am',X'12040880F702');
 INSERT INTO track_locations VALUES(11,'/songs/one.wav');
 INSERT INTO cues VALUES(1,1,120000,0,0,'Intro',65280),(1,4,144000,24000,1,'Loop',255),(1,6,-1,0,-1,'unset',0);
 INSERT INTO crates VALUES(2,'Mine');INSERT INTO crate_tracks VALUES(2,1);
 INSERT INTO Playlists VALUES(3,'Mix');INSERT INTO PlaylistTracks VALUES(3,1,1);").unwrap();
        }
        let bytes = fs::read(&file).unwrap();
        let export = Mixxx.scan(root.path()).unwrap();
        let track = &export.tracks["/songs/one.wav"];
        assert_eq!(track.cues.len(), 2);
        assert_eq!(track.cues[0]["position"], 1.25);
        assert_eq!(track.cues[0]["slot"], 1);
        assert_eq!(track.cues[0]["color"], "#00FF00");
        assert_eq!(track.cues[0]["name"], "Intro");
        assert_eq!(track.cues[1]["length"], 0.25);
        assert_eq!(track.grids, [1.]);
        assert_eq!(track.bpm, Some(130.));
        assert_eq!(export.crates[0].paths, ["/songs/one.wav"]);
        assert_eq!(export.playlists[0].paths, ["/songs/one.wav"]);
        let report = plan(
            export,
            vec![Song {
                path: "/songs/one.wav".into(),
                id: "test".into(),
                hash: None,
                audio: None,
                stamp: Value::Null,
                has_cues: false,
            }],
            &Mixxx,
        );
        apply::assert_roundtrip(&report["_rows"][0]);
        assert_eq!(fs::read(file).unwrap(), bytes);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        fs::write(root.path().join("mixxxdb.sqlite-wal"), b"active").unwrap();
        assert!(Mixxx.scan(root.path()).is_err());
    }
}
