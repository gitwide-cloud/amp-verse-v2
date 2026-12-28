//! Bounded local read-through cache. Call only after authorization and opening the source.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    time::UNIX_EPOCH,
};

const BLOCK: u64 = 1_000_000;

pub enum Media {
    Music,
    Book,
}

pub fn read(
    dir: &Path,
    kind: Media,
    path: &Path,
    file: &mut File,
    offset: u64,
    data: &mut [u8],
) -> io::Result<()> {
    let direct = |file: &mut File, data: &mut [u8]| {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(data)
    };
    if cfg!(target_os = "android") || data.is_empty() {
        return direct(file, data);
    }
    let meta = file.metadata()?;
    let Some(stamp) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    else {
        return direct(file, data);
    };
    if offset.saturating_add(data.len() as u64) > meta.len() {
        return direct(file, data);
    }
    let mut identity = Sha256::new();
    identity.update(meta.len().to_le_bytes());
    identity.update(stamp.as_nanos().to_le_bytes());
    identity.update(path.as_os_str().as_encoded_bytes());
    let slots = match kind {
        Media::Music => 6000,
        Media::Book => 4000,
    };
    let mut done = 0;
    while done < data.len() {
        let pos = offset + done as u64;
        let start = pos / BLOCK * BLOCK;
        let key = identity
            .clone()
            .chain_update(start.to_le_bytes())
            .finalize();
        let slot = u64::from_le_bytes(key[..8].try_into().unwrap()) % slots;
        let dest = dir.join(format!("{slot}.block"));
        let len = (meta.len() - start).min(BLOCK) as usize;
        let mut bytes = vec![0; len];
        let hit = File::open(&dest).is_ok_and(|mut f| {
            let mut header = [0; 64];
            f.read_exact(&mut header).is_ok()
                && header[..32] == key[..]
                && f.read_exact(&mut bytes).is_ok()
                && header[32..] == Sha256::digest(&bytes)[..]
        });
        if !hit {
            file.seek(SeekFrom::Start(start))?;
            if file.read_exact(&mut bytes).is_err() {
                return direct(file, data);
            }
            // Atomic replacement keeps simultaneous readers on a single version. Cache failures never stop playback.
            let _ = (|| -> io::Result<()> {
                fs::create_dir_all(dir)?;
                let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
                tmp.write_all(&key)?;
                tmp.write_all(&Sha256::digest(&bytes))?;
                tmp.write_all(&bytes)?;
                tmp.persist(dest)?;
                Ok(())
            })();
        }
        let from = (pos - start) as usize;
        let n = (data.len() - done).min(len - from);
        data[done..done + n].copy_from_slice(&bytes[from..from + n]);
        done += n;
    }
    Ok(())
}

#[test]
fn boundary_and_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("cache");
    let path = dir.path().join("track");
    fs::write(&path, [vec![7; BLOCK as usize], vec![9; 32]].concat()).unwrap();
    let mut out = [0; 4];
    for _ in 0..2 {
        read(
            &root,
            Media::Book,
            &path,
            &mut File::open(&path).unwrap(),
            BLOCK - 2,
            &mut out,
        )
        .unwrap();
        assert_eq!(out, [7, 7, 9, 9]);
    }
    fs::write(&path, vec![5; BLOCK as usize + 5]).unwrap();
    read(
        &root,
        Media::Book,
        &path,
        &mut File::open(&path).unwrap(),
        BLOCK - 2,
        &mut out,
    )
    .unwrap();
    assert_eq!(out, [5; 4]);
}
