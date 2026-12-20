//! Version-name hints are review proposals, never proof of clean or explicit audio.
use super::Classification;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameHint {
    pub classification: Classification,
    pub marker: String,
}
/// Inspect only bracketed version labels in the title and basename. Album/folder
/// names and ordinary song words (e.g. Dirty Diana) do not classify a recording.
/// Conflicting labels remain separate proposals for the reviewer to resolve.
pub fn name_hints(title: &str, path: &Path) -> Vec<NameHint> {
    let mut hints = Vec::new();
    for text in [Some(title), path.file_stem().and_then(|name| name.to_str())]
        .into_iter()
        .flatten()
    {
        if text.len() > 16384 {
            continue;
        }
        let mut label = String::new();
        let mut closing = None;
        for ch in text.chars() {
            match ch {
                '(' | '[' => {
                    label.clear();
                    closing = Some(if ch == '(' { ')' } else { ']' });
                }
                ')' | ']' => {
                    if closing == Some(ch) {
                        let marker = label.split_whitespace().collect::<Vec<_>>().join(" ");
                        let classification = match marker.to_ascii_lowercase().as_str() {
                            "dirty" | "explicit" => Some(Classification::Explicit),
                            "clean" | "clean edit" | "radio edit" => Some(Classification::Clean),
                            _ => None,
                        };
                        if let Some(classification) = classification {
                            let hint = NameHint {
                                classification,
                                marker: marker.to_ascii_lowercase(),
                            };
                            if !hints.contains(&hint) {
                                hints.push(hint);
                            }
                        }
                    }
                    closing = None;
                    label.clear();
                }
                _ if closing.is_some() => label.push(ch),
                _ => {}
            }
        }
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_labels_propose_without_classifying_or_mutating_preparation() {
        for (label, expected) in [
            ("(Dirty)", Classification::Explicit),
            ("[Explicit]", Classification::Explicit),
            ("(Clean)", Classification::Clean),
            ("(Radio Edit)", Classification::Clean),
            ("[ CLEAN   EDIT ]", Classification::Clean),
        ] {
            let title = format!("Song {label}");
            let hints = name_hints(&title, Path::new("song.mp3"));
            assert_eq!(hints.len(), 1);
            assert_eq!(hints[0].classification, expected);
        }
        let mut preparation = crate::Preparation::default();
        super::super::set_manual(&mut preparation, Classification::Clean);
        let before = preparation.clone();
        assert_eq!(
            name_hints("Song (Dirty)", Path::new("song.mp3"))[0].classification,
            Classification::Explicit
        );
        assert_eq!(
            super::super::classification(&preparation),
            Classification::Clean
        );
        assert_eq!(preparation, before);
    }
    #[test]
    fn ordinary_words_and_folder_names_are_not_advisory_markers() {
        for title in [
            "Dirty Diana",
            "Clean Bandit",
            "Explicit Memory",
            "Song (Unclean)",
            "Song (Clean Remix)",
            "Song (Explicit]",
            "Song (Dirty",
        ] {
            assert!(
                name_hints(title, Path::new("Explicit/Dirty/song.mp3")).is_empty(),
                "{title}"
            );
        }
    }
    #[test]
    fn conflicting_versions_remain_reviewable_and_duplicate_markers_are_collapsed() {
        let hints = name_hints("Song (Clean)", Path::new("Song [Explicit] (Clean).mp3"));
        assert_eq!(hints.len(), 2);
        assert_eq!(hints[0].classification, Classification::Clean);
        assert_eq!(hints[1].classification, Classification::Explicit);
        let saved: Vec<NameHint> =
            serde_json::from_str(&serde_json::to_string(&hints).unwrap()).unwrap();
        assert_eq!(saved, hints);
    }
}
