//! Session-local Smart shuffle cycles, independent of bounded presentation history.
use crate::{
    Preparation, Track,
    show::{self, SmartPlaylist},
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
#[derive(Clone, Default)]
pub struct SmartCycle {
    scope: String,
    played: HashSet<String>,
    heard: HashSet<String>,
    failed: HashSet<String>,
    seed: u64,
    last_scored: Vec<(f64, usize)>,
}
impl SmartCycle {
    pub fn last_scored(&self) -> &[(f64, usize)] {
        &self.last_scored
    }
    fn bind(&mut self, library: &str, playlist: &str) {
        let scope = format!("{library}\0{playlist}");
        if self.scope != scope {
            *self = Self {
                scope,
                seed: entropy(),
                ..Self::default()
            };
        }
    }
    pub fn played(&mut self, library: &str, playlist: &str, track: &Track) {
        self.bind(library, playlist);
        self.played.insert(show::song_id(track));
        self.heard.extend(crate::song_identity::keys(track));
    }
    pub fn failed(&mut self, library: &str, playlist: &str, track: &Track) {
        self.bind(library, playlist);
        self.failed.insert(show::song_id(track));
    }
    pub fn ranked(
        &mut self,
        library: &str,
        p: &SmartPlaylist,
        tracks: &[Track],
        current: Option<usize>,
        target: Option<f64>,
        snapshot: Option<&Preparation>,
    ) -> Vec<usize> {
        self.ranked_with_context(
            library,
            p,
            tracks,
            current,
            target,
            show::RankingContext {
                preparation: snapshot,
                outgoing_energy: None,
                outgoing_position: None,
                entry_plan: None,
                learning: None,
            },
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn ranked_with_context(
        &mut self,
        library: &str,
        p: &SmartPlaylist,
        tracks: &[Track],
        current: Option<usize>,
        target: Option<f64>,
        context: show::RankingContext<'_>,
    ) -> Vec<usize> {
        self.bind(library, &p.id);
        self.last_scored.clear();
        let known: HashSet<_> = tracks.iter().map(show::song_id).collect();
        self.played.retain(|id| known.contains(id));
        self.failed.retain(|id| known.contains(id));
        let pool: HashSet<_> = tracks
            .iter()
            .filter(|t| show::eligible(p, t))
            .map(show::song_id)
            .filter(|id| !self.failed.contains(id))
            .collect();
        if pool.is_empty() {
            return vec![];
        }
        if tracks
            .iter()
            .filter(|t| pool.contains(&show::song_id(t)))
            .all(|t| {
                crate::song_identity::keys(t)
                    .iter()
                    .any(|key| self.heard.contains(key))
            })
        {
            if p.fallback == show::Fallback::Stop {
                return Vec::new();
            }
            self.played.clear();
            self.heard.clear();
            self.seed = self.seed.wrapping_add(0x9e3779b97f4a7c15);
        }
        let mut rules = p.clone();
        rules.recent_repeat = 0;
        rules.excluded.extend(self.failed.iter().cloned());
        let mut ranked = show::ranked_candidates(&rules, tracks, current, &[], target, context);
        ranked.retain(|(_, i)| {
            !crate::song_identity::keys(&tracks[*i])
                .iter()
                .any(|key| self.heard.contains(key))
        });
        // Randomize only equal-cost choices. A small library must not make an
        // energy/key/tempo mismatch beat the actual best candidate.
        let window = ranked.first().map_or(0, |(best, _)| {
            ranked
                .iter()
                .take(8)
                .take_while(|(cost, _)| cost.total_cmp(best).is_eq())
                .count()
        });
        ranked[..window].sort_by_cached_key(|(_, i)| {
            let mut hash = Sha256::new();
            hash.update(self.seed.to_le_bytes());
            hash.update(show::song_id(&tracks[*i]));
            let bytes = hash.finalize();
            u64::from_le_bytes(bytes[..8].try_into().unwrap())
        });
        self.last_scored = ranked.iter().take(12).copied().collect();
        ranked.into_iter().map(|(_, index)| index).collect()
    }
}
fn entropy() -> u64 {
    let hash = Sha256::digest(crate::coordination::token().as_bytes());
    u64::from_le_bytes(hash[..8].try_into().unwrap())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_edits_do_not_prevent_a_completed_cycle_from_restarting() {
        let mut songs = tracks(3);
        for (i, title) in ["Song (Radio Edit)", "Song (Extended Mix)", "Other"]
            .iter()
            .enumerate()
        {
            songs[i]
                .preparation
                .extensions
                .insert("artist".into(), serde_json::json!("Artist"));
            songs[i]
                .preparation
                .extensions
                .insert("title".into(), serde_json::json!(title));
        }
        let p = show::Settings::default().playlists.remove(0);
        let mut cycle = SmartCycle::default();
        cycle.played("l", &p.id, &songs[0]);
        cycle.played("l", &p.id, &songs[2]);
        let next = cycle.ranked("l", &p, &songs, Some(2), None, None);
        assert!(!next.is_empty());
        assert!(next.iter().all(|&i| i != 2));
    }
    #[test]
    fn small_pool_keeps_energy_ranking_and_explicit_exit_context() {
        let mut songs = tracks(3);
        for (song, energy) in songs.iter_mut().zip([0.8, 0.2, 0.8]) {
            song.preparation
                .extensions
                .insert("perceptual_energy".into(), serde_json::json!(energy));
        }
        let before = songs
            .iter()
            .map(|t| t.preparation.clone())
            .collect::<Vec<_>>();
        let mut p = show::Settings::default().playlists.remove(0);
        p.target_energy = None;
        for seed in 0..64 {
            let mut cycle = SmartCycle::default();
            cycle.bind("library", &p.id);
            cycle.seed = seed;
            assert_eq!(
                cycle.ranked("library", &p, &songs, Some(0), None, None)[0],
                2
            );
            let ranked = cycle.ranked_with_context(
                "library",
                &p,
                &songs,
                Some(0),
                None,
                show::RankingContext {
                    preparation: Some(&songs[0].preparation),
                    outgoing_energy: Some(0.2),
                    outgoing_position: None,
                    entry_plan: None,
                    learning: None,
                },
            );
            assert_eq!(ranked[0], 1);
        }
        assert_eq!(
            songs
                .iter()
                .map(|t| t.preparation.clone())
                .collect::<Vec<_>>(),
            before
        );
    }
    fn tracks(n: usize) -> Vec<Track> {
        (0..n)
            .map(|i| Track {
                path: format!("song-{i}.wav").into(),
                title: format!("Song {i}"),
                preparation: Default::default(),
            })
            .collect()
    }
    #[test]
    fn full_cycle_exceeds_recent_window_and_never_repeats_at_boundary() {
        let tracks = tracks(129);
        let mut p = show::Settings::default().playlists.remove(0);
        p.recent_repeat = 2;
        let mut cycle = SmartCycle::default();
        let mut current = None;
        for _ in 0..2 {
            let mut heard = HashSet::new();
            for _ in 0..tracks.len() {
                let next = cycle.ranked("library", &p, &tracks, current, None, None)[0];
                assert_ne!(Some(next), current);
                assert!(heard.insert(next));
                cycle.played("library", &p.id, &tracks[next]);
                current = Some(next);
            }
            assert_eq!(heard.len(), tracks.len());
        }
    }
    #[test]
    fn played_set_is_independent_of_thousand_item_history_cap() {
        let tracks = tracks(1210);
        let p = show::Settings::default().playlists.remove(0);
        let mut cycle = SmartCycle::default();
        for t in &tracks[..1209] {
            cycle.played("l", &p.id, t);
        }
        assert_eq!(
            cycle.ranked("l", &p, &tracks, Some(1208), None, None),
            vec![1209]
        );
    }
    #[test]
    fn previews_cancellation_failures_and_library_changes_do_not_fake_consumption() {
        let tracks = tracks(3);
        let p = show::Settings::default().playlists.remove(0);
        let mut cycle = SmartCycle::default();
        let first = cycle.ranked("one", &p, &tracks, None, None, None)[0];
        assert_eq!(
            cycle.ranked("one", &p, &tracks, None, None, None)[0],
            first,
            "a cancelled reservation is still eligible"
        );
        cycle.failed("one", &p.id, &tracks[first]);
        let next = cycle.ranked("one", &p, &tracks, None, None, None)[0];
        assert_ne!(next, first);
        cycle.played("one", &p.id, &tracks[next]);
        let last = cycle.ranked("one", &p, &tracks, Some(next), None, None)[0];
        assert_ne!(last, first);
        assert_ne!(last, next);
        cycle.played("one", &p.id, &tracks[last]);
        assert_eq!(
            cycle.ranked("one", &p, &tracks, Some(last), None, None)[0],
            next
        );
        assert_eq!(cycle.ranked("two", &p, &tracks, None, None, None).len(), 3);
    }
    #[test]
    fn stop_fallback_finishes_full_pool_without_resetting_or_repeating() {
        for count in [1, 2, 9] {
            let tracks = tracks(count);
            let mut p = show::Settings::default().playlists.remove(0);
            p.recent_repeat = 1;
            p.fallback = show::Fallback::Stop;
            let mut cycle = SmartCycle::default();
            let mut current = None;
            let mut heard = HashSet::new();
            for _ in 0..count {
                let next = cycle.ranked("l", &p, &tracks, current, None, None)[0];
                assert!(heard.insert(next));
                cycle.played("l", &p.id, &tracks[next]);
                current = Some(next);
            }
            assert!(
                cycle
                    .ranked("l", &p, &tracks, current, None, None)
                    .is_empty()
            );
            assert!(
                cycle
                    .ranked("l", &p, &tracks, current, None, None)
                    .is_empty(),
                "a repeated query must not restart a completed Stop cycle"
            );
            p.fallback = show::Fallback::RelaxRecent;
            let next = cycle.ranked("l", &p, &tracks, current, None, None);
            if count > 1 {
                assert_ne!(Some(next[0]), current);
            } else {
                assert!(
                    next.is_empty(),
                    "Relaxing recent history must never replay the current song"
                );
            }
        }
    }
    #[test]
    fn all_failed_or_no_eligible_candidates_stop_without_relaxing_into_repeats() {
        let tracks = tracks(2);
        let mut p = show::Settings::default().playlists.remove(0);
        let mut cycle = SmartCycle::default();
        for track in &tracks {
            cycle.failed("l", &p.id, track);
        }
        assert!(
            cycle
                .ranked("l", &p, &tracks, Some(0), None, None)
                .is_empty()
        );
        p.excluded = tracks.iter().map(show::song_id).collect();
        assert!(
            cycle
                .ranked("other", &p, &tracks, Some(0), None, None)
                .is_empty()
        );
    }
    #[test]
    fn zero_one_two_and_new_eligible_members_are_sensible() {
        let p = show::Settings::default().playlists.remove(0);
        let mut cycle = SmartCycle::default();
        assert!(cycle.ranked("l", &p, &[], None, None, None).is_empty());
        let one = tracks(1);
        for _ in 0..3 {
            assert!(cycle.ranked("l", &p, &one, Some(0), None, None).is_empty());
            cycle.played("l", &p.id, &one[0]);
        }
        let two = tracks(2);
        assert_eq!(cycle.ranked("l", &p, &two, Some(0), None, None), vec![1]);
        cycle.played("l", &p.id, &two[1]);
        assert_eq!(cycle.ranked("l", &p, &two, Some(1), None, None), vec![0]);
    }
}
