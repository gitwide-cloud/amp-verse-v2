use super::*;
use amp_library_data::{
    Preparation, edm_sections,
    energy_profile::{self, Profile},
    functional_sections::{Label, Section},
    hype_sections,
};
use grid::{Grid, HOP};
struct Bar {
    start: f64,
    end: f64,
    energy: f64,
    loudness: f64,
    vocal: bool,
    signature: [f64; 22],
}
fn bar_features(pcm: &[f32], grid: &Grid, cancel: &AtomicBool) -> Result<Vec<Bar>, String> {
    let duration = pcm.len() as f64 / RATE;
    let mut starts = grid.downbeats.clone();
    if starts.is_empty() {
        starts.push(0.);
    }
    let mut analyzer = chroma_engine::Analyzer::new();
    let mut bars = Vec::new();
    let mut peak = 1e-8f64;
    for (i, &start) in starts.iter().enumerate() {
        check(cancel)?;
        let end = starts.get(i + 1).copied().unwrap_or(duration);
        let first = (start * RATE).round() as usize;
        let last = ((end * RATE).round() as usize).min(pcm.len());
        let clip = &pcm[first..last];
        let frames = &grid.frames[first / HOP..last.div_ceil(HOP)];
        let mut chroma = [0.; 12];
        let mut signature = [0.; 22];
        for block in clip.chunks(FFT) {
            analyzer.accumulate(block, &mut chroma);
            signature[18] += analyzer.brightness();
            signature[19] += analyzer.band_weight(30., 150.);
            signature[20] += analyzer.flux();
        }
        let norm = chroma.iter().sum::<f64>().max(1e-10);
        signature[..12].copy_from_slice(&chroma.map(|x| x / norm));
        for frame in frames {
            for (x, m) in signature[12..18].iter_mut().zip(frame.mfcc) {
                *x += m / frames.len() as f64;
            }
        }
        for x in &mut signature[18..21] {
            *x /= clip.len().div_ceil(FFT) as f64;
        }
        let energy =
            (clip.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / clip.len() as f64).sqrt();
        peak = peak.max(energy);
        let mut meter = ebur128::EbuR128::new(1, RATE as u32, ebur128::Mode::I)
            .map_err(|_| "Loudness unavailable")?;
        meter
            .add_frames_f32(clip)
            .map_err(|_| "Loudness unavailable")?;
        let loudness = meter.loudness_global().ok().filter(|l| l.is_finite());
        let vocal = frames.iter().filter(|f| f.vocal).count() * 3 > frames.len();
        bars.push(Bar {
            start,
            end,
            signature,
            energy,
            loudness: loudness.unwrap_or(-120.),
            vocal,
        });
    }
    for b in &mut bars {
        b.energy /= peak;
        b.signature[21] = b.energy;
    }
    Ok(bars)
}
// Only the local checkerboard around the diagonal is needed for Foote novelty.
fn novelty(bars: &[Bar], at: usize) -> f64 {
    let radius = 4.min(at).min(bars.len() - at);
    let mut value = 0.;
    for i in at - radius..at + radius {
        for j in at - radius..at + radius {
            let distance = bars[i]
                .signature
                .iter()
                .zip(bars[j].signature)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>();
            let similarity = (-distance * 3.).exp();
            value += if (i < at) == (j < at) {
                similarity
            } else {
                -similarity
            };
        }
    }
    value / (2 * radius * radius) as f64
}
fn boundaries(bars: &[Bar]) -> Vec<usize> {
    let mut out = vec![0];
    for i in (8..bars.len().saturating_sub(3)).step_by(8) {
        if novelty(bars, i) > 0.022 || i - out.last().unwrap() >= 32 {
            out.push(i);
        }
    }
    out.push(bars.len());
    out
}
fn structure(bars: &[Bar], cuts: &[usize], grid: &Grid, duration: f64) -> Result<Profile, String> {
    let mut curve = vec![];
    let mut onsets = vec![];
    let mut high = vec![];
    let mut low = vec![];
    let mut bar = 0;
    for i in 0..duration.ceil() as usize {
        while bar + 1 < bars.len() && bars[bar].end <= i as f64 + 0.5 {
            bar += 1;
        }
        curve.push(bars[bar].energy);
        let frames =
            &grid.frames[(i * 11025 / HOP)..((i + 1) * 11025 / HOP).min(grid.frames.len())];
        onsets.push(frames.iter().map(|f| f.flux).sum::<f64>());
        high.push(frames.iter().map(|f| f.high).sum::<f64>());
        low.push(frames.iter().map(|f| f.low).sum::<f64>());
    }
    for array in [&mut onsets, &mut high, &mut low] {
        let max = array.iter().copied().fold(1e-9, f64::max);
        for x in array {
            *x /= max;
        }
    }
    let base = Profile {
        version: 2,
        duration,
        step: 1.,
        curve,
        sections: vec![],
    };
    let mut sections = vec![];
    for pair in cuts.windows(2) {
        let (i, j) = (pair[0], pair[1]);
        let energy = bars[i..j].iter().map(|b| b.energy).sum::<f64>() / (j - i) as f64;
        let label = if i == 0 {
            Label::Intro
        } else if j == bars.len() {
            Label::Outro
        } else if energy < 0.4 {
            Label::Break
        } else {
            Label::Verse
        };
        sections.push(Section {
            start: if i == 0 { 0. } else { bars[i].start },
            end: bars[j - 1].end,
            label,
            bars: Some((j - i) as u32),
            start_bar: Some(i as u32 + 1),
            confidence: if i == 0 {
                grid.confidence
            } else {
                novelty(bars, i).clamp(0., 1.)
            },
            source: "heuristic".into(),
        });
    }
    let profile = energy_profile::with_sections(&base, &sections)?;
    edm_sections::annotate(
        &profile,
        Some(
            &json!({"method":energy_profile::ACTIVITY_METHOD,"step":1.,"onset_activity":onsets,"high_onset_activity":high,"low_weight":low}),
        ),
    )
}
fn candidates(
    bars: &[Bar],
    cuts: &[usize],
    timeline: &[windows::Segment],
    args: &Value,
    exit: bool,
) -> Vec<Value> {
    let weights =
        serde_json::from_value::<[f64; 4]>(args["weights"].clone()).unwrap_or([2., 1., 1., 1.]);
    let target = args["quick"]["energy"].as_f64().unwrap_or(5.) / 10.;
    let key = args["quick"]["key"].as_str();
    let mut out = vec![];
    let anchor = if exit { cuts[cuts.len() - 2] } else { 0 };
    for (i, b) in bars.iter().enumerate() {
        if !exit && i > bars.len() / 2 || exit && i < anchor.min(bars.len() / 2) {
            continue;
        }
        let phrase = if i == anchor {
            1.
        } else if cuts.contains(&i) {
            0.65
        } else if i.is_multiple_of(8) {
            0.4
        } else {
            0.
        };
        let local = timeline
            .iter()
            .find(|s| s.start <= b.start && b.start < s.end)
            .and_then(|s| s.state)
            .map(|k| keys::spelling(k).1);
        let fit = match (key, local.as_deref()) {
            (Some(a), Some(b)) => f64::from(a == b),
            _ => 0.5,
        };
        let features = [
            phrase,
            if b.vocal { 0. } else { 1. },
            1. - (target - b.energy).abs(),
            fit,
        ];
        let score = features
            .iter()
            .zip(weights)
            .map(|(x, w)| x * w)
            .sum::<f64>();
        out.push((
            score,
            json!({"bar":i+1,"seconds":b.start,"features":features,"score":score}),
        ));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().take(16).map(|(_, v)| v).collect()
}
pub fn analyze(pcm: &[f32], grid: Grid, args: &Value, cancel: &AtomicBool) -> Analysis {
    // The beat grid is usable even when optional section or key-window analysis fails.
    details(pcm, &grid, args, cancel).or_else(|_| {
        check(cancel)?;
        Ok(
            json!({"bpm":grid.bpm,"beats":grid.beats,"downbeats":grid.downbeats,
            "drift_bpm":grid.drift,"confidence":grid.confidence}),
        )
    })
}
fn details(pcm: &[f32], grid: &Grid, args: &Value, cancel: &AtomicBool) -> Analysis {
    let bars = bar_features(pcm, grid, cancel)?;
    let cuts = boundaries(&bars);
    let duration = pcm.len() as f64 / RATE;
    let profile = structure(&bars, &cuts, grid, duration)?;
    check(cancel)?;
    let phrases: Vec<_> = profile.sections.iter().map(|s| s.start).collect();
    let mut prep = Preparation {
        bpm: Some(grid.bpm),
        ..Default::default()
    };
    prep.extensions
        .insert(energy_profile::FIELD.into(), json!(profile));
    let hype = hype_sections::entry(&prep);
    let frames = || {
        bars.iter()
            .map(|b| (b.start, std::array::from_fn(|i| b.signature[i])))
    };
    let timeline = windows::build(frames(), duration, Some(grid.bpm), &phrases)?;
    let section_keys = windows::sections(frames(), duration, &phrases)?;
    let keys: Vec<_> = timeline
        .iter()
        .map(|s| {
            json!({
                "start":s.start, "end":s.end,
                "key":s.state.map(|k|keys::spelling(k).1),
                "confidence":s.confidence
            })
        })
        .collect();
    let mut sections = vec![];
    for (i, s) in profile.sections.iter().enumerate() {
        let first = cuts[i];
        let last = cuts[i + 1] - 1;
        let label = if i == 0 {
            "intro"
        } else if i + 1 == profile.sections.len() {
            "outro"
        } else if let Some(a) = &s.annotation {
            match a.label {
                edm_sections::Hint::Drop => "drop",
                _ => "build",
            }
        } else if bars[last].energy - bars[first].energy >= 0.12
            && profile.sections[i + 1].energy >= 0.65
        {
            "build"
        } else if s.energy >= 0.65
            && (s.energy - profile.sections[i - 1].energy > 0.18
                || hype.is_some_and(|t| (t - s.start).abs() < 2.))
        {
            "drop"
        } else if s.label == Some(Label::Break) {
            "break"
        } else {
            "verse"
        };
        sections.push(json!({
            "start":s.start,"end":s.end,"label":label,
            "bars":s.bars,"start_bar":s.start_bar,"energy":s.energy,
            "key":section_keys[i].state.map(|k|keys::spelling(k).1)
        }));
    }
    let signature: [f64; 22] = std::array::from_fn(|j| {
        bars.iter().map(|b| b.signature[j]).sum::<f64>() / bars.len() as f64
    });
    let mut pattern = [0.; 64];
    for (i, beat) in grid.beats.iter().enumerate() {
        let j = (*beat * RATE / HOP as f64).round() as usize;
        let end = grid.beats.get(i + 1).map_or(grid.frames.len(), |t| {
            (t * RATE / HOP as f64).round() as usize
        });
        for (offset, frame) in grid.frames[j..end].iter().enumerate() {
            pattern[(i % 16) * 4 + offset * 4 / (end - j)] += frame.flux;
        }
    }
    let avg = pattern.iter().sum::<f64>() / 64.;
    let hash = pattern
        .iter()
        .fold(0u64, |v, &x| (v << 1) | u64::from(x > avg));
    let mix_in = candidates(&bars, &cuts, &timeline, args, false);
    let mix_out = candidates(&bars, &cuts, &timeline, args, true);
    let bars: Vec<_> = bars
        .iter()
        .map(|b| {
            json!({
                "start":b.start,"end":b.end,"energy":b.energy,
                "loudness":b.loudness,"vocal_likely":b.vocal,"onset":b.signature[20]
            })
        })
        .collect();
    Ok(json!({
        "bpm":grid.bpm,"beats":grid.beats,"downbeats":grid.downbeats,
        "phrases":phrases,"sections":sections,"energy_profile":profile,
        "hype_entry":hype,"key_timeline":keys,"bars":bars,
        "signature":signature,"drum_hash":format!("{hash:016x}"),
        "mix_in":mix_in,"mix_out":mix_out,"confidence":grid.confidence,
        "drift_bpm":grid.drift,"key":keys::estimate(&std::array::from_fn(|i|signature[i])).1
    }))
}

#[test]
fn mix_feedback_changes_ranking() {
    let bars: Vec<_> = (0..16)
        .map(|i| Bar {
            start: i as f64,
            end: (i + 1) as f64,
            energy: 0.5,
            loudness: -14.,
            vocal: false,
            signature: [0.; 22],
        })
        .collect();
    let rank = |w: f64| {
        candidates(
            &bars,
            &[0, 8, 16],
            &[],
            &json!({"weights":[w,1.,1.,1.]}),
            true,
        )
    };
    assert_eq!(rank(1.)[0]["bar"], 9);
    assert_ne!(rank(-1.)[0]["bar"], 9);
}
