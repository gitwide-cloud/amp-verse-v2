use crate::{feed::Episode, wire::AdSegment};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub(crate) struct Markers {
    url: Option<String>,
    points: Vec<(f64, String, Option<f64>)>,
}

fn time(s: &str) -> Option<f64> {
    let t = s
        .split(':')
        .try_fold(0., |a, v| Some(a * 60. + v.parse::<f64>().ok()?))?;
    (t.is_finite() && t >= 0.).then_some(t)
}
pub fn markers(entry: roxmltree::Node<'_, '_>, base: &url::Url) -> Markers {
    let mut markers = Markers::default();
    for node in entry.descendants().filter(|n| n.is_element()).take(2048) {
        match node.tag_name().name() {
            "chapters" => {
                if let Some(url) = node
                    .attribute("url")
                    .and_then(|s| base.join(s).ok())
                    .filter(|u| crate::feed::http_url(u.as_str()).is_ok())
                {
                    markers.url = Some(url.to_string());
                }
            }
            "chapter" | "soundbite" => {
                if let Some(start) = node
                    .attribute("start")
                    .or_else(|| node.attribute("startTime"))
                    .and_then(time)
                {
                    let title = node
                        .attribute("title")
                        .or_else(|| node.text())
                        .unwrap_or("");
                    let end = node
                        .attribute("duration")
                        .and_then(time)
                        .map(|d| start + d)
                        .filter(|t| t.is_finite());
                    markers
                        .points
                        .push((start, title.chars().take(256).collect(), end))
                }
            }
            _ => {}
        }
    }
    markers
}
fn ad(title: &str) -> bool {
    title
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "ad" | "ads"
                    | "advert"
                    | "sponsor"
                    | "sponsored"
                    | "promo"
                    | "commercial"
                    | "break"
            )
        })
}
fn chapters(mut points: Vec<(f64, String, Option<f64>)>, duration: f64) -> Vec<AdSegment> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points
        .iter()
        .enumerate()
        .filter_map(|(i, (start, title, end))| {
            let end = end.unwrap_or_else(|| points.get(i + 1).map_or(duration, |p| p.0));
            (ad(title)
                && *start >= 0.
                && (10.0..=180.).contains(&(end - start))
                && (duration == 0. || end <= duration + 0.1))
                .then(|| AdSegment {
                    start: *start,
                    end,
                    source: "chapters".into(),
                    confidence: 0.95,
                })
        })
        .collect()
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Analysis {
    #[serde(default)]
    revision: u8,
    pub digest: [u8; 32],
    pub duration: f64,
    pub bytes: u64,
    pub chapters: Vec<AdSegment>,
    hashes: Vec<u32>,
    #[serde(default)]
    pub transcript: Vec<AdSegment>,
}
const REVISION: u8 = 1;
impl Analysis {
    pub fn current(&self, digest: [u8; 32]) -> bool {
        self.revision == REVISION && self.digest == digest
    }
    pub fn keep_cues(&mut self, old: Option<&Self>) {
        if let Some(previous) = old.filter(|a| a.digest == self.digest) {
            self.transcript.clone_from(&previous.transcript);
        }
    }
}
fn fingerprint(window: &[f32]) -> u32 {
    // Relative short-time energy and zero crossings, independent of recording gain.
    let mut energy = [0.; 16];
    let mut crossings = 0;
    for (i, chunk) in window.as_chunks::<3000>().0.iter().enumerate() {
        energy[i] = chunk.iter().map(|s| s * s).sum::<f32>();
        crossings += chunk
            .windows(2)
            .filter(|w| w[0].is_sign_negative() != w[1].is_sign_negative())
            .count() as u32;
    }
    let mean = energy.iter().sum::<f32>() / 16.;
    if mean < 1e-6 {
        return 0;
    }
    energy.iter().fold(1 + crossings / 4, |bits, e| {
        (bits << 1) | u32::from(*e > mean * 1.02)
    })
}
pub async fn analyze(e: Episode, path: std::path::PathBuf, digest: [u8; 32]) -> Option<Analysis> {
    let mut points = Vec::new();
    points.extend(e.markers.points);
    #[cfg(not(test))]
    if let Some(url) = e.markers.url
        && let Ok(body) = crate::transfer::fetch_limit(&url, 512 * 1024).await
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(&body)
        && let Some(items) = json["chapters"].as_array()
    {
        for row in items.iter().take(2048) {
            if let Some(t) = row["startTime"].as_f64() {
                points.push((
                    t,
                    row["title"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(256)
                        .collect(),
                    row["endTime"].as_f64(),
                ))
            }
        }
    }
    tokio::task::spawn_blocking(move || scan(&path, digest, points))
        .await
        .ok()
        .flatten()
}
pub fn initial(e: &Episode, path: &Path) -> Vec<AdSegment> {
    local_marks(
        path,
        e.markers.points.clone(),
        time(&e.duration).unwrap_or(0.),
    )
}
fn local_marks(
    path: &Path,
    points: Vec<(f64, String, Option<f64>)>,
    duration: f64,
) -> Vec<AdSegment> {
    let mut marks = chapters(points, duration);
    let embedded = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
    {
        std::fs::File::open(path)
            .ok()
            .and_then(|mut f| crate::chapters::id3(&mut f))
            .unwrap_or_default()
    } else {
        crate::chapters::embedded(path, if duration > 0. { duration } else { f64::MAX })
            .into_iter()
            .map(|(s, t)| (s, t, None))
            .collect()
    };
    marks.extend(chapters(embedded, duration));
    marks
}
fn scan(
    path: &Path,
    digest: [u8; 32],
    points: Vec<(f64, String, Option<f64>)>,
) -> Option<Analysis> {
    let bytes = std::fs::metadata(path).ok()?.len();
    let mut hashes = Vec::new();
    let mut window = Vec::with_capacity(48000);
    let mut frames = 0u64;
    let _ = amp_pcm::blocks(path, 0., |block, _| {
        for frame in block.as_chunks::<2>().0 {
            window.push((frame[0] + frame[1]) * 0.5);
            frames += 1;
            if window.len() == 48000 {
                hashes.push(fingerprint(&window));
                window.clear();
                if hashes.len() >= 86400 {
                    return Err("Analysis limit reached".into());
                }
                if hashes.len().is_multiple_of(20) {
                    std::thread::sleep(std::time::Duration::from_millis(2))
                }
            }
        }
        Ok(())
    });
    let duration = frames as f64 / 48000.;
    let marks = local_marks(path, points, duration);
    Some(Analysis {
        revision: REVISION,
        digest,
        bytes,
        duration,
        chapters: marks,
        hashes,
        transcript: vec![],
    })
}
fn repeated(a: &[u32], b: &[u32], out: &mut Vec<AdSegment>) {
    if a.len() < 75 || b.len() < 75 {
        return;
    }
    let mut starts: HashMap<&[u32], Vec<usize>> = HashMap::new();
    for (j, w) in b[30..b.len() - 30].windows(15).enumerate() {
        if w.iter().all(|x| *x == 0) {
            continue;
        }
        let v = starts.entry(w).or_default();
        if v.len() < 16 {
            v.push(j + 30)
        }
    }
    let mut i = 30;
    while i + 15 <= a.len() - 30 {
        let mut longest = 0;
        if let Some(other) = starts.get(&a[i..i + 15]) {
            for &j in other {
                if i > 30 && j > 30 && a[i - 1] == b[j - 1] {
                    continue;
                }
                let n = a[i..a.len() - 30]
                    .iter()
                    .zip(&b[j..b.len() - 30])
                    .take(121)
                    .take_while(|(x, y)| x == y)
                    .count();
                longest = longest.max(n);
            }
        }
        if (15..=120).contains(&longest) {
            out.push(AdSegment {
                start: i as f64,
                end: (i + longest) as f64,
                source: "repeat".into(),
                confidence: 0.8,
            });
        }
        i += longest.max(1);
    }
}
pub fn segments<'a>(a: &Analysis, others: impl Iterator<Item = &'a Analysis>) -> Vec<AdSegment> {
    let mut candidates = a.chapters.clone();
    for other in others {
        repeated(&a.hashes, &other.hashes, &mut candidates)
    }
    candidates.extend_from_slice(&a.transcript);
    let mut result: Vec<AdSegment> = Vec::new();
    for item in candidates {
        if !result
            .iter()
            .any(|other| item.start < other.end && item.end > other.start)
        {
            result.push(item)
        }
    }
    result.sort_by(|a, b| a.start.total_cmp(&b.start));
    result
}

pub fn transcript(cues: &[serde_json::Value], duration: f64) -> Vec<AdSegment> {
    // Speech recognition can divide one phrase across several short cues.
    // Keep the original word times so Undo and return never cut into the phrase.
    let mut recent = std::collections::VecDeque::<(&str, f64)>::with_capacity(10);
    let mut start = None;
    let mut result = Vec::new();
    for cue in cues {
        let Some(t) = cue["start"].as_f64().filter(|t| *t >= 0. && *t <= duration) else {
            continue;
        };
        if start.is_some_and(|from| t - from > 180.) {
            start = None;
        }
        if cue["topic_shift"] == true {
            recent.clear();
            close_ad(&mut start, t, &mut result);
        }
        let text = cue["text"].as_str().unwrap_or_default();
        for word in text
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
        {
            while recent.front().is_some_and(|(_, at)| t - at > 8.) || recent.len() >= 10 {
                recent.pop_front();
            }
            recent.push_back((word, t));
            let phrase = |pattern: &str| {
                let n = pattern.split_whitespace().count();
                if n <= recent.len()
                    && recent
                        .iter()
                        .rev()
                        .zip(pattern.split_whitespace().rev())
                        .all(|((s, _), expected)| s.eq_ignore_ascii_case(expected))
                {
                    Some(recent[recent.len() - n].1)
                } else {
                    None
                }
            };
            if start.is_some() {
                if let Some(back) = [
                    "back to the show",
                    "back to our",
                    "back to the episode",
                    "welcome back",
                    "back to the podcast",
                ]
                .iter()
                .find_map(|w| phrase(w))
                {
                    close_ad(&mut start, back, &mut result);
                    recent.clear();
                }
            } else {
                start = [
                    "brought to you by",
                    "sponsored by",
                    "use code",
                    "promo code",
                    "this episode is supported by",
                ]
                .iter()
                .find_map(|w| phrase(w));
                if start.is_none() && word.eq_ignore_ascii_case("slash") {
                    start = recent
                        .iter()
                        .zip(recent.iter().skip(1))
                        .take(recent.len().saturating_sub(3))
                        .find(|((a, _), (b, _))| {
                            a.eq_ignore_ascii_case("go") && b.eq_ignore_ascii_case("to")
                        })
                        .map(|((_, at), _)| *at);
                }
                if start.is_some() {
                    recent.clear();
                }
            }
        }
    }
    result
}

fn close_ad(start: &mut Option<f64>, end: f64, result: &mut Vec<AdSegment>) {
    if let Some(from) = start.take()
        && (10.0..=180.0).contains(&(end - from))
    {
        result.push(AdSegment {
            start: from,
            end,
            source: "transcript".into(),
            confidence: 0.7,
        });
    }
}

#[test]
fn transcript_matches_split_words_and_bare_topic_boundaries() {
    use serde_json::json;
    let found = transcript(
        &[
            json!({"start":1,"text":"abuse code"}),
            json!({"start":15,"text":"Welcome back"}),
            json!({"start":20,"text":"Brought to"}),
            json!({"start":21,"text":"YOU, by a sponsor."}),
            json!({"start":55,"text":"Back to the"}),
            json!({"start":56,"text":"show."}),
            json!({"start":70,"text":"Go to example"}),
            json!({"start":72,"text":"slash promo."}),
            json!({"start":100,"topic_shift":true}),
            json!({"start":110,"text":"use"}),
            json!({"start":120,"text":"code"}),
            json!({"start":150,"topic_shift":true}),
        ],
        160.,
    );
    assert_eq!(
        found.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(),
        [(20., 55.), (70., 100.)]
    );
}
#[test]
fn sponsor_requires_a_return() {
    let found = transcript(
        &[
            serde_json::json!({"start":1,"text":"Sponsored by Example"}),
            serde_json::json!({"start":15,"text":"Welcome back"}),
            serde_json::json!({"start":20,"text":"use code"}),
        ],
        90.,
    );
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].start, found[0].end), (1., 15.));
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn repeated_midroll_both_ways() {
        fn generated(hz: f64) -> Analysis {
            let file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
            let mut bytes = b"RIFF".to_vec();
            let n = 100u32 * 16000;
            bytes.extend((n + 36).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16u32.to_le_bytes());
            bytes.extend([1, 0, 1, 0]);
            bytes.extend(8000u32.to_le_bytes());
            bytes.extend(16000u32.to_le_bytes());
            bytes.extend([2, 0, 16, 0]);
            bytes.extend(b"data");
            bytes.extend(n.to_le_bytes());
            for sec in 0..100 {
                let freq = if (35..65).contains(&sec) {
                    360. + sec as f64 * 4.
                } else {
                    hz
                };
                for sample in 0..8000 {
                    let v = (12000. * (std::f64::consts::TAU * freq * sample as f64 / 8000.).sin())
                        as i16;
                    bytes.extend(v.to_le_bytes());
                }
            }
            std::fs::write(file.path(), bytes).unwrap();
            scan(file.path(), [0; 32], vec![]).unwrap()
        }
        let a = generated(237.);
        let b = generated(800.);
        for (first, second) in [(&a, &b), (&b, &a)] {
            let result = segments(first, std::iter::once(second));
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].source, "repeat");
            assert_eq!((result[0].start, result[0].end), (35., 65.));
        }
    }
    #[test]
    fn embedded_markers_do_not_modify_file() {
        let file = tempfile::Builder::new().suffix(".mp3").tempfile().unwrap();
        let mut frames = vec![];
        for (start, title) in [(0u32, "Intro"), (10000, "Ad break"), (55000, "Part 2")] {
            let mut c = vec![b'c', 0];
            c.extend(start.to_be_bytes());
            // The ad ends before the next chapter. Do not skip the following 15 seconds.
            c.extend((if start == 10000 { 40000u32 } else { 0 }).to_be_bytes());
            c.extend([0; 8]);
            c.extend(b"TIT2");
            c.extend((title.len() as u32 + 1).to_be_bytes());
            c.extend([0, 0, 3]);
            c.extend(title.as_bytes());
            frames.extend(b"CHAP");
            frames.extend((c.len() as u32).to_be_bytes());
            frames.extend([0, 0]);
            frames.extend(c)
        }
        let mut bytes = b"ID3\x03\0\0\0\0".to_vec();
        bytes.extend([(frames.len() >> 7) as u8, (frames.len() & 127) as u8]);
        bytes.extend(frames);
        std::fs::write(file.path(), &bytes).unwrap();
        let before = Sha256::digest(&bytes);
        let result = scan(file.path(), [0; 32], vec![]).unwrap();
        assert_eq!(result.chapters.len(), 1);
        assert_eq!(
            (result.chapters[0].start, result.chapters[0].end),
            (10., 40.)
        );
        assert_eq!(Sha256::digest(std::fs::read(file.path()).unwrap()), before);
    }
    #[test]
    fn revisiting_old_analysis_keeps_only_matching_transcript_cues() {
        let old = Analysis {
            digest: [1; 32],
            transcript: chapters(vec![(10., "Ad".into(), Some(30.))], 60.),
            ..Default::default()
        };
        assert!(!old.current([1; 32]));
        let mut refreshed = Analysis {
            digest: [1; 32],
            revision: REVISION,
            ..Default::default()
        };
        refreshed.keep_cues(Some(&old));
        assert!(refreshed.current([1; 32]));
        assert_eq!(refreshed.transcript.len(), 1);
        let mut replacement = Analysis {
            digest: [2; 32],
            revision: REVISION,
            ..Default::default()
        };
        replacement.keep_cues(Some(&refreshed));
        assert!(replacement.transcript.is_empty());
    }
    #[test]
    fn rss_soundbite_and_chapters() {
        let xml = r#"<item xmlns:podcast="a" xmlns:psc="b"><podcast:soundbite startTime="30" duration="10">Ad</podcast:soundbite><psc:chapters><psc:chapter start="00:01:00" title="Sponsored"/><psc:chapter start="00:01:35" title="Adventure"/></psc:chapters></item>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let found = markers(
            doc.root_element(),
            &url::Url::parse("https://example.org/").unwrap(),
        );
        let s = chapters(found.points, 130.);
        assert_eq!(s.len(), 2);
        assert_eq!((s[1].start, s[1].end), (60., 95.));
    }
}
