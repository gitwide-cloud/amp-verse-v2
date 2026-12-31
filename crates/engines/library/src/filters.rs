use super::*;

pub(super) fn field(track: &data::Track, key: &str) -> Option<String> {
    let value = search::track_columns::cell(track, key);
    (!value.trim().is_empty()).then_some(value)
}

impl CatalogTrack {
    pub(super) fn state(&self) -> Analysis {
        self.analysis.unwrap_or(if self.bpm.is_some() {
            Analysis::Done
        } else {
            Analysis::Waiting
        })
    }
}

fn range(value: Option<f64>, min: Option<f64>, max: Option<f64>) -> bool {
    (min.is_none() && max.is_none())
        || value.is_some_and(|v| min.is_none_or(|m| m <= v) && max.is_none_or(|m| m >= v))
}

fn contains(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(&needle.to_lowercase())
}

impl Filters {
    pub(super) fn active(&self) -> bool {
        self.analysis.is_some()
            || self.genre.is_some()
            || self.tag.is_some()
            || self.keys.is_some()
            || self.bpm_min.is_some()
            || self.bpm_max.is_some()
            || self.energy_min.is_some()
            || self.energy_max.is_some()
    }
    fn metrics(
        &self,
        state: Analysis,
        bpm: Option<f64>,
        energy: Option<f64>,
        key: Option<&str>,
    ) -> bool {
        matches!(
            (&self.analysis, state),
            (None, _)
                | (
                    Some(AnalysisFilter::Done),
                    Analysis::Done | Analysis::Yours | Analysis::NewCues
                )
                | (
                    Some(AnalysisFilter::Waiting),
                    Analysis::Waiting | Analysis::Running
                )
                | (
                    Some(AnalysisFilter::Review),
                    Analysis::Failed | Analysis::NewCues
                )
                | (Some(AnalysisFilter::Failed), Analysis::Failed)
        ) && range(bpm, self.bpm_min, self.bpm_max)
            && range(energy, self.energy_min, self.energy_max)
            && self.keys.as_ref().is_none_or(|keys| {
                keys.is_empty()
                    || key.is_some_and(|k| keys.iter().any(|x| x.eq_ignore_ascii_case(k)))
            })
    }
    fn genre_matches(&self, genre: &str) -> bool {
        self.genre
            .as_ref()
            .is_none_or(|q| genre.split([';', '/', ',']).any(|g| contains(g, q)))
    }
    pub(super) fn local(&self, t: &data::Track) -> bool {
        let p = &t.preparation;
        self.metrics(
            analysis::state(p),
            p.bpm,
            data::show::energy(p),
            camelot(p).as_deref(),
        ) && (self.genre.is_none() || self.genre_matches(&search::track_columns::cell(t, "genre")))
            && self.tag.as_ref().is_none_or(|q| {
                [
                    "title",
                    "artist",
                    "album",
                    "album_artist",
                    "year",
                    "genre",
                    "comment",
                    "grouping",
                ]
                .iter()
                .any(|k| contains(&search::track_columns::cell(t, k), q))
            })
    }
    pub(super) fn remote(&self, t: &CatalogTrack) -> bool {
        self.metrics(t.state(), t.bpm, t.energy, t.key.as_deref())
            && self.genre_matches(t.genre.as_deref().unwrap_or_default())
            && self.tag.as_ref().is_none_or(|q| {
                contains(&t.title, q)
                    || [
                        &t.artist,
                        &t.album,
                        &t.album_artist,
                        &t.year,
                        &t.genre,
                        &t.comment,
                        &t.grouping,
                    ]
                    .into_iter()
                    .flatten()
                    .any(|s| contains(s, q))
            })
    }
}

#[test]
fn filters_before_paging_across_devices() {
    let mut index = Index::default();
    for i in 0..1000 {
        let mut preparation = data::Preparation::default();
        preparation
            .extensions
            .insert("album".into(), json!("Local Sessions"));
        index.insert(
            data::Track {
                path: Default::default(),
                title: format!("Local {i}"),
                preparation,
            },
            Location {
                art: None,
                folder: Default::default(),
                root: Default::default(),
                relative: Default::default(),
                id: i.to_string(),
                size: 1,
                modified: None,
            },
        );
    }
    let mut remote = paired::Paired::default();
    remote.name = "OFFICECOMP".into();
    for page in 0..15 {
        remote.append((0..100).map(|n|{
            let id=page*100+n;
            let mut track=json!({"id":id.to_string(),"title":"Song","size":1,"analysis":(["done","yours","new_cues","waiting","running","failed"][id%6])});
            if id%2==0 {
                track["genre"]=json!("Pop;House/EDM,Jazz");
                track["album"]=json!("Live");
                track["year"]=json!("2026");
                track["comment"]=json!("Hidden Moon");
                track["bpm"]=json!(125);
                track["key"]=json!("8A");
                track["energy"]=json!(7);
            }
            serde_json::from_value(track).unwrap()
        }).collect()).unwrap();
    }
    let page = |mut p: Value, offset| {
        p["offset"] = json!(offset);
        p["limit"] = json!(113);
        remote.songs(&index, parse(p).unwrap()).unwrap()
    };
    for (mut p, total) in [
        (json!({"analysis":"done"}), 750),
        (json!({"analysis":"waiting"}), 500),
        (json!({"analysis":"failed"}), 250),
        (json!({"analysis":"review"}), 500),
        (json!({"genre":"edM"}), 750),
        (json!({"tag":"MOON"}), 750),
        (json!({"keys":["7B","8A"]}), 750),
        (json!({"bpm_min":125,"bpm_max":125}), 750),
        (json!({"bpm_max":124}), 0),
        (json!({"energy_min":7,"energy_max":7}), 750),
        (json!({"energy_min":8}), 0),
        (
            json!({"analysis":"done","genre":"house","tag":"2026","keys":["8A"],"energy_max":8,"bpm_min":118}),
            500,
        ),
    ] {
        p["device"] = json!("OFFICECOMP");
        assert_eq!(page(p, 0)["total"], total);
    }
    let local = page(json!({"tag":"sessions"}), 0);
    assert_eq!(local["total"], 1000);
    assert_eq!(local["songs"][0]["album"], "Local Sessions");
    let mut ids = std::collections::HashSet::new();
    for offset in (0..2500).step_by(113) {
        let result = page(json!({}), offset);
        for row in result["songs"].as_array().unwrap() {
            assert!(ids.insert(row["id"].as_str().unwrap().to_owned()));
        }
    }
    assert_eq!(ids.len(), 2500);
}
