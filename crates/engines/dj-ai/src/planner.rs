//! Session-only ranking. No playlist changes and no speculative deck operations.
use amp_dj_policy::{
    EnergyStyle, Handoff, RequestedTiming, TrackTiming, key_code, pair_cost, plan_transition,
    style_energy_target,
};
use serde_json::{Value, json};

fn number(song: &Value, key: &str) -> Option<f64> {
    song[key]
        .as_f64()
        .or_else(|| song["preparation"][key].as_f64())
        .filter(|v| *v >= 0.)
}

pub(super) fn cost(from: &Value, to: &Value, target: f64) -> f64 {
    let bpm = |s: &Value| number(s, "bpm").unwrap_or(0.);
    let level = |s: &Value| number(s, "energy").map_or(-1., |n| (n - 1.) / 9.);
    let key = |s: &Value| {
        key_code(
            s["key"]
                .as_str()
                .or_else(|| s["preparation"]["key"].as_str())
                .unwrap_or(""),
        )
    };
    pair_cost(
        bpm(from),
        bpm(to),
        level(from),
        level(to),
        target,
        key(from),
        key(to),
    )
}

fn first(song: &Value, events: &str) -> Option<f64> {
    song[events][0].as_f64().filter(|n| *n >= 0.)
}

fn timing(song: &Value) -> TrackTiming {
    let bar_anchor = first(song, "downbeats");
    TrackTiming {
        bpm: number(song, "bpm"),
        tempo_confidence: number(song, "confidence")
            .or_else(|| number(song, "bpm_confidence"))
            .unwrap_or(0.),
        reviewed: song["manual_override"] == true,
        beat_offset: first(song, "beats").or(bar_anchor),
        bar_anchor,
        phrase_anchor: first(song, "phrases"),
        rhythm_stable: None,
        rhythm_windows: 0,
        stems_loaded: false,
    }
}

fn end(song: &Value) -> f64 {
    // Future playlist rows may have no duration until the deck loads.
    let duration = number(song, "duration").filter(|v| *v > 0.).unwrap_or(180.);
    number(song, "cue_out")
        .filter(|v| *v > 0.)
        .unwrap_or(duration)
        .min(duration)
}

fn candidate(song: &Value, field: &str, low: f64, high: f64) -> Option<f64> {
    song[field]
        .as_array()?
        .iter()
        .filter_map(|v| v["seconds"].as_f64())
        .find(|s| *s >= low && *s <= high)
}

fn drop_at(song: &Value) -> Option<f64> {
    let start = number(song, "cue_in").unwrap_or(0.);
    let end = end(song);
    song["dj_pads"]
        .as_array()?
        .iter()
        .filter(|p| {
            [2, 3].iter().any(|&i: &usize| {
                p[i].as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case("drop"))
            })
        })
        .filter_map(|p| p[1].as_f64())
        .filter(|&at| at >= start && at + 4. < end)
        .min_by(f64::total_cmp)
}

pub(super) fn festival_opening(song: &Value) -> Option<f64> {
    let bar = 240. / number(song, "bpm").unwrap_or(120.).clamp(60., 200.);
    Some((drop_at(song)? - bar).max(number(song, "cue_in").unwrap_or(0.)))
}

fn transition(from: &Value, to: &Value, style: &str) -> Value {
    let festival = style == "festival";
    let exit = end(from);
    let position = number(from, "position").unwrap_or(0.).min(exit);
    let in_end = end(to);
    let cue = number(to, "cue_in").unwrap_or(0.).min(in_end);
    let safe = first(from, "downbeats").is_none() || first(to, "downbeats").is_none();
    // Festival brings the incoming drop up to full volume at a phrase boundary.
    let drop = matches!(style, "festival" | "hype")
        .then(|| drop_at(to))
        .flatten();
    let requested = if drop.is_some() {
        (240. / number(to, "bpm").unwrap_or(120.)).clamp(1., 2.5)
    } else {
        match style {
            "chill" => 8.,
            "mashup" => 10.,
            "hype" if !safe => 1.,
            "basic" => 5.,
            _ if safe => 2.,
            _ => 4.,
        }
    };
    let entry = if let Some(at) = drop {
        (at - requested).max(cue)
    } else if style == "basic" || safe || cue > 0. {
        cue
    } else {
        candidate(to, "mix_in", 0., in_end - requested).unwrap_or(cue)
    };
    // Finish the incoming fade before the next vocal, build or drop when possible.
    let room = to["dj_pads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|pad| matches!(pad[2].as_str(), Some("verse" | "build" | "drop")))
        .filter_map(|pad| pad[1].as_f64())
        .map(|at| at - entry)
        .filter(|seconds| *seconds >= 0.5)
        .fold(requested, f64::min);
    // Reserve the second half of a short clip for its own outgoing fade.
    let fade = room
        .min((in_end - entry).max(0.) * 0.5)
        .min(exit - position);
    // v1 launch_before_exit leaves 150 ms of decoder tail, and avoids late launches.
    let latest = (exit - fade - 0.15).max(position);
    let earliest = position + 0.02;
    let phrase = if festival || style == "hype" {
        let bar = 240. / number(from, "bpm").unwrap_or(120.).clamp(60., 200.);
        let start = drop_at(from).unwrap_or_else(|| number(from, "cue_in").unwrap_or(0.));
        let minimum = if festival { 16. } else { 24. };
        let bars = (((position + fade + 2. - start) / (8. * bar)).ceil() * 8.).max(minimum);
        Some(start + bars * bar - fade).filter(|&at| at >= earliest && at <= latest)
    } else {
        None
    };
    let at = if let Some(at) = phrase {
        at
    } else if safe || style == "basic" {
        latest
    } else {
        candidate(from, "mix_out", earliest, latest)
            .or_else(|| {
                from["downbeats"]
                    .as_array()?
                    .iter()
                    .rev()
                    .filter_map(Value::as_f64)
                    .find(|s| *s >= earliest && *s <= latest)
            })
            .unwrap_or(latest)
    };
    let decision = plan_transition(
        timing(from),
        timing(to),
        if safe {
            RequestedTiming::Immediate
        } else {
            RequestedTiming::Bar
        },
        Handoff::Fade,
        1.,
        0.16,
        fade,
        exit - at,
    );
    let mut item = json!({"song":to["id"],"at_seconds":at,"duration":decision.effective_fade.min(fade),
        "cue_seconds":entry,"safe_mode":safe,"decision":decision});
    if let Some(id) = to["request"].as_str() {
        item["request"] = json!(id);
    }
    item
}

pub(crate) fn plan(
    current: &Value,
    upcoming: &[Value],
    requests: &[Value],
    energy_style: &str,
) -> Vec<Value> {
    let style = match energy_style {
        "hype" | "festival" => EnergyStyle::Hype,
        "chill" => EnergyStyle::Chill,
        _ => EnergyStyle::Steady,
    };
    let mut pending: Vec<_> = requests
        .iter()
        .filter(|s| s["id"].is_string() && s["request"].is_string())
        .collect();
    let mut queue = upcoming.iter().filter(|s| s["id"].is_string()).peekable();
    let mut from = current;
    let mut result = Vec::new();
    for slot in 0..super::intro::LOOKAHEAD {
        let target =
            style_energy_target(style, slot as f64 / (super::intro::LOOKAHEAD - 1) as f64).unwrap();
        let best = pending
            .iter()
            .position(|s| s["play_next"] == true)
            .or_else(|| {
                let (i, request) = pending.iter().enumerate().min_by(|(_, a), (_, b)| {
                    cost(from, a, target).total_cmp(&cost(from, b, target))
                })?;
                queue
                    .peek()
                    .is_none_or(|next| cost(from, request, target) <= cost(from, next, target))
                    .then_some(i)
            });
        let next = if let Some(i) = best {
            pending.remove(i)
        } else if let Some(track) = queue.next() {
            track
        } else {
            break;
        };
        result.push(transition(from, next, energy_style));
        from = next;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn song(id: &str) -> Value {
        json!({"id":id,"bpm":120.,"energy":5.,"key":"8A","duration":120.})
    }
    fn request(id: &str) -> Value {
        let mut s = song(id);
        s["request"] = json!(format!("guest-{id}"));
        s
    }

    #[test]
    fn compatible_request_fits_before_next_without_reordering_playlist() {
        let current = song("current");
        let mut other_key = request("key");
        other_key["key"] = json!("2B");
        let mut other_bpm = request("tempo");
        other_bpm["bpm"] = json!(149.);
        let mut other_energy = request("energy");
        other_energy["energy"] = json!(10.);
        let playlist = [song("one"), song("two"), song("three")];
        let result = plan(
            &current,
            &playlist,
            &[other_key, other_bpm, other_energy, request("good")],
            "steady",
        );
        assert_eq!(result.len(), 7);
        assert_eq!(result[3]["song"], "three");
        assert_eq!(result[0]["request"], "guest-good");
        assert_eq!(result[1]["song"], "one");
        assert_eq!(result[2]["song"], "two");
        assert!(result[1].get("request").is_none());
    }

    #[test]
    fn host_priority_and_quick_only_safe_fade_with_empty_playlist() {
        let mut forced = request("force");
        forced["energy"] = json!(1.);
        forced["play_next"] = json!(true);
        let result = plan(&song("current"), &[], &[request("good"), forced], "hype");
        assert_eq!(result.len(), 2);
        assert_eq!(result[0]["request"], "guest-force");
        assert_eq!(result[1]["request"], "guest-good");
        assert_eq!(result[0]["safe_mode"], true);
        assert_eq!(result[0]["duration"], 2.);
        assert_eq!(result[0]["decision"]["handoff"], "Fade");
    }

    #[test]
    fn festival_hits_the_drop_and_leaves_after_sixteen_bars() {
        let mut a = song("out");
        a["dj_pads"] = json!([[3, 32., "drop", "Drop"]]);
        let mut b = song("in");
        b["dj_pads"] = json!([[3, 44., "drop", "Drop"]]);
        assert_eq!(festival_opening(&a), Some(30.));
        let t = &plan(&a, &[b.clone()], &[], "festival")[0];
        assert_eq!(t["cue_seconds"], 42.);
        assert_eq!(t["at_seconds"], 62.);
        assert_eq!(t["duration"], 2.);
        assert_eq!(transition(&a, &b, "steady")["cue_seconds"], 0.);
        a["position"] = json!(75.);
        assert!(
            transition(&a, &b, "festival")["at_seconds"]
                .as_f64()
                .unwrap()
                > 75.
        );
    }
    #[test]
    fn distinct_styles_with_only_phone_metadata() {
        let a = song("a");
        let b = song("b");
        for (style, fade) in [
            ("chill", 8.),
            ("mashup", 10.),
            ("hype", 2.),
            ("basic", 5.),
            ("steady", 2.),
        ] {
            let t = transition(&a, &b, style);
            assert_eq!(t["duration"], fade, "{style}");
        }
        assert!(
            transition(&a, &b, "festival")["at_seconds"]
                .as_f64()
                .unwrap()
                < 33.
        );
    }
    #[test]
    fn pad_limits_incoming_fade() {
        let mut incoming = song("incoming");
        incoming["dj_pads"] = json!([[1, 1.5, "verse", "Verse"], [2, 9.0, "build", "Build"]]);
        assert_eq!(
            transition(&song("out"), &incoming, "steady")["duration"],
            1.5
        );
    }

    #[test]
    fn short_intro_leaves_time_for_the_following_transition() {
        let mut clip = song("short");
        clip["duration"] = json!(3.);
        clip["cue_in"] = json!(1.);
        let t = transition(&song("long"), &clip, "steady");
        assert_eq!(t["duration"], 1.);
        assert_eq!(t["cue_seconds"], 1.);
    }

    #[test]
    fn ranked_observed_points_respect_cues_and_skip_elapsed_exits() {
        let mut a = song("a");
        let mut b = song("b");
        for s in [&mut a, &mut b] {
            s["downbeats"] = json!([0., 2., 4., 6., 90., 96., 112.]);
            s["confidence"] = json!(0.95);
        }
        a["position"] = json!(92.);
        a["mix_out"] = json!([{"seconds":90.},{"seconds":96.}]);
        b["mix_in"] = json!([{"seconds":6.}]);
        let t = transition(&a, &b, "steady");
        assert_eq!(t["at_seconds"], 96.);
        assert_eq!(t["cue_seconds"], 6.);
        assert_eq!(t["safe_mode"], false);
        assert_eq!(t["decision"]["tier"], "T1BarLocked");
        b["preparation"] = json!({"cue_in":2.});
        a["preparation"] = json!({"cue_out":100.});
        a["position"] = json!(99.);
        let t = transition(&a, &b, "steady");
        assert_eq!(t["cue_seconds"], 2.);
        assert!(t["at_seconds"].as_f64().unwrap() + t["duration"].as_f64().unwrap() <= 100.);
    }
}
