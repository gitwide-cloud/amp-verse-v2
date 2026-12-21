use amp_genius_quick::scan_file;
use std::time::Instant;

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("four-minute.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for n in 0..44_100 * 240 {
        let phase = std::f64::consts::TAU * n as f64 / 44100.;
        let click = if n % 22050 < 120 { 8500. } else { 0. };
        let chord = (phase * 220.).sin() + (phase * 261.63).sin() + (phase * 329.63).sin();
        for gain in [4500., 4900.] {
            wav.write_sample((gain * chord + click) as i16).unwrap();
        }
    }
    wav.finalize().unwrap();
    let start = Instant::now();
    let result = scan_file(&path, None).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(result["duration"], 240.0);
    assert!(result["fingerprint"].as_str().unwrap().len() > 16);
    println!(
        "quick.scan 240 s stereo PCM 44.1 kHz: {elapsed:?} including decode, hash and fingerprint"
    );
    assert!(elapsed.as_secs_f64() <= 1.5, "desktop budget exceeded");
}
