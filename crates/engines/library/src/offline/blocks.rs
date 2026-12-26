//! Verified, resumable local storage for one original-quality server file.
//! The server supplies SHA-256 for the whole source. Per-block digests protect
//! against local damage between attempts and never replace that final check.
use super::*;
use std::io::{Read, Seek, SeekFrom};

const MAGIC: &[u8; 8] = b"AMPBLK01";
const HEADER: u64 = 8 + 64 + 8 + 8;
pub(super) struct Blocks {
    data: fs::File,
    map: fs::File,
    pub(super) missing: Vec<u64>,
    pub(super) reused: u64,
}
fn open(path: &Path) -> Result<fs::File, ApiError> {
    let new = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Ok(meta) if meta.is_file() => false,
        _ => return Err(failed()),
    };
    fs::OpenOptions::new()
        .create_new(new)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|_| failed())
}
impl Blocks {
    pub(super) fn load(audio: &Path, size: u64, hash: &str) -> Result<Self, ApiError> {
        if !(1..=MAX_FILE).contains(&size)
            || hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(bad());
        }
        let mut data = open(&audio.with_extension("part"))?;
        let index = audio.with_extension("blocks");
        let legacy = !index.try_exists().map_err(|_| failed())?;
        let mut map = open(&index)?;
        let mut meta = Vec::from(*MAGIC);
        meta.extend_from_slice(hash.as_bytes());
        meta.extend_from_slice(&size.to_le_bytes());
        meta.extend_from_slice(&CHUNK.to_le_bytes());
        let mut saved = [0u8; HEADER as usize];
        if map.read_exact(&mut saved).is_err() || saved.as_slice() != meta {
            map.set_len(0).map_err(|_| failed())?;
            map.rewind()
                .and_then(|_| map.write_all(&meta))
                .map_err(|_| failed())?;
        }
        let len = data.metadata().map_err(|_| failed())?.len();
        if len > size {
            data.set_len(0).map_err(|_| failed())?;
        }
        let mut block = vec![0u8; CHUNK as usize];
        let mut missing = Vec::new();
        let mut reused = 0;
        for i in 0..size.div_ceil(CHUNK) {
            let off = i * CHUNK;
            let n = (size - off).min(CHUNK);
            let mut digest = [0u8; 32];
            let recorded = map
                .seek(SeekFrom::Start(HEADER + i * 32))
                .and_then(|_| map.read_exact(&mut digest))
                .is_ok()
                && digest != [0; 32];
            if (recorded || legacy) && len <= size && off + n <= len {
                let piece = &mut block[..n as usize];
                data.seek(SeekFrom::Start(off))
                    .and_then(|_| data.read_exact(piece))
                    .map_err(|_| failed())?;
                let actual: [u8; 32] = Sha256::digest(&*piece).into();
                // Legacy contiguous prefixes have no map. They still require
                // the server's complete digest before any playback is allowed.
                if legacy {
                    map.seek(SeekFrom::Start(HEADER + i * 32))
                        .and_then(|_| map.write_all(&actual))
                        .map_err(|_| failed())?;
                }
                if legacy || actual == digest {
                    reused += n;
                    continue;
                }
            }
            missing.push(off);
        }
        Ok(Self {
            data,
            map,
            missing,
            reused,
        })
    }
    pub(super) fn save(&mut self, off: u64, bytes: &[u8]) -> Result<(), ApiError> {
        self.data
            .seek(SeekFrom::Start(off))
            .and_then(|_| self.data.write_all(bytes))
            .map_err(|_| failed())?;
        let digest = Sha256::digest(bytes);
        self.map
            .seek(SeekFrom::Start(HEADER + off / CHUNK * 32))
            .and_then(|_| self.map.write_all(&digest))
            .map_err(|_| failed())
    }
    pub(super) fn finish(self) -> Result<(), ApiError> {
        self.data
            .sync_all()
            .and_then(|_| self.map.sync_all())
            .map_err(|_| failed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn repair_only_the_corrupt_middle_block_and_check_final_digest() {
        let root = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), root.path().into());
        let id = format!("server:{}:sample", "a".repeat(64));
        let audio = path(&ctx, &id);
        fs::create_dir_all(base(&ctx)).unwrap();
        let raw: Vec<u8> = (0..2 * CHUNK + 123).map(|i| (i % 251) as u8).collect();
        let size = raw.len() as u64;
        let hash = format!("{:x}", Sha256::digest(&raw));
        let mut map = Blocks::load(&audio, size, &hash).unwrap();
        for (i, piece) in raw.chunks(CHUNK as usize).enumerate() {
            map.save(i as u64 * CHUNK, piece).unwrap();
        }
        map.finish().unwrap();
        let mut f = open(&audio.with_extension("part")).unwrap();
        f.seek(SeekFrom::Start(CHUNK + 15)).unwrap();
        f.write_all(b"corruption").unwrap();
        drop(f);
        let map = Blocks::load(&audio, size, &hash).unwrap();
        assert_eq!(map.missing, vec![CHUNK]);
        assert_eq!(map.reused, size - CHUNK);
        drop(map);
        core.replies.lock().unwrap().extend([
            ("server.fetch_catalog".into(),Outcome::Ok(json!(hash))),
            ("player.download_chunk".into(),Outcome::Ok(json!({"offset":CHUNK,"length":size,"data":STANDARD.encode(&raw[CHUNK as usize..2*CHUNK as usize])})))
        ]);
        transfer(
            &ctx,
            &id,
            size,
            &json!({"id":id,"size":size,"title":"Generated"}),
        )
        .await
        .unwrap();
        assert_eq!(fs::read(&audio).unwrap(), raw);
        assert!(!audio.with_extension("blocks").exists());
        let calls = core.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].params["offset"], CHUNK);
    }
    #[test]
    fn source_change_invalidates_all_blocks() {
        let root = tempfile::tempdir().unwrap();
        let audio = root.path().join("test");
        let mut map = Blocks::load(&audio, 8, &"a".repeat(64)).unwrap();
        map.save(0, b"original").unwrap();
        map.finish().unwrap();
        assert_eq!(
            Blocks::load(&audio, 8, &"b".repeat(64)).unwrap().missing,
            vec![0]
        );
    }
}
