mod library_search;
pub(super) mod track_columns;
mod track_sort;

use amp_search::{Doc, Matcher, Score};
pub(crate) use library_search::document;

pub(crate) fn indices(
    library: &amp_library_data::Library,
    docs: &[Doc],
    query: &str,
    sort: &str,
) -> (Vec<(usize, Score)>, Option<String>) {
    let matcher = Matcher::new(query);
    let mut rows: Vec<_> = docs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| matcher.score(d).map(|score| (i, score)))
        .collect();
    if !sort.is_empty() {
        let input: Vec<_> = rows.iter().map(|r| r.0).collect();
        rows = track_sort::rows(library, &input, sort)
            .into_iter()
            .map(|row| rows[row])
            .collect();
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.1));
    let hint = rows
        .first()
        .and_then(|(i, _)| matcher.suggestion(&docs[*i]));
    (rows, hint)
}
#[test]
fn first_page_of_ten_thousand() {
    use amp_library_data::{Folder, Library, Track};
    let library = Library {
        tracks: (0..10000)
            .rev()
            .map(|i| Track {
                title: format!("Tone {i:04}"),
                path: format!("{i}.wav").into(),
                preparation: Default::default(),
            })
            .collect(),
        tree: Folder {
            name: String::new(),
            folders: vec![],
            tracks: (0..10000).collect(),
        },
    };
    let docs: Vec<_> = library.tracks.iter().map(document).collect();
    let started = std::time::Instant::now();
    let (rows, _) = indices(&library, &docs, "tone", "title");
    let page: Vec<_> = rows
        .iter()
        .take(50)
        .map(|&(i, _)| library.tracks[i].title.clone())
        .collect();
    let elapsed = started.elapsed();
    assert_eq!(rows.len(), 10000);
    assert_eq!(page[0], "Tone 0000");
    assert_eq!(page[49], "Tone 0049");
    if !cfg!(debug_assertions) {
        assert!(elapsed.as_millis() < 150, "{elapsed:?}");
    }
    eprintln!("10,000-track search, sort and first 50 titles took {elapsed:?}");
}
