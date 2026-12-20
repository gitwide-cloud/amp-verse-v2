//! Field-specific reviewed advisory edits; no audio/tag writes or stale preparation replacement.
use super::{Classification, set_manual};
use crate::{Preparation, preparation};
use std::path::Path;

/// Preserve fresh cues/analysis from other editors. Only an unchanged advisory
/// and source identity may be marked from the captured UI baseline.
pub fn review(
    root: &Path,
    audio: &Path,
    baseline: &Preparation,
    next: Classification,
) -> Result<Preparation, String> {
    let relative = crate::relative_folder(audio, root).ok_or("Track is outside the library")?;
    let resolved = crate::resolve(root, &relative).map_err(|error| error.to_string())?;
    let (mut current, revision) = preparation::load_with_revision(&resolved)?;
    if current.source_sha256 != baseline.source_sha256
        || current.extensions.get("content_advisory") != baseline.extensions.get("content_advisory")
    {
        return Err("Song identity or content marking changed. Refresh before marking it".into());
    }
    set_manual(&mut current, next);
    preparation::save_if_unchanged(root, &relative, &current, revision.as_deref())?;
    preparation::load(&resolved)
}
#[cfg(test)]
mod tests {
    use super::super::classification;
    use super::*;
    #[test]
    fn marking_preserves_newer_cues_analysis_and_original_audio() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.wav");
        std::fs::write(&audio, b"original audio").unwrap();
        let baseline = Preparation::default();
        let mut latest = baseline.clone();
        latest.bpm = Some(128.);
        latest.manual_cues.push(preparation::Cue {
            seconds: 24.,
            id: "manual".into(),
            ..Default::default()
        });
        preparation::save(dir.path(), Path::new("song.wav"), &latest).unwrap();
        let mut expected = preparation::load(&audio).unwrap();
        expected.extensions.remove("_amp_sync");
        let saved = review(dir.path(), &audio, &baseline, Classification::Explicit).unwrap();
        assert_eq!(classification(&saved), Classification::Explicit);
        let mut other = saved.clone();
        other.extensions.remove("content_advisory");
        other.extensions.remove("_amp_sync");
        assert_eq!(other, expected);
        assert_eq!(saved.manual_cues[0].seconds, 24.);
        assert_eq!(saved.bpm, Some(128.));
        assert_eq!(std::fs::read(audio).unwrap(), b"original audio");
    }
    #[test]
    fn an_explicit_review_preserves_a_newer_embedded_tag_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.wav");
        std::fs::write(&audio, b"original audio").unwrap();
        let baseline = Preparation::default();
        let mut latest = baseline.clone();
        latest.extensions.insert(
            "embedded_tags".into(),
            serde_json::json!({"ParentalAdvisory":["2"],"Artist":["Fresh artist"]}),
        );
        preparation::save(dir.path(), Path::new("song.wav"), &latest).unwrap();
        let saved = review(dir.path(), &audio, &baseline, Classification::Explicit).unwrap();
        assert_eq!(classification(&saved), Classification::Explicit);
        assert_eq!(
            saved.extensions["embedded_tags"],
            latest.extensions["embedded_tags"]
        );
        assert_eq!(std::fs::read(audio).unwrap(), b"original audio");
    }
    #[test]
    fn attached_source_reviews_read_and_return_the_owning_preparation() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let audio = source.path().join("song.wav");
        std::fs::write(&audio, b"attached audio").unwrap();
        let sources = crate::music_sources::add(root.path(), source.path()).unwrap();
        let virtual_path = Path::new(crate::music_sources::PREFIX)
            .join(&sources[0].id)
            .join("song.wav");
        let baseline = Preparation {
            source_sha256: Some(preparation::fingerprint(&audio).unwrap()),
            bpm: Some(128.),
            ..Default::default()
        };
        preparation::save(source.path(), Path::new("song.wav"), &baseline).unwrap();
        let saved = review(
            root.path(),
            &root.path().join(&virtual_path),
            &baseline,
            Classification::Explicit,
        )
        .unwrap();
        assert_eq!(classification(&saved), Classification::Explicit);
        assert_eq!(saved.bpm, Some(128.));
        assert_eq!(saved, preparation::load(&audio).unwrap());
        assert!(!root.path().join(crate::music_sources::PREFIX).exists());
        assert_eq!(std::fs::read(audio).unwrap(), b"attached audio");
    }
    #[test]
    fn a_stale_mark_never_overwrites_another_review() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.wav");
        std::fs::write(&audio, b"original").unwrap();
        let baseline = Preparation::default();
        let saved = review(dir.path(), &audio, &baseline, Classification::Clean).unwrap();
        assert!(review(dir.path(), &audio, &baseline, Classification::Explicit).is_err());
        assert_eq!(preparation::load(&audio).unwrap(), saved);
    }
}
