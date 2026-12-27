//! Project Genius fields at read time so old scans need no sidecar rewrite.
use amp_library_data::Preparation;
use serde_json::Value;

pub(super) type Pad = (u16, f64, String, String);

pub(super) fn pads(p: &Preparation) -> Vec<Pad> {
    let mut pads = Vec::new();
    for c in p.manual_cues.iter().chain(&p.cues) {
        if let Some(n @ 1..=7) = c.number {
            pads.push((n, c.seconds, c.kind.clone(), c.label.clone()));
        }
    }
    let g = p.extensions.get("genius").unwrap_or(&Value::Null);
    let duration = g["duration"]["value"]
        .as_f64()
        .or_else(|| p.analysis.as_ref().map(|a| a.duration))
        .or_else(|| g["sections"]["value"].as_array()?.last()?["end"].as_f64())
        .or_else(|| {
            p.extensions.get("audio_id")?["duration_ms"]
                .as_f64()
                .map(|n| n / 1000.)
        });
    let start = p.cue_in;
    let Some(end) = duration
        .map(|d| d.min(p.cue_out.unwrap_or(d)))
        .filter(|d| *d > start)
    else {
        if start > 0. {
            pads.push((0, start, "intro".into(), "Intro".into()));
        }
        return pads;
    };
    let span = end - start;
    let sections = g["sections"]["value"].as_array();
    let mut next = end;
    // Work backwards from the drop. Leave space for earlier pads on short clips.
    for (n, label, fraction) in [
        (3, "Drop", 0.5),
        (2, "Build", 0.375),
        (1, "Verse", 0.125),
        (0, "Intro", 0.),
    ] {
        let kind = label.to_lowercase();
        if pads
            .iter()
            .any(|c| n != 0 && (c.2.eq_ignore_ascii_case(label) || c.3.eq_ignore_ascii_case(label)))
        {
            continue;
        }
        // A custom pad keeps its position. Use an empty pad for the displaced section.
        let Some(slot) = std::iter::once(n)
            .chain(4..=7)
            .find(|slot| !pads.iter().any(|c| c.0 == *slot))
        else {
            continue;
        };
        let min = start + span * f64::from(n) / 100.;
        let valid = |t: f64| t >= min && t < next;
        let at = if n == 0 {
            start
        } else {
            let target = (start + fraction * span).min((min + next) / 2.);
            sections
                .into_iter()
                .flatten()
                .filter(|s| {
                    s["label"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case(label))
                })
                .filter_map(|s| s["start"].as_f64())
                .find(|&t| valid(t))
                .unwrap_or_else(|| {
                    let Some(bpm) = p.bpm.filter(|b| *b > 0.) else {
                        return target;
                    };
                    let bar = 240. / bpm;
                    let offset = p.beat_offset.unwrap_or(start);
                    let snapped = offset + ((target - offset) / bar).round() * bar;
                    if valid(snapped) { snapped } else { target }
                })
        };
        pads.push((slot, at, kind, label.into()));
        next = at;
    }
    pads.sort_by_key(|c| c.0);
    pads
}

#[test]
fn old_scans_get_four_pads_and_preserve_manual_slots() {
    use serde_json::json;
    let mut p = Preparation::default();
    assert!(pads(&p).is_empty());
    p.extensions.insert(
        "genius".into(),
        json!({"duration":{"value":120},"sections":{"value":[{"label":"drop","start":68}]}}),
    );
    let basic = pads(&p);
    assert_eq!(
        basic.iter().map(|c| c.3.as_str()).collect::<Vec<_>>(),
        ["Intro", "Verse", "Build", "Drop"]
    );
    assert!(basic.windows(2).all(|w| w[0].1 < w[1].1));
    assert_eq!(basic[3].1, 68.);
    p.manual_cues.push(amp_library_data::preparation::Cue {
        number: Some(2),
        seconds: 17.,
        label: "Mine".into(),
        ..Default::default()
    });
    assert_eq!(pads(&p)[2], (2, 17., String::new(), "Mine".into()));
    assert_eq!(pads(&p).len(), 5);
    assert_eq!(pads(&p)[4].3, "Build");
}
