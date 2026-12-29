use super::track_columns::cell;
use amp_library_data::Track;
use amp_search::Doc;

pub(crate) fn document(track: &Track) -> Doc {
    let title = cell(track, "title");
    let filename = track.path.file_stem().unwrap_or_default().to_string_lossy();
    let path = format!("{} {} {}", filename, track.path.display(), track.title);
    let labels = amp_library_data::music_annotations::labels(&track.preparation).join(" ");
    let extra = ["album_artist", "comment", "grouping", "year", "track"]
        .map(|key| cell(track, key))
        .join(" ");
    Doc::new(
        &title,
        &cell(track, "artist"),
        &cell(track, "album"),
        &cell(track, "genre"),
        &format!("{path} {extra} {labels}"),
        track.preparation.bpm,
        crate::camelot(&track.preparation).as_deref(),
    )
}
#[cfg(test)]
#[derive(Default, PartialEq, Eq)]
pub(super) struct Query(amp_search::Matcher);
#[cfg(test)]
impl Query {
    pub(super) fn new(text: &str) -> Self {
        Self(amp_search::Matcher::new(text))
    }
    pub(super) fn matches(&self, track: &Track) -> bool {
        self.0.score(&document(track)).is_some()
    }
}
#[cfg(test)]
mod browser {
    use super::*;
    use amp_library_data::Library;
    /// Bound to an immutable browser snapshot. Reset on the existing capture event;
    /// no timer, filesystem reads or preparation writes are needed for filtering.
    #[derive(Default)]
    pub(super) struct Search {
        query: Query,
        input: Vec<usize>,
        matching: Vec<usize>,
        music_only: bool,
        ready: bool,
    }
    impl Search {
        #[cfg(test)]
        pub(super) fn filter(
            &mut self,
            input: Vec<usize>,
            query: &str,
            library: &Library,
        ) -> Vec<usize> {
            self.filter_source(input, query, library, false)
        }
        pub(super) fn filter_music(
            &mut self,
            input: Vec<usize>,
            query: &str,
            library: &Library,
        ) -> Vec<usize> {
            self.filter_source(input, query, library, true)
        }
        fn filter_source(
            &mut self,
            input: Vec<usize>,
            query: &str,
            library: &Library,
            music_only: bool,
        ) -> Vec<usize> {
            let query = Query::new(query);
            if self.ready
                && self.query == query
                && self.input == input
                && self.music_only == music_only
            {
                return self.matching.clone();
            }
            self.matching = input
                .iter()
                .copied()
                .filter(|&i| {
                    library.tracks.get(i).is_some_and(|track| {
                        (!music_only
                            || amp_library_data::media_kind::is_music(
                                &track.path,
                                &track.preparation,
                            ))
                            && query.matches(track)
                    })
                })
                .collect();
            self.query = query;
            self.input = input;
            self.music_only = music_only;
            self.ready = true;
            self.matching.clone()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn fixture() -> Library {
            let mut song = Track {
                path: "Music/Singer/Record/song.mp3".into(),
                title: "Filename title".into(),
                preparation: Default::default(),
            };
            song.preparation
                .extensions
                .insert("title".into(), serde_json::json!("September"));
            song.preparation
                .extensions
                .insert("artist".into(), serde_json::json!("Earth Wind Fire"));
            song.preparation
                .extensions
                .insert("album".into(), serde_json::json!("Greatest Hits"));
            let mut podcast = song.clone();
            podcast.path = "Podcasts/episode.mp3".into();
            podcast
                .preparation
                .extensions
                .insert("media_kind".into(), serde_json::json!("podcast"));
            Library {
                tracks: vec![song, podcast],
                tree: amp_library_data::Folder {
                    name: "Music".into(),
                    folders: vec![],
                    tracks: vec![0, 1],
                },
            }
        }
        #[test]
        fn lyric_labels_are_searchable() {
            let mut library = fixture();
            let track = &mut library.tracks[0];
            track.preparation.extensions.insert(
                "genius".into(),
                serde_json::json!({"lyric_matches":{"value":["Primerica"]}}),
            );
            assert!(Query::new("primerica").matches(track));
        }
        #[test]
        fn library_and_source_browsers_share_case_insensitive_cross_field_search() {
            let library = fixture();
            let before = serde_json::to_value(&library).unwrap();
            let mut browser = Search::default();
            for text in [
                " SEPTEMBER wind  hits ",
                "record September",
                "Filename FIRE",
            ] {
                let query = Query::new(text);
                let expected: Vec<_> = library
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, track)| query.matches(track))
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(browser.filter(vec![0, 1], text, &library), expected);
            }
            assert!(
                browser
                    .filter(vec![0, 1], "other singer", &library)
                    .is_empty()
            );
            assert_eq!(serde_json::to_value(&library).unwrap(), before);
        }
        #[test]
        fn dj_excludes_speech_but_player_preserves_membership_order_and_duplicates() {
            let library = fixture();
            let mut search = Search::default();
            assert_eq!(
                search.filter(vec![1, 0, 0, 99], "", &library),
                vec![1, 0, 0]
            );
            assert_eq!(
                search.filter_music(vec![1, 0, 0, 99], "", &library),
                vec![0, 0]
            );
            assert_eq!(
                search.filter(vec![1, 0, 0, 99], "", &library),
                vec![1, 0, 0]
            );
        }
        #[test]
        fn captured_snapshot_refresh_replaces_search_results() {
            let mut library = fixture();
            let mut search = Search::default();
            assert_eq!(search.filter(vec![0], "september", &library), vec![0]);
            library.tracks[0]
                .preparation
                .extensions
                .insert("title".into(), serde_json::json!("New title"));
            search = Search::default();
            assert!(search.filter(vec![0], "september", &library).is_empty());
            assert_eq!(search.filter(vec![0], "new wind", &library), vec![0]);
        }
    }
}
