//! Prepare local English TXT and Markdown input for a narration worker.
//! Each paragraph is a separate synthesis request. Pauses follow the audio.
use super::*;

#[derive(Debug, Serialize, Deserialize)]
pub struct Plan {
    pub chapters: Vec<Chapter>,
    pub characters: usize,
    pub estimated_seconds: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Chapter {
    pub heading: String,
    pub paragraphs: Vec<String>,
}

impl Plan {
    pub fn preview(&self) -> Option<&str> {
        self.chapters
            .first()?
            .paragraphs
            .first()
            .map(String::as_str)
    }

    pub const PARAGRAPH_PAUSE_MS: u32 = 400;
    pub const CHAPTER_PAUSE_MS: u32 = 1200;
}

pub(super) fn heading(line: &str) -> Option<&str> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(char::is_whitespace) {
        return Some(line[hashes..].trim().trim_end_matches('#').trim());
    }
    let mut words = line.split_whitespace();
    if !matches!(
        words.next()?.to_ascii_lowercase().as_str(),
        "chapter" | "part"
    ) {
        return None;
    }
    let number = words
        .next()?
        .trim_end_matches(['.', ':', '-'])
        .to_ascii_lowercase();
    if number.is_empty() {
        return None;
    }
    let numbered = number.parse::<u32>().is_ok()
        || number.chars().all(|c| "ivxlcdm".contains(c))
        || SMALL[1..].contains(&number.as_str())
        || TENS[2..].contains(&number.split('-').next()?);
    numbered.then_some(line)
}

const SMALL: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn cardinal(n: u32) -> String {
    if n < 20 {
        return SMALL[n as usize].into();
    }
    let (unit, scale) = match n {
        20..=99 => (10, ""),
        100..=999 => (100, "hundred"),
        1000..=999_999 => (1000, "thousand"),
        1_000_000..=999_999_999 => (1_000_000, "million"),
        _ => (1_000_000_000, "billion"),
    };
    let mut text = if unit == 10 {
        TENS[(n / 10) as usize].to_owned()
    } else {
        format!("{} {scale}", cardinal(n / unit))
    };
    if !n.is_multiple_of(unit) {
        text.push(' ');
        text.push_str(&cardinal(n % unit));
    }
    text
}

fn spoken_number(token: &str) -> Option<String> {
    let body = token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let suffix = &token[body.len()..];
    let raw = body.strip_prefix('$').unwrap_or(body);
    let money = raw != body;
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if !whole.bytes().all(|b| b.is_ascii_digit()) || (whole.len() > 1 && whole.starts_with('0')) {
        return None;
    }
    let n = whole.parse::<u32>().ok()?;
    let mut text = cardinal(n);
    if money {
        text.push_str(if n == 1 { " dollar" } else { " dollars" });
        if !fraction.is_empty() {
            if fraction.len() != 2 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let cents = fraction.parse::<u32>().ok()?;
            if cents != 0 {
                text.push_str(&format!(
                    " and {} {}",
                    cardinal(cents),
                    if cents == 1 { "cent" } else { "cents" }
                ));
            }
        }
    } else if !fraction.is_empty() {
        return None;
    }
    text.push_str(suffix);
    Some(text)
}

fn normalize(word: &str) -> String {
    match word {
        "Dr." => "Doctor".into(),
        "Mr." => "Mister".into(),
        "Mrs." => "Missus".into(),
        "e.g." | "e.g.," => "for example".into(),
        "i.e." | "i.e.," => "that is".into(),
        _ => spoken_number(word).unwrap_or_else(|| word.into()),
    }
}

/// The worker supplies decoded text, never a path or URL. Headings name
/// chapters but do not replace the first real paragraph in voice previews.
pub fn plan(
    text: &str,
    speed: f64,
    chapters_at_headings: bool,
    skip_notes: bool,
) -> Result<Plan, ApiError> {
    if !(0.75..=1.5).contains(&speed) || text.len() > 8 * 1024 * 1024 || text.contains('\0') {
        return Err(bad());
    }
    let mut chapters: Vec<Chapter> = Vec::new();
    let mut title = None;
    let mut paragraph = String::new();
    let mut words = 0usize;
    let mut paragraphs = 0usize;
    let mut chapter_words = 0usize;
    let budget = (20. * 150. * speed) as usize;
    let mut in_note = false;
    for raw in text
        .trim_start_matches('\u{feff}')
        .lines()
        .chain(std::iter::once(""))
    {
        let line = raw.trim();
        if in_note && raw.starts_with([' ', '\t']) {
            continue;
        }
        in_note = skip_notes && line.starts_with("[^") && line.contains("]:");
        if in_note {
            continue;
        }
        let header = heading(line);
        if line.is_empty() || header.is_some() {
            if !paragraph.is_empty() {
                chapters
                    .last_mut()
                    .ok_or_else(bad)?
                    .paragraphs
                    .push(std::mem::take(&mut paragraph));
            }
            if chapters_at_headings && let Some(h) = header {
                title = Some(h);
            }
            continue;
        }
        for word in line.split_whitespace() {
            if skip_notes && word.starts_with("[^") && word.ends_with(']') {
                continue;
            }
            if chapters.is_empty()
                || title.is_some()
                || (!chapters_at_headings && chapter_words >= budget)
            {
                if !paragraph.is_empty() {
                    chapters
                        .last_mut()
                        .ok_or_else(bad)?
                        .paragraphs
                        .push(std::mem::take(&mut paragraph));
                }
                let heading = title
                    .take()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Chapter {}", chapters.len() + 1));
                chapters.push(Chapter {
                    heading,
                    paragraphs: vec![],
                });
                chapter_words = 0;
            }

            let spoken = normalize(word);
            let count = spoken.split_whitespace().count();
            words += count;
            chapter_words += count;
            if !paragraph.is_empty() {
                paragraph.push(' ');
            } else {
                paragraphs += 1;
                if paragraphs > 100_000 {
                    return Err(bad());
                }
            }
            paragraph.push_str(&spoken);
        }
    }
    if words == 0 {
        return Err(bad());
    }

    let characters = chapters
        .iter()
        .flat_map(|c| &c.paragraphs)
        .map(|p| p.chars().count())
        .sum();
    let pause_ms = (paragraphs - chapters.len()) * Plan::PARAGRAPH_PAUSE_MS as usize
        + (chapters.len() - 1) * Plan::CHAPTER_PAUSE_MS as usize;
    Ok(Plan {
        chapters,
        characters,
        estimated_seconds: words as f64 * 60. / (150. * speed) + pause_ms as f64 / 1000.,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_preview_use_actual_paragraphs() {
        let text = "\u{feff}# Foreword\r\nDr. Reed paid $1.01\r\nfor 42 items. [^1]\n\nAnother thought.\n\n[^1]: skip this\n    continuation\n\nCHAPTER THREE\nPart of the story.\nPart One\nThe end.";
        let plan = plan(text, 1., true, true).unwrap();
        assert_eq!(
            plan.preview(),
            Some("Doctor Reed paid one dollar and one cent for forty two items.")
        );
        assert_eq!(
            plan.chapters
                .iter()
                .map(|c| c.heading.as_str())
                .collect::<Vec<_>>(),
            ["Foreword", "CHAPTER THREE", "Part One"]
        );
        assert_eq!(plan.chapters[0].paragraphs.len(), 2);
        assert_eq!(plan.chapters[1].paragraphs, ["Part of the story."]);
        assert_eq!(
            plan.characters,
            plan.chapters
                .iter()
                .flat_map(|c| &c.paragraphs)
                .map(|p| p.chars().count())
                .sum::<usize>()
        );
    }
    #[test]
    fn fixed_length_chapters_preserve_text_and_scale_with_speed() {
        let text = format!("Chapter 3\n{}", "word ".repeat(4500));
        let normal = plan(&text, 1., false, false).unwrap();
        assert_eq!(normal.chapters.len(), 2);
        assert_eq!(
            normal.chapters[0].paragraphs[0].split_whitespace().count(),
            3000
        );
        assert_eq!(
            normal.chapters[1].paragraphs[0].split_whitespace().count(),
            1500
        );
        assert!((normal.estimated_seconds - 1801.2).abs() < 0.01);
        let fast = plan(&text, 1.5, false, false).unwrap();
        assert_eq!(fast.chapters.len(), 1);
        assert_eq!(fast.estimated_seconds, 1200.);
    }
    #[test]
    fn no_empty_chapters_or_invalid_inputs() {
        assert!(plan("Chapter 3\n[^2]\n[^2]: Note", 1., true, true).is_err());
        assert!(plan("Text\0", 1., true, false).is_err());
        for speed in [0.74, 1.51, f64::NAN] {
            assert!(plan("Text", speed, true, false).is_err());
        }
        let p = plan("Chapter 3\n[^2]\nPart One\n$2.10 and $1.", 1., true, true).unwrap();
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(
            p.preview(),
            Some("two dollars and ten cents and one dollar.")
        );
    }
}
