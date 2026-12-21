mod library_search;
pub(super) mod track_columns;
mod track_sort;

pub(crate) fn indices(library: &amp_library_data::Library, query: &str, sort: &str) -> Vec<usize> {
    let query = library_search::Query::new(query);
    let input: Vec<_> = library
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| query.matches(t).then_some(i))
        .collect();
    if sort.is_empty() {
        return input;
    }
    track_sort::rows(library, &input, sort)
        .into_iter()
        .map(|row| input[row])
        .collect()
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
    let started = std::time::Instant::now();
    let rows = indices(&library, "tone", "title");
    let page: Vec<_> = rows
        .iter()
        .take(50)
        .map(|&i| library.tracks[i].title.clone())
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
