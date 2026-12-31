use super::*;
use sha2::{Digest, Sha256};
use std::{fs, sync::Arc};

// The simulated slow encoder occupies one of two global worker slots.
pub(super) static FIXTURE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn compact_bytes_are_seekable_and_download_stays_original() {
    let _slot = FIXTURE.lock().await;
    for opus in [false, true] {
        exercise_codec(opus).await;
    }
}

async fn exercise_codec(opus: bool) {
    let profile = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
    let tone = amp_pcm::tone();
    let source = fs::read(tone.path()).unwrap();
    fake.replies.lock().unwrap().insert(
        "library.song".into(),
        Outcome::Ok(json!({"path":tone.path(),"id":"fixture","title":"Track","artist":"Artist"})),
    );
    // Prepare the compact fixture without relying on debug encoder speed.
    compact::get(
        ctx.data_dir().join("stream-variants"),
        tone.path().to_owned(),
        None,
        opus,
        opus,
    )
    .await
    .unwrap();
    let mut first = json!({"id":"fixture","offset":0,"playback":true,"low_bandwidth":true});
    if opus {
        first["low_bandwidth"] = json!(false);
        first = super::super::gateway::music_route(first);
    }
    let (a, b) = tokio::join!(stream(&ctx, first.clone()), stream(&ctx, first.clone()));
    let reply = a.unwrap();
    assert_eq!(b.unwrap(), reply);
    let token = reply["variant"].as_str().unwrap();
    let codec = if opus { "opus" } else { "mp3" };
    assert!(token.starts_with(&format!("{codec}-")));
    if opus {
        for variant in ["original", "mp3-test"] {
            let pinned = super::super::gateway::music_route(
                json!({"id":"fixture","offset":500,"playback":true,"variant":variant}),
            );
            assert!(stream(&ctx, pinned).await.is_err());
        }
    }
    let direct = stream(
        &ctx,
        json!({"id":"fixture","offset":0,"playback":true,"low_bandwidth":false,"accept_opus":true}),
    )
    .await
    .unwrap();
    assert_eq!(direct["variant"], "original");
    assert_eq!(reply["track"], json!({"title":"Track","artist":"Artist"}));
    assert_eq!(direct["track"], reply["track"]);
    let bytes = STANDARD.decode(reply["data"].as_str().unwrap()).unwrap();
    assert!(bytes.len() < source.len());
    assert_eq!(reply["length"], bytes.len());
    let saved = profile.path().join(format!("check.{codec}"));
    fs::write(&saved, &bytes).unwrap();
    let samples = amp_pcm::decode(&saved).unwrap();
    assert!((94000..106000).contains(&samples.len()));
    assert!(samples.iter().any(|s| s.abs() > 0.1));
    let read = |variant: &str| {
        stream(
            &ctx,
            json!({"id":"fixture","offset":500,"playback":true,"variant":variant}),
        )
    };
    let seek = read(token).await.unwrap();
    assert_eq!(seek["variant"], token);
    assert_eq!(seek["data"], STANDARD.encode(&bytes[500..]));
    assert!(read("mp3-not-a-key").await.is_err());
    assert!(read(&format!("mp3-{}", "0".repeat(64))).await.is_err());
    let legacy = stream(&ctx, json!({"id":"fixture","offset":500,"playback":true}))
        .await
        .unwrap();
    assert_eq!(legacy["variant"], "original");
    assert_eq!(legacy["data"], STANDARD.encode(&source[500..]));
    assert_eq!(read("original").await.unwrap(), legacy);

    let original = stream(
        &ctx,
        json!({"id":"fixture","offset":0,"variant":token,"bytes":1}),
    )
    .await
    .unwrap();
    assert_eq!(original["length"], source.len());
    assert_eq!(original["data"], STANDARD.encode(&source));
    assert!(original.get("variant").is_none());
    let hash = stream(
        &ctx,
        json!({"id":"fixture","sha256":true,"playback":true,"variant":token}),
    )
    .await
    .unwrap();
    assert_eq!(hash, format!("{:x}", Sha256::digest(&source)));
    assert_eq!(fs::read(tone.path()).unwrap(), source);

    // A newly denied song cannot be recovered via the cache or its token.
    fake.replies
        .lock()
        .unwrap()
        .insert("library.song".into(), Outcome::Error(denied()));
    assert_eq!(read(token).await.unwrap_err().code, ErrorCode::Denied);
}

#[tokio::test]
async fn source_smaller_than_target_and_unsupported_input_stay_original() {
    let profile = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
    let tone = amp_pcm::tone();
    let mut wav = fs::read(tone.path()).unwrap();
    // The same mono PCM payload at 4 kHz is 64 kbps.
    wav[24..28].copy_from_slice(&4000u32.to_le_bytes());
    wav[28..32].copy_from_slice(&8000u32.to_le_bytes());
    for bytes in [&wav[..], b"unrecognized".as_slice()] {
        fs::write(tone.path(), bytes).unwrap();
        let selected = select(&ctx, json!({"path":tone.path(),"low_bandwidth":true}))
            .await
            .unwrap();
        assert_eq!(selected["variant"], "original");
        assert_eq!(selected["path"], json!(tone.path()));
        if bytes == b"unrecognized" {
            assert!(
                select(&ctx, json!({"path":tone.path(),"require_opus":true}))
                    .await
                    .is_err()
            );
        }
    }
}

#[tokio::test]
async fn stream_chunk_size_has_floor_and_ceiling() {
    let profile = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCore::default());
    let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
    let path = profile.path().join("fixture");
    fs::write(&path, vec![0u8; 300000]).unwrap();
    fake.replies
        .lock()
        .unwrap()
        .insert("library.song".into(), Outcome::Ok(json!({"path":path})));
    for (requested, expected) in [(1, 16384), (32768, 32768), (999999, 262144)] {
        let result=stream(&ctx,json!({"id":"fixture","offset":0,"bytes":requested,"playback":true,"variant":"original"})).await.unwrap();
        assert_eq!(
            STANDARD
                .decode(result["data"].as_str().unwrap())
                .unwrap()
                .len(),
            expected
        );
        assert_eq!(result["length"], 300000);
    }
}
