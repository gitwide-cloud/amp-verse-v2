use super::*;
use amp_dj_policy::{EnergyStyle, style_energy_target};
use tokio::time::Instant;

const OPENING: usize = 6;
pub(super) const LOOKAHEAD: usize = 10;

// Index slots preserve duplicates and bind each opening to an exact source prefix.
fn orders(rows: &[Value]) -> Vec<Vec<usize>> {
    [EnergyStyle::Steady, EnergyStyle::Chill, EnergyStyle::Hype]
        .into_iter()
        .enumerate()
        .map(|(variant, style)| {
            let mut left: Vec<_> = (0..rows.len()).collect();
            if left.is_empty() {
                return vec![];
            }
            let leader = |i: usize| {
                let target = match style {
                    EnergyStyle::Chill => 3.,
                    EnergyStyle::Hype => 8.,
                    EnergyStyle::Steady => 5.,
                };
                rows[i]["energy"]
                    .as_f64()
                    .map(|e| (e - target).abs())
                    .or_else(|| {
                        rows[i]["bpm"]
                            .as_f64()
                            .map(|bpm| (bpm - (70. + target * 9.)).abs() / 10.)
                    })
                    .unwrap_or(20.)
            };
            // With sparse tags, rotate equally good leaders across variants.
            let tie = variant % left.len();
            let mut from = left
                .iter()
                .copied()
                .min_by(|&a, &b| {
                    leader(a)
                        .total_cmp(&leader(b))
                        .then_with(|| a.abs_diff(tie).cmp(&b.abs_diff(tie)))
                })
                .unwrap();
            let mut order = vec![left.remove(from)];
            while !left.is_empty() {
                let progress = order.len() as f64 / (rows.len() - 1) as f64;
                let target = style_energy_target(style, progress).unwrap();
                let cost = |i: usize| planner::cost(&rows[from], &rows[i], target);
                let best = (0..left.len())
                    .min_by(|&a, &b| cost(left[a]).total_cmp(&cost(left[b])))
                    .unwrap();
                from = left.remove(best);
                order.push(from);
            }
            order
        })
        .collect()
}

fn variant(style: &str) -> usize {
    match style {
        "chill" => 1,
        "hype" | "festival" => 2,
        _ => 0,
    }
}

#[derive(Default)]
pub(super) struct Opening {
    pub(super) scope: String,
    pub(super) online: bool,
    pub(super) rows: Vec<Value>,
    next_poll: Option<Instant>,
    original: Vec<String>,
}

impl Opening {
    pub(super) fn new(scope: &str, remote: bool) -> Self {
        // Legacy, unpaired desktop lists have no server scope and use local Genius.
        Self {
            scope: scope.to_owned(),
            online: scope.is_empty() && !remote,
            ..Default::default()
        }
    }
    pub(super) fn restore(
        &mut self,
        ctx: &Ctx,
        scope: &str,
        songs: &mut VecDeque<String>,
        style: &str,
        shuffle: bool,
    ) {
        self.original = songs.iter().take(OPENING).cloned().collect();
        if !shuffle
            && let Some(order) =
                source_cache::intro_order(&ctx.data_dir(), scope, &self.original, variant(style))
        {
            for (slot, i) in songs.iter_mut().zip(order) {
                *slot = self.original[i].clone();
            }
        }
    }
    pub(super) fn cancel(&mut self, ctx: &Ctx) {
        self.next_poll = None;
        if self.scope.is_empty() {
            return;
        }
        let scope = self.scope.clone();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            ctx.ask(
                "player",
                "dj_audio",
                json!({"prefetch_ids":[],"scope":scope}),
            )
            .await;
        });
    }
}

impl DjAi {
    pub(super) async fn build_intro(&mut self, ctx: &Ctx) -> Result<()> {
        let Some(scope) = &self.scope else {
            return Ok(());
        };
        let seed = &self.opening.original;
        if seed.is_empty() {
            return Ok(());
        }
        let mut rows = Vec::new();
        for id in seed {
            let Ok(row) = ask(ctx, "library", "song", json!({"id":id})).await else {
                return Ok(());
            };
            rows.push(local_fields(id, &row));
        }
        check_scope(ctx, scope).await?;
        let plans = orders(&rows);
        // Cache I/O must not stop a playing deck. Refresh on each play as analysis improves.
        let _ = source_cache::save_intros(&ctx.data_dir(), scope, seed, &plans);
        // Do not bring back an unavailable track skipped during deck A load.
        let mut available: Vec<_> = self.remaining.iter().take(seed.len() - 1).collect();
        let leader = self.current.as_ref().ok_or_else(bad)?;
        self.active = track(ctx, leader, self.cache.as_ref(), false).await.ok();
        let mut chosen = Vec::new();
        for &i in &plans[variant(&self.style)] {
            if let Some(pos) = available.iter().position(|id| **id == seed[i]) {
                chosen.push(available.remove(pos).clone());
            }
        }
        if available.is_empty() {
            for (slot, id) in self.remaining.iter_mut().zip(chosen) {
                *slot = id;
            }
        }
        self.opening.rows = rows;
        Ok(())
    }

    pub(super) async fn warm_audio(&mut self, ctx: &Ctx) {
        if self.opening.scope.is_empty() {
            return;
        }
        // A is playing and B was loaded by schedule (or vice versa).
        let mut ids: Vec<_> = self.next.iter().skip(1).map(|t| t.song.as_str()).collect();
        if !self.opening.online {
            ids.truncate(OPENING - 2);
        }
        let mut offline = Vec::new();
        for id in ids.iter().copied().filter(|id| id.starts_with("server:")) {
            let saved = match self.opening.rows.iter().find(|r| r["id"] == id) {
                Some(row) => row["offline"] == true,
                None => {
                    matches!(ctx.ask("library","song",json!({"id":id})).await,Outcome::Ok(row) if row["path"].as_str().is_some_and(|s|!s.is_empty()))
                }
            };
            if saved {
                offline.push(id);
            }
        }
        let status = ctx
            .ask(
                "player",
                "dj_audio",
                json!({"prefetch_ids":ids,"offline_ids":offline,"scope":self.opening.scope}),
            )
            .await;
        self.opening.next_poll = None;
        if !self.opening.online && ids.len() == OPENING - 2 {
            if matches!(status,Outcome::Ok(ref v) if v["ready"].as_u64().is_some_and(|n| n>=ids.len() as u64))
            {
                self.opening.online = true;
                self.start_analysis(ctx);
                // Expand the audio window once, after the six-track opening is ready.
                self.opening.next_poll = Some(Instant::now());
            } else if !matches!(status,Outcome::Error(ref e) if matches!(e.code,ErrorCode::NotInstalled | ErrorCode::NotImplemented | ErrorCode::BadParams | ErrorCode::Denied))
            {
                self.opening.next_poll = Some(Instant::now() + Duration::from_secs(2));
            }
        }
    }

    pub(super) async fn poll_audio(&mut self, ctx: &Ctx) {
        if self
            .opening
            .next_poll
            .is_some_and(|at| at <= Instant::now())
        {
            self.warm_audio(ctx).await;
        }
    }

    pub(super) fn start_analysis(&mut self, ctx: &Ctx) {
        if !self.opening.online || self.opening.scope.is_empty() {
            return;
        }
        if let Some(cache) = &self.cache {
            let songs: Vec<_> = self
                .current
                .iter()
                .cloned()
                .chain(self.next.iter().map(|t| t.song.clone()))
                .collect();
            if songs.len() > 1 {
                let need = songs
                    .iter()
                    .take(2)
                    .filter(|id| self.requested.insert((*id).clone()))
                    .cloned()
                    .collect();
                self.ahead = Some(prefetch(ctx.clone(), cache.clone(), songs, need));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_metadata_still_gives_three_distinct_openings() {
        let rows = vec![Value::Null; OPENING];
        let plans = orders(&rows);
        assert_eq!([plans[0][0], plans[1][0], plans[2][0]], [0, 1, 2]);
    }
    #[test]
    fn saved_variants_are_scoped_and_refresh_with_local_analysis() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows: Vec<_> = [5, 9, 3, 6, 4, 8]
            .iter()
            .enumerate()
            .map(|(i, e)| json!({"id":i,"bpm":120,"key":"8A","energy":e}))
            .collect();
        let ids: Vec<_> = (0..6).map(|i| i.to_string()).collect();
        let save = |rows: &[Value]| {
            source_cache::save_intros(dir.path(), "one", &ids, &orders(rows)).unwrap()
        };
        let load = |scope, ids: &[String], style| {
            source_cache::intro_order(dir.path(), scope, ids, variant(style))
        };
        save(&rows);
        let chill = load("one", &ids, "chill").unwrap();
        let hype = load("one", &ids, "hype").unwrap();
        assert_ne!(chill[0], hype[0]);
        assert_eq!(hype, load("one", &ids, "festival").unwrap());
        rows[hype[0]]["energy"] = json!(1);
        save(&rows);
        assert_ne!(hype, load("one", &ids, "hype").unwrap());
        assert_eq!(load("two", &ids, "steady"), None);
        assert_eq!(load("one", &ids[1..], "steady"), None);
    }
}
