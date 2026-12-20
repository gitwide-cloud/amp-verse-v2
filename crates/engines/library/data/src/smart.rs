//! Deterministic preparation-based ordering shared by desktop and server consumers.
use crate::Preparation;
pub fn energy(p: &Preparation) -> Option<f64> {
    let value = |key: &str| {
        p.extensions
            .get(key)
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite() && (0. ..=1.).contains(v))
    };
    if p.extensions.get("energy_source").and_then(|v| v.as_str()) == Some("manual") {
        return value("energy");
    }
    if p.extensions.contains_key("perceptual_energy") {
        return value("perceptual_energy");
    }
    let legacy_profile = p
        .extensions
        .get("energy_profile")
        .and_then(|profile| profile.get("version"))
        .and_then(|v| v.as_u64())
        == Some(1);
    let legacy_engine = p.analysis.as_ref().is_some_and(|a| {
        matches!(
            a.engine.as_str(),
            "amp-prep-heuristic-1"
                | "amp-prep-heuristic-2"
                | "amp-prep-heuristic-3"
                | "amp-prep-heuristic-4"
                | "amp-prep-heuristic-5"
        )
    });
    let protected = p.manual_override || p.analysis.as_ref().is_some_and(|a| a.reviewed);
    // Older generated RMS values have no normalized interpretation. Historical
    // protected records are ambiguous, so retain their approved numeric value;
    // new field-specific manual provenance removes that ambiguity going forward.
    if (legacy_profile || legacy_engine) && !protected {
        None
    } else {
        value("energy")
    }
}
use amp_dj_policy::harmonic;
pub(crate) fn cost(a: &Preparation, b: &Preparation, target: Option<f64>) -> f64 {
    cost_with_entry(a, b, target, None)
}
/// The audible incoming section is an explicit session input, never a metadata edit.
pub(crate) fn cost_with_entry(
    a: &Preparation,
    b: &Preparation,
    target: Option<f64>,
    entry: Option<f64>,
) -> f64 {
    cost_with_sections(a, b, target, None, entry)
}
pub(crate) fn cost_with_sections(
    a: &Preparation,
    b: &Preparation,
    target: Option<f64>,
    exit: Option<f64>,
    entry: Option<f64>,
) -> f64 {
    cost_for_keys(a, b, target, exit, entry, None)
}
/// Uses source-time observations at the actual planned exit/entry. Invalid
/// present timelines are refused, never replaced by a whole-track estimate.
#[cfg(test)]
pub(crate) fn cost_with_points(
    a: &Preparation,
    b: &Preparation,
    target: Option<f64>,
    exit: Option<f64>,
    entry: Option<f64>,
    points: [f64; 2],
) -> Result<f64, String> {
    if points.iter().any(|s| !s.is_finite() || *s < 0.) {
        return Err("Invalid harmonic transition position".into());
    }
    let keys = [
        crate::key_timeline::harmonic_before(a, points[0])?,
        crate::key_timeline::harmonic_at(b, points[1])?,
    ];
    Ok(cost_with_harmony(a, b, target, exit, entry, keys))
}
/// Callers validate observations once per ranking event, outside the audio path.
pub(crate) fn cost_with_harmony(
    a: &Preparation,
    b: &Preparation,
    target: Option<f64>,
    exit: Option<f64>,
    entry: Option<f64>,
    keys: [(i32, f64); 2],
) -> f64 {
    cost_for_keys(a, b, target, exit, entry, Some(keys))
}
fn cost_for_keys(
    a: &Preparation,
    b: &Preparation,
    target: Option<f64>,
    exit: Option<f64>,
    entry: Option<f64>,
    keys: Option<[(i32, f64); 2]>,
) -> f64 {
    if crate::song_identity::same_preparation(a, b) {
        return 1_000_000.;
    }
    let confidence = |p: &Preparation| {
        if p.manual_override || p.analysis.as_ref().is_some_and(|a| a.reviewed) {
            1.
        } else {
            p.analysis.as_ref().map_or(0., |a| a.key_confidence)
        }
    };
    let rate = a
        .extensions
        .get("runtime_rank_rate")
        .and_then(|v| v.as_f64())
        .filter(|r| r.is_finite() && (0.5..=2.).contains(r));
    let in_rate = rate
        .and_then(|r| amp_dj_policy::tempo_match(a.bpm?, r, b.bpm?, 0.16))
        .map_or(1., |m| m.rate);
    let out_locked = a
        .extensions
        .get("runtime_rank_key_lock")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let in_locked = a
        .extensions
        .get("runtime_rank_next_key_lock")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let [outgoing, incoming] = keys.unwrap_or_else(|| {
        [
            (
                amp_dj_policy::key_code(a.harmonic_key.as_deref().unwrap_or("")),
                confidence(a),
            ),
            (
                amp_dj_policy::key_code(b.harmonic_key.as_deref().unwrap_or("")),
                confidence(b),
            ),
        ]
    });
    amp_dj_policy::pair_cost_with_context(
        a.bpm.unwrap_or(f64::NAN),
        b.bpm.unwrap_or(f64::NAN),
        exit.filter(|e| e.is_finite() && (0. ..=1.).contains(e))
            .or_else(|| energy(a))
            .unwrap_or(f64::NAN),
        entry
            .filter(|e| e.is_finite() && (0. ..=1.).contains(e))
            .or_else(|| energy(b))
            .unwrap_or(f64::NAN),
        target.unwrap_or(f64::NAN),
        outgoing.0,
        incoming.0,
        outgoing.1,
        incoming.1,
        rate.unwrap_or(1.),
        in_rate,
        out_locked,
        in_locked,
    )
}
/// Keeps the first song as the anchor. Returns an exact permutation, including repeats.
/// Ordering is a recommendation; it is not beat synchronization or a guarantee of a mix.
pub fn order(songs: &[&Preparation]) -> Vec<usize> {
    order_with_style(songs, amp_dj_policy::EnergyStyle::Steady, None)
}
/// Default style arc, unless the caller supplies an explicit normalized target.
pub fn order_with_style(
    songs: &[&Preparation],
    style: amp_dj_policy::EnergyStyle,
    target: Option<f64>,
) -> Vec<usize> {
    if songs.is_empty() {
        return vec![];
    }
    let mut remaining: Vec<_> = (1..songs.len()).collect();
    let mut result = vec![0];
    while !remaining.is_empty() {
        let previous = songs[*result.last().unwrap()];
        let progress = result.len() as f64 / songs.len().saturating_sub(1).max(1) as f64;
        let target = target.or_else(|| amp_dj_policy::style_energy_target(style, progress));
        let best = (0..remaining.len())
            .min_by(|&a, &b| {
                cost(previous, songs[remaining[a]], target).total_cmp(&cost(
                    previous,
                    songs[remaining[b]],
                    target,
                ))
            })
            .unwrap();
        result.push(remaining.remove(best));
    }
    if target.is_none() {
        refine_style_order(songs, &mut result, style);
    }
    separate_adjacent_repeats(songs, &mut result);
    result
}

fn separate_adjacent_repeats(songs: &[&Preparation], route: &mut Vec<usize>) {
    // Only repair a collision. Keep the energy order and anchor otherwise. Moving
    // one repeated occurrence into a clean gap reduces collisions and loses no entries.
    loop {
        let mut moved = false;
        for from in 1..route.len() {
            if !crate::song_identity::same_preparation(songs[route[from - 1]], songs[route[from]]) {
                continue;
            }
            if let Some(to) = (1..route.len()).find(|&to| {
                from != to
                    && !crate::song_identity::same_preparation(
                        songs[route[from]],
                        songs[relocated_index(route, from, to, to - 1)],
                    )
                    && (to + 1 == route.len()
                        || !crate::song_identity::same_preparation(
                            songs[route[from]],
                            songs[relocated_index(route, from, to, to + 1)],
                        ))
            }) {
                let value = route.remove(from);
                route.insert(to, value);
                moved = true;
                break;
            }
        }
        if !moved {
            break;
        }
    }
}

/// Whole-set shaping needs to reserve songs for the release after a peak. A short
/// greedy horizon can consume those songs too early. Improve the complete route
/// through bounded local moves, retaining its anchor and every repeated entry.
fn refine_style_order(
    songs: &[&Preparation],
    route: &mut Vec<usize>,
    style: amp_dj_policy::EnergyStyle,
) {
    const PASSES: usize = 4;
    const RADIUS: usize = 8;
    if route.len() < 3 {
        return;
    }
    // Capture length separately so the scoring closure never borrows the route
    // while an accepted move changes its ordering.
    let length = route.len();
    let edge = |position: usize, a: usize, b: usize| {
        let progress = position as f64 / (length - 1) as f64;
        style_order_cost(songs[a], songs[b], style, progress)
    };
    for _ in 0..PASSES {
        let mut changed = false;
        for from in 1..length {
            let mut best = None;
            let mut best_delta = -1e-9;
            for to in from.saturating_sub(RADIUS).max(1)..=(from + RADIUS).min(length - 1) {
                if from == to {
                    continue;
                }
                let mut delta = 0.;
                // Only these incoming edges change. Scoring the entire route
                // for every candidate would add an unnecessary length factor.
                for position in from.min(to)..=(from.max(to) + 1).min(length - 1) {
                    delta -= edge(position, route[position - 1], route[position]);
                    delta += edge(
                        position,
                        relocated_index(route, from, to, position - 1),
                        relocated_index(route, from, to, position),
                    );
                }
                if delta < best_delta {
                    best_delta = delta;
                    best = Some(to);
                }
            }
            if let Some(to) = best {
                let song = route.remove(from);
                route.insert(to, song);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn relocated_index(route: &[usize], from: usize, to: usize, position: usize) -> usize {
    if position == to {
        route[from]
    } else if from < to && (from..to).contains(&position) {
        route[position + 1]
    } else if from > to && (to + 1..=from).contains(&position) {
        route[position - 1]
    } else {
        route[position]
    }
}

/// Retain all tempo, harmonic-confidence and runtime-rate terms from pair cost.
/// For a default set arc, target fit has weight 8 instead of 6. Add a soft
/// one-point squared penalty per excess level beyond two (Hype) or one (other
/// styles). These original, provisional weights are not musical calibration.
fn style_order_cost(
    a: &Preparation,
    b: &Preparation,
    style: amp_dj_policy::EnergyStyle,
    progress: f64,
) -> f64 {
    let target = amp_dj_policy::style_energy_target(style, progress);
    let fit = target
        .zip(energy(b))
        .map_or(0., |(target, incoming)| 2. * (target - incoming).abs());
    let jump = energy(a).zip(energy(b)).map_or(0., |(outgoing, incoming)| {
        let levels = if style == amp_dj_policy::EnergyStyle::Hype {
            2.
        } else {
            1.
        };
        let excess = ((outgoing - incoming).abs() * 9. - levels).max(0.);
        excess * excess
    });
    cost(a, b, target) + fit + jump
}
/// Expands seed songs with prepared neighbors, preserving the first seed as anchor.
/// Unknown candidates are excluded rather than assigned fictional measurements.
pub fn curate(songs: &[&Preparation], seeds: &[usize], limit: usize) -> Result<Vec<usize>, String> {
    curate_with_soft_keys(songs, seeds, limit, true)
}
pub fn curate_with_soft_keys(
    songs: &[&Preparation],
    seeds: &[usize],
    limit: usize,
    allow_soft_key_fallback: bool,
) -> Result<Vec<usize>, String> {
    let &anchor = seeds
        .first()
        .ok_or("Add a seed song to the playlist first")?;
    if seeds.iter().any(|&i| i >= songs.len()) {
        return Err("Seed is outside the library".into());
    }
    let a = songs[anchor];
    let target =
        energy(a).ok_or("Analyze or set the first song's energy before finding similar songs")?;
    let bpm = a.bpm.ok_or("Analyze or set the first song's BPM")?;
    if !allow_soft_key_fallback && a.harmonic_key.as_deref().and_then(harmonic).is_none() {
        return Err("Set a valid harmonic code (1A–12B) for the first song".into());
    }
    let mut chosen = Vec::new();
    for &seed in seeds {
        if !chosen.contains(&seed) {
            chosen.push(seed);
        }
    }
    while chosen.len() < limit.min(1000) {
        let previous = songs[*chosen.last().unwrap()];
        let candidate = (0..songs.len())
            .filter(|i| !chosen.contains(i))
            .filter(|&i| {
                let p = songs[i];
                let compatible = match (
                    previous.harmonic_key.as_deref().and_then(harmonic),
                    p.harmonic_key.as_deref().and_then(harmonic),
                ) {
                    (Some((a, m)), Some((b, n))) => {
                        let d = (a - b).abs();
                        let d = d.min(12 - d);
                        d == 0 || (d == 1 && m == n)
                    }
                    _ => false,
                };
                (allow_soft_key_fallback || compatible)
                    && energy(p).is_some_and(|e| (e - target).abs() <= 0.2)
                    && p.bpm.is_some_and(|b| (b / bpm - 1.).abs() <= 0.06)
                    && (allow_soft_key_fallback
                        || p.harmonic_key.as_deref().and_then(harmonic).is_some())
            })
            .min_by(|&i, &j| {
                cost(previous, songs[i], Some(target)).total_cmp(&cost(
                    previous,
                    songs[j],
                    Some(target),
                ))
            });
        let Some(i) = candidate else {
            break;
        };
        // Reject large harmonic jumps even when the rest of the library is incompatible.
        if !allow_soft_key_fallback && cost(previous, songs[i], Some(target)) > 3. {
            break;
        }
        chosen.push(i);
    }
    let refs: Vec<_> = chosen.iter().map(|&i| songs[i]).collect();
    Ok(
        order_with_style(&refs, amp_dj_policy::EnergyStyle::Steady, Some(target))
            .iter()
            .map(|&i| chosen[i])
            .collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regular_order_preserves_repeated_entries_without_adjacent_edits() {
        let song = |title: &str| {
            let mut p = Preparation::default();
            p.extensions
                .insert("artist".into(), serde_json::json!("Artist"));
            p.extensions
                .insert("title".into(), serde_json::json!(title));
            p
        };
        let songs = [
            song("Song (Radio Edit)"),
            song("Song (Extended Mix)"),
            song("Other"),
            song("Last"),
        ];
        let refs: Vec<_> = songs.iter().collect();
        let ordered = order(&refs);
        let mut all = ordered.clone();
        all.sort_unstable();
        assert_eq!(all, vec![0, 1, 2, 3]);
        assert!(
            ordered
                .windows(2)
                .all(|pair| !crate::song_identity::same_preparation(
                    &songs[pair[0]],
                    &songs[pair[1]]
                ))
        );
        let songs = [
            song("A"),
            song("B"),
            song("C"),
            song("D"),
            song("A (Radio-Edit)"),
            song("A (Club_Remix)"),
        ];
        let refs: Vec<_> = songs.iter().collect();
        let ordered = order_with_style(&refs, amp_dj_policy::EnergyStyle::Steady, Some(0.5));
        assert_eq!(ordered[0], 0);
        let mut all = ordered.clone();
        all.sort_unstable();
        assert_eq!(all, vec![0, 1, 2, 3, 4, 5]);
        assert!(
            ordered
                .windows(2)
                .all(|pair| !crate::song_identity::same_preparation(
                    &songs[pair[0]],
                    &songs[pair[1]]
                ))
        );
    }
    #[test]
    fn generated_legacy_energy_is_unknown_but_manual_values_survive() {
        let mut p = Preparation::default();
        p.extensions.insert("energy".into(), serde_json::json!(0.8));
        p.extensions
            .insert("energy_profile".into(), serde_json::json!({"version":1}));
        assert_eq!(energy(&p), None);
        p.manual_override = true;
        assert_eq!(energy(&p), Some(0.8));
        p.manual_override = false;
        p.extensions.remove("energy_profile");
        assert_eq!(energy(&p), Some(0.8));
        p.analysis = Some(crate::preparation::AnalysisInfo {
            engine: "amp-prep-heuristic-5".into(),
            duration: 60.,
            tempo_confidence: 1.,
            key_confidence: 1.,
            reviewed: false,
        });
        assert_eq!(energy(&p), None);
        p.analysis.as_mut().unwrap().reviewed = true;
        assert_eq!(energy(&p), Some(0.8));
        p.analysis.as_mut().unwrap().reviewed = false;
        p.extensions
            .insert("perceptual_energy".into(), serde_json::json!(0.2));
        assert_eq!(energy(&p), Some(0.2));
        p.extensions
            .insert("energy_source".into(), serde_json::json!("manual"));
        assert_eq!(energy(&p), Some(0.8));
        p.extensions.remove("energy");
        assert_eq!(
            energy(&p),
            None,
            "Explicit unknown energy must not expose a generated value"
        );
    }
    #[test]
    fn hype_order_reserves_a_release_after_its_peak_when_the_pool_allows_it() {
        let pool = (3..=9)
            .map(|level| song(128., "8A", (level as f64 - 1.) / 9.))
            .collect::<Vec<_>>();
        let refs = pool.iter().collect::<Vec<_>>();
        let route = order_with_style(&refs, amp_dj_policy::EnergyStyle::Hype, None);
        let levels = route.iter().map(|&i| i + 3).collect::<Vec<_>>();
        assert_eq!(levels[0], 3);
        let peak = levels.iter().position(|&level| level == 9).unwrap();
        assert!(
            peak >= 3 && peak < levels.len() - 1,
            "No rise and release: {levels:?}"
        );
        assert!(
            levels.windows(2).all(|pair| pair[0].abs_diff(pair[1]) <= 2),
            "Avoidable large jump: {levels:?}"
        );
    }

    #[test]
    fn steady_order_keeps_available_one_level_steps_and_all_repeated_entries() {
        let pool = [5, 7, 3, 4, 6, 5, 4, 6].map(|level| song(128., "8A", (level as f64 - 1.) / 9.));
        let refs = pool.iter().collect::<Vec<_>>();
        let route = order_with_style(&refs, amp_dj_policy::EnergyStyle::Steady, None);
        assert_eq!(route[0], 0);
        assert!(route.windows(2).all(|pair| {
            (energy(&pool[pair[0]]).unwrap() - energy(&pool[pair[1]]).unwrap()).abs()
                <= 1. / 9. + 1e-12
        }));
        let mut sorted = route;
        sorted.sort_unstable();
        assert_eq!(sorted, (0..pool.len()).collect::<Vec<_>>());
    }

    #[test]
    fn local_moves_never_raise_full_native_route_cost_or_lose_entries() {
        // Varied tempos, keys, confidences and missing measurements exercise the
        // real ranking function. The whole-route oracle is deliberately distinct
        // from the production local-delta computation.
        for seed in 0..48 {
            let pool = (0..7 + seed % 14)
                .map(|index| {
                    if (index + seed) % 11 == 0 {
                        return Preparation::default();
                    }
                    let mut p = song(
                        100. + ((index * 17 + seed * 7) % 55) as f64,
                        ["1A", "8A", "9A", "3B", "12B"][(index + seed) % 5],
                        ((index * 13 + seed * 11) % 10) as f64 / 9.,
                    );
                    p.manual_override = index % 3 != 0;
                    p
                })
                .collect::<Vec<_>>();
            let refs = pool.iter().collect::<Vec<_>>();
            for style in [
                amp_dj_policy::EnergyStyle::Hype,
                amp_dj_policy::EnergyStyle::Steady,
                amp_dj_policy::EnergyStyle::Chill,
            ] {
                let mut route = (0..pool.len()).collect::<Vec<_>>();
                let score = |route: &[usize]| {
                    route
                        .windows(2)
                        .enumerate()
                        .map(|(index, pair)| {
                            style_order_cost(
                                &pool[pair[0]],
                                &pool[pair[1]],
                                style,
                                (index + 1) as f64 / (pool.len() - 1) as f64,
                            )
                        })
                        .sum::<f64>()
                };
                let before = score(&route);
                refine_style_order(&refs, &mut route, style);
                assert!(
                    score(&route) <= before + 1e-9,
                    "Route cost increased for seed {seed}, style {style:?}"
                );
                assert_eq!(route[0], 0);
                route.sort_unstable();
                assert_eq!(route, (0..pool.len()).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn style_order_preserves_repeats_and_explicit_targets() {
        let pool = (3..=9)
            .map(|level| song(128., "8A", (level as f64 - 1.) / 9.))
            .collect::<Vec<_>>();
        let refs = pool.iter().collect::<Vec<_>>();
        for style in [
            amp_dj_policy::EnergyStyle::Hype,
            amp_dj_policy::EnergyStyle::Chill,
            amp_dj_policy::EnergyStyle::Steady,
        ] {
            let order = order_with_style(&refs, style, None);
            assert_eq!(order[0], 0);
            let mut sorted = order;
            sorted.sort_unstable();
            assert_eq!(sorted, (0..pool.len()).collect::<Vec<_>>());
        }
        assert_eq!(
            order_with_style(&refs, amp_dj_policy::EnergyStyle::Hype, Some(0.5)),
            order_with_style(&refs, amp_dj_policy::EnergyStyle::Chill, Some(0.5))
        );
    }
    fn song(bpm: f64, key: &str, e: f64) -> Preparation {
        let mut p = Preparation {
            bpm: Some(bpm),
            harmonic_key: Some(key.into()),
            manual_override: true,
            ..Default::default()
        };
        p.extensions.insert("energy".into(), serde_json::json!(e));
        p
    }
    #[test]
    fn compatible_neighbors_win_and_anchor_energy_is_kept() {
        let a = song(124., "8A", 0.5);
        let bad = song(155., "3B", 0.9);
        let good = song(125., "9A", 0.52);
        let close = song(126., "9B", 0.54);
        assert_eq!(order(&[&a, &bad, &close, &good]), vec![0, 3, 2, 1]);
    }
    #[test]
    fn expansion_excludes_unknown_and_high_energy_candidates() {
        let a = song(124., "8A", 0.5);
        let b = song(125., "9A", 0.52);
        let high = song(124., "8A", 0.95);
        let unknown = Preparation::default();
        assert_eq!(
            curate(&[&a, &high, &unknown, &b], &[0], 20).unwrap(),
            vec![0, 3]
        );
        assert!(curate(&[&unknown], &[0], 20).is_err());
        assert!(curate(&[&a], &[9], 20).is_err());
    }
    #[test]
    fn unknowns_and_repeats_remain_stable_without_loss() {
        let p = Preparation::default();
        assert_eq!(order(&[]), Vec::<usize>::new());
        assert_eq!(order(&[&p, &p, &p]), vec![0, 1, 2]);
        assert_eq!(harmonic("12b"), Some((12, b'B')));
        assert_eq!(harmonic("13A"), None);
        assert_eq!(
            cost(&song(120., "12A", 0.5), &song(120., "1A", 0.5), Some(0.5)),
            0.35
        );
    }
}
