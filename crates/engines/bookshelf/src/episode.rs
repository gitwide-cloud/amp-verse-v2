//! Optional handoff after a local speech job. Never send book paths, words or metadata.
use super::*;

fn payload(track: &V, until: f64, segments: &[V]) -> Option<V> {
    let path = Path::new(track["path"].as_str()?);
    let id = path.file_stem()?.to_str()?;
    if id.len() != 64
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || !path.parent()?.ends_with("engines/podcasts/downloads")
        || !matches!(
            path.extension()?.to_str()?,
            "mp3" | "m4a" | "ogg" | "opus" | "wav" | "flac" | "aac"
        )
    {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || track["bytes"].as_u64()? != meta.len()
        || !path
            .canonicalize()
            .ok()?
            .parent()?
            .ends_with("engines/podcasts/downloads")
    {
        return None;
    }
    let from = track["start"].as_f64()?;
    let mut cues = vec![];
    for s in
        &segments[segments.partition_point(|s| s["start"].as_f64().is_some_and(|t| t < from))..]
    {
        let start = s["start"].as_f64()?;
        if start >= until {
            break;
        }
        // Do not leak a sentence spanning two files of a grouped recording.
        if s["end"].as_f64()? > until {
            continue;
        }
        if cues.len() == 10000 {
            return None;
        }
        cues.push(json!({"start":start-from,"text":s["text"].as_str()?}));
    }
    if cues.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    let mut file = std::fs::File::open(path).ok()?;
    if std::io::copy(&mut file, &mut hash).ok()? != meta.len() {
        return None;
    }
    let p = json!({"episode":id,"sha256":format!("{:x}",hash.finalize()),"cues":cues});
    (serde_json::to_vec(&p).ok()?.len() <= 900 * 1024).then_some(p)
}

pub(super) fn publish(
    runtime: &tokio::runtime::Handle,
    ctx: &Ctx,
    tracks: &[V],
    duration: f64,
    segments: &[V],
) {
    for (i, track) in tracks.iter().enumerate() {
        let end = tracks
            .get(i + 1)
            .map_or(Some(duration), |next| next["start"].as_f64());
        if let Some(params) = end.and_then(|end| payload(track, end, segments)) {
            let ctx = ctx.clone();
            runtime.spawn(async move {
                let _ = ctx.ask("podcasts", podcast_cues::METHOD, params).await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn podcast_handoff_keeps_only_exact_episode_cues() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("engines/podcasts/downloads");
        std::fs::create_dir_all(&folder).unwrap();
        let id = "a".repeat(64);
        let path = folder.join(format!("{id}.wav"));
        std::fs::write(&path, b"fixture").unwrap();
        let track = json!({"path":path,"start":30.,"bytes":7});
        let segments = vec![
            json!({"start":22,"end":32,"text":"previous"}),
            json!({"start":31,"end":35,"text":"sponsored by","words":["private"]}),
            json!({"start":45,"end":52,"text":"adjacent"}),
        ];
        let expected = json!({"episode":id,"sha256":format!("{:x}",Sha256::digest(b"fixture")),
           "cues":[{"start":1.,"text":"sponsored by"}]});
        assert_eq!(payload(&track, 50., &segments), Some(expected.clone()));
        let mut other = track.clone();
        other["path"] = json!(temp.path().join(format!("{id}.wav")));
        std::fs::write(temp.path().join(format!("{id}.wav")), b"fixture").unwrap();
        assert!(payload(&other, 50., &segments).is_none());
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("bookshelf".parse().unwrap(), temp.path().join("profile"));
        publish(
            &tokio::runtime::Handle::current(),
            &ctx,
            &[track],
            50.,
            &segments,
        );
        tokio::task::yield_now().await;
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].params, expected);
        assert_eq!(calls[0].method, "transcript_ready");
        assert_eq!(calls[0].engine.as_str(), "podcasts");
    }
}
