use amp_engine_sdk::*;
use amp_genius_deep::Deep;
use serde_json::json;
use std::sync::Arc;
#[tokio::main]
async fn main() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("bench.wav");
    let mut writer = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for i in 0..44100 * 240 {
        let pulse = if i % 22050 < 200 { 8000. } else { 0. };
        let value = (pulse + 5000. * (i as f64 * std::f64::consts::TAU / 100.).sin()) as i16;
        writer.write_sample(value).unwrap();
        writer.write_sample(value).unwrap();
    }
    writer.finalize().unwrap();
    let core = Arc::new(FakeCore::default());
    core.replies
        .lock()
        .unwrap()
        .insert("library.song".into(), Outcome::Ok(json!({"path":path})));
    let ctx = core.ctx("deep".parse().unwrap(), root.path().into());
    let mut deep = Deep::default();
    let start = std::time::Instant::now();
    loop {
        let request = Request {
            id: 1,
            engine: "deep".parse().unwrap(),
            method: "analyze".into(),
            params: json!({"id":"bench"}),
            origin: Origin::Engine {
                engine: "genius".parse().unwrap(),
            },
        };
        match deep.handle(request, &ctx).await {
            Outcome::Ok(v) if v["pending"] == true => {
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
            Outcome::Ok(v) => {
                assert!(!v["bars"].as_array().unwrap().is_empty());
                break;
            }
            Outcome::Error(e) => panic!("{e:?}"),
        }
    }
    let elapsed = start.elapsed();
    println!("Deep four-minute stereo WAV: {elapsed:?}");
    assert!(elapsed.as_secs_f64() <= 20.);
}
