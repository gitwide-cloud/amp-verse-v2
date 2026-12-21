//! Shared search. Field weights are in tenths so ties compare exactly.
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
    {
        if ch == '&' {
            out.push_str(" and ")
        } else if ch.is_alphanumeric() {
            out.push(ch)
        } else if ch.is_whitespace() {
            out.push(' ')
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Default, Debug, PartialEq, Eq, Clone)]
pub struct Matcher {
    words: Vec<String>,
}
struct Word {
    text: String,
    len: usize,
}
struct Field {
    words: Vec<Word>,
    weight: u64,
}
#[derive(Default)]
pub struct Doc {
    fields: Vec<Field>,
    bpm: Option<String>,
    key: Option<String>,
}
impl Doc {
    pub fn title(title: &str) -> Self {
        Self::new(title, "", "", "", "", None, None)
    }
    pub fn new(
        title: &str,
        artist: &str,
        album: &str,
        genre: &str,
        filename: &str,
        bpm: Option<f64>,
        key: Option<&str>,
    ) -> Self {
        let mut doc = Self {
            bpm: bpm.map(|b| b.to_string()),
            key: key.map(normalize),
            ..Default::default()
        };
        for (value, weight) in [
            (title, 10),
            (artist, 9),
            (album, 6),
            (genre, 4),
            (filename, 3),
        ] {
            if !value.is_empty() {
                doc.fields.push(Field {
                    weight,
                    words: normalize(value)
                        .split_whitespace()
                        .map(|s| Word {
                            text: s.into(),
                            len: s.chars().count(),
                        })
                        .collect(),
                })
            }
        }
        doc
    }
}
#[derive(Clone, Copy, Debug, Default, Ord, PartialOrd, PartialEq, Eq)]
pub struct Score {
    clean: bool,
    pub tenths: u64,
}
impl Score {
    pub fn fuzzy(self) -> bool {
        !self.clean
    }
}
fn camelot(q: &str) -> bool {
    q.strip_suffix(['a', 'b'])
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n))
}
fn glued(q: &str, words: &[Word]) -> bool {
    let mut rest = q;
    for word in words {
        let Some(tail) = rest.strip_prefix(&word.text) else {
            return false;
        };
        if tail.is_empty() {
            return true;
        }
        rest = tail;
    }
    false
}
impl Matcher {
    pub fn new(query: &str) -> Self {
        Self {
            words: normalize(query)
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        }
    }
    pub fn score(&self, doc: &Doc) -> Option<Score> {
        self.evaluate(doc, None)
    }
    pub fn suggestion(&self, doc: &Doc) -> Option<String> {
        let mut corrected = vec![];
        self.evaluate(doc, Some(&mut corrected))?
            .fuzzy()
            .then(|| corrected.join(" "))
    }
    fn evaluate(&self, doc: &Doc, mut correction: Option<&mut Vec<String>>) -> Option<Score> {
        let mut score = Score {
            clean: true,
            tenths: 0,
        };
        let mut skip = false;
        for (index, q) in self.words.iter().enumerate() {
            if skip {
                skip = false;
                continue;
            }
            if camelot(q) {
                if doc.key.as_ref() != Some(q) {
                    return None;
                }
                score.tenths += 1000;
                if let Some(v) = correction.as_mut() {
                    v.push(q.clone())
                }
                continue;
            }
            if let Some(next) = self.words.get(index + 1)
                && !camelot(next)
                && let Some(field) = doc.fields.iter().find(|f| {
                    f.words
                        .iter()
                        .any(|w| w.text.strip_prefix(q) == Some(next.as_str()))
                })
                && !doc
                    .fields
                    .iter()
                    .any(|f| f.words.iter().any(|w| w.text == *q || w.text == *next))
            {
                score.tenths += 50 * field.weight;
                if let Some(v) = correction.as_mut() {
                    v.extend([q.clone(), next.clone()])
                }
                skip = true;
                continue;
            }
            let len = q.chars().count();
            let allowed = if !(4..=128).contains(&len) || q.chars().any(char::is_numeric) {
                0
            } else if len < 8 {
                1
            } else {
                2
            };
            let mut best = if doc.bpm.as_ref() == Some(q) {
                (1000, true, q.as_str())
            } else {
                (0, true, q.as_str())
            };
            for field in &doc.fields {
                if best.0 > 100 * field.weight || (best.1 && best.0 == 100 * field.weight) {
                    continue;
                }
                for (i, w) in field.words.iter().enumerate() {
                    let word = w.text.as_str();
                    let (points, clean, replacement) = if word == q {
                        (100, true, q.as_str())
                    } else if word.starts_with(q) {
                        (80, true, q.as_str())
                    } else if word.contains(q) {
                        (60, true, q.as_str())
                    } else if len > w.len && q.starts_with(word) && glued(q, &field.words[i..]) {
                        (50, true, q.as_str())
                    } else if allowed > 0
                        && best.0 < 30 * field.weight
                        && len.abs_diff(w.len) <= allowed
                        && !word.chars().any(char::is_numeric)
                    {
                        let distance = strsim::damerau_levenshtein(q, word);
                        if distance > allowed {
                            continue;
                        }
                        (40 - 10 * distance as u64, false, word)
                    } else {
                        continue;
                    };
                    let points = points * field.weight;
                    if (points, clean) > (best.0, best.1) {
                        best = (points, clean, replacement)
                    }
                }
            }
            if best.0 == 0 {
                return None;
            }
            score.clean &= best.1;
            score.tenths += best.0;
            if let Some(v) = correction.as_mut() {
                v.push(best.2.to_owned())
            }
        }
        Some(score)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn examples() {
        for (q, s) in [
            ("levles", "Levels"),
            ("skrilex", "Skrillex"),
            ("sevn natin army", "Seven Nation Army"),
            ("beyonce", "Beyoncé"),
            ("acdc", "AC/DC"),
            ("daftpunk", "Daft Punk"),
            ("day light", "Daylight"),
            ("dont", "Don't"),
            ("earth and fire", "Earth & Fire"),
            ("sepetmbr", "September"),
        ] {
            assert!(Matcher::new(q).score(&Doc::title(s)).is_some(), "{q}");
        }
        assert!(Matcher::new("abc").score(&Doc::title("abd")).is_none());
        assert!(Matcher::new("1289").score(&Doc::title("1288")).is_none());
        assert!(
            Matcher::new("sevn moon")
                .score(&Doc::title("Seven Nation Army"))
                .is_none()
        );
    }
    #[test]
    fn weights_and_word_boundaries() {
        for (query, text, score) in [
            ("light", "light", 1000),
            ("lig", "light", 800),
            ("igh", "light", 600),
            ("day light", "daylight", 500),
            ("daylight", "day light", 500),
            ("lgiht", "light", 300),
        ] {
            assert_eq!(
                Matcher::new(query).score(&Doc::title(text)).unwrap().tenths,
                score
            )
        }
    }
    #[test]
    fn columns() {
        let doc = Doc::new("Levels", "Avicii", "", "", "", Some(128.), Some("8A"));
        assert!(Matcher::new("8a").score(&doc).is_some());
        assert!(Matcher::new("8a").score(&Doc::title("8a")).is_none());
        assert!(Matcher::new("128").score(&doc).is_some());
        assert!(Matcher::new("128").score(&Doc::title("Mix128")).is_some());
        assert!(Matcher::new("12").score(&doc).is_none());
        assert_eq!(
            Matcher::new("avicii levles").suggestion(&doc).unwrap(),
            "avicii levels"
        );
        assert!(
            Matcher::new("levels").score(&doc)
                > Matcher::new("levels").score(&Doc::title("Lovels"))
        );
        assert_eq!(Matcher::new("avicii").score(&doc).unwrap().tenths, 900)
    }
    #[test]
    fn first_page_typo() {
        let docs: Vec<_> = (0..10_000)
            .map(|i| {
                Doc::new(
                    &format!("Levels {i}"),
                    "Avicii",
                    "Singles",
                    "House",
                    "levels.mp3",
                    Some(128.),
                    Some("8A"),
                )
            })
            .collect();
        let t = std::time::Instant::now();
        let m = Matcher::new("levles");
        let mut rows: Vec<_> = docs
            .iter()
            .enumerate()
            .filter_map(|(i, d)| Some((i, m.score(d)?)))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1));
        assert_eq!(rows[49].0, 49);
        let elapsed = t.elapsed();
        eprintln!("10k typo first page {elapsed:?}");
        if !cfg!(debug_assertions) {
            assert!(elapsed.as_millis() < 150)
        }
    }
}
