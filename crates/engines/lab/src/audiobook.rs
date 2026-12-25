//! Worker boundary for local narration. Only a packaged sibling executable
//! receives text. The worker never receives document paths or export paths.
use super::*;
use crate::narration::Plan;
use std::process::Stdio;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const RATE: u64 = 24_000;
const MAX_HEADER: usize = 128 * 1024;
const MAX_FRAMES: u64 = 24 * 3600 * RATE;

pub struct Render {
    /// Mono signed 16-bit little-endian samples. Dropping the render removes the file.
    pub pcm: tempfile::TempPath,
    pub frames: u64,
    pub chapters: Vec<Value>,
    pub text: Vec<Value>,
}

#[derive(Deserialize)]
struct Word {
    w: String,
    frame: u64,
}
#[derive(Deserialize)]
struct Chunk {
    frames: u64,
    words: Vec<Word>,
    last: bool,
}

fn seconds(frame: u64) -> f64 {
    frame as f64 / RATE as f64
}

impl Chunk {
    fn segment(
        &self,
        offset: u64,
        expected: &mut std::str::SplitWhitespace<'_>,
    ) -> Result<Value, ApiError> {
        if self.words.is_empty()
            || !(1..=20 * RATE).contains(&self.frames)
            || offset + self.frames > MAX_FRAMES
        {
            return Err(failed());
        }
        let mut prev = None;
        let mut words = Vec::new();
        let mut text = String::new();
        for word in &self.words {
            if expected.next() != Some(word.w.as_str())
                || word.frame >= self.frames
                || prev.is_some_and(|p| p > word.frame)
            {
                return Err(failed());
            }
            prev = Some(word.frame);
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&word.w);
            words.push(json!({"w":word.w,"t":seconds(offset+word.frame)}));
        }
        if self.last && expected.next().is_some() {
            return Err(failed());
        }
        Ok(
            json!({"start":seconds(offset),"end":seconds(offset+self.frames),"words":words,"text":text}),
        )
    }
}

struct Job<'a> {
    dir: &'a Path,
    plan: &'a Plan,
    voice: &'a str,
    speed: f64,
}

impl Job<'_> {
    async fn collect(
        &self,
        mut input: impl AsyncWrite + Unpin,
        mut stdout: impl AsyncRead + Unpin,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Render, ApiError> {
        let temp = tempfile::NamedTempFile::new_in(self.dir).map_err(|_| failed())?;
        let mut out = tokio::fs::File::from_std(temp.reopen().map_err(|_| failed())?);
        let mut result = Render {
            pcm: temp.into_temp_path(),
            frames: 0,
            chapters: vec![],
            text: vec![],
        };
        let mut done = 0;
        let mut buffer = Vec::new();
        for (i, chapter) in self.plan.chapters.iter().enumerate() {
            if chapter.paragraphs.is_empty() {
                return Err(bad());
            }
            let start = seconds(result.frames);
            for (j, paragraph) in chapter.paragraphs.iter().enumerate() {
                let request = serde_json::to_vec(
                    &json!({"voice":self.voice,"speed":self.speed,"text":paragraph,"rate":RATE}),
                )
                .map_err(|_| bad())?;
                if request.len() > 1024 * 1024 {
                    return Err(bad());
                }
                input
                    .write_u32_le(request.len() as u32)
                    .await
                    .map_err(|_| failed())?;
                input.write_all(&request).await.map_err(|_| failed())?;
                input.flush().await.map_err(|_| failed())?;
                let mut expected = paragraph.split_whitespace();
                loop {
                    let size = stdout.read_u32_le().await.map_err(|_| failed())? as usize;
                    if size > MAX_HEADER {
                        return Err(failed());
                    }
                    buffer.resize(size, 0);
                    stdout.read_exact(&mut buffer).await.map_err(|_| failed())?;
                    let chunk: Chunk = serde_json::from_slice(&buffer).map_err(|_| failed())?;
                    result
                        .text
                        .push(chunk.segment(result.frames, &mut expected)?);
                    buffer.resize(chunk.frames as usize * 2, 0);
                    stdout.read_exact(&mut buffer).await.map_err(|_| failed())?;
                    out.write_all(&buffer).await.map_err(|_| failed())?;
                    result.frames += chunk.frames;
                    if chunk.last {
                        break;
                    }
                }
                let pause = if j + 1 < chapter.paragraphs.len() {
                    Plan::PARAGRAPH_PAUSE_MS
                } else if i + 1 < self.plan.chapters.len() {
                    Plan::CHAPTER_PAUSE_MS
                } else {
                    0
                };
                let silence = u64::from(pause) * RATE / 1000;
                if silence > 0 {
                    buffer.clear();
                    buffer.resize(silence as usize * 2, 0);
                    out.write_all(&buffer).await.map_err(|_| failed())?;
                    result.frames += silence;
                }
                done += paragraph.chars().count();
                progress(done, self.plan.characters);
            }
            result
                .chapters
                .push(json!({"title":chapter.heading,"start":start,"end":seconds(result.frames)}));
        }
        if result.frames == 0 || done != self.plan.characters {
            return Err(bad());
        }
        out.flush().await.map_err(|_| failed())?;
        out.sync_all().await.map_err(|_| failed())?;
        Ok(result)
    }
}

/// Run inside an abortable Tokio task. Aborting drops the process and temporary PCM.
pub async fn render(
    dir: &Path,
    plan: &Plan,
    voice: &str,
    speed: f64,
    progress: impl FnMut(usize, usize),
) -> Result<Render, ApiError> {
    if voice.is_empty()
        || voice.len() > 64
        || !voice
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || !(0.75..=1.5).contains(&speed)
    {
        return Err(bad());
    }
    let program = std::env::current_exe()
        .map_err(|_| failed())?
        .with_file_name(format!("amp-narrator{}", std::env::consts::EXE_SUFFIX));
    let mut cmd = tokio::process::Command::from(amp_process::command(&program));
    let styles = if voice == voices::OPTIONAL {
        cmd.arg("--michael-stdin");
        Some(voices::optional_data(dir)?)
    } else {
        None
    };
    let mut child = cmd
        .kill_on_drop(true)
        .env_clear()
        .current_dir(program.parent().ok_or_else(failed)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            ApiError::new(
                ErrorCode::Failed,
                "The local narration worker is unavailable.",
            )
        })?;
    let mut input = child.stdin.take().ok_or_else(failed)?;
    if let Some(bytes) = styles {
        tokio::time::timeout(std::time::Duration::from_secs(30), input.write_all(&bytes))
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?;
    }
    let output = child.stdout.take().ok_or_else(failed)?;
    let result = Job {
        dir,
        plan,
        voice,
        speed,
    }
    .collect(input, output, progress)
    .await?;
    if !child.wait().await.map_err(|_| failed())?.success() {
        return Err(failed());
    }
    Ok(result)
}

#[cfg(all(windows, test))]
pub(crate) async fn fixture(
    dir: &Path,
    plan: &Plan,
    progress: impl FnMut(usize, usize),
) -> Result<Render, ApiError> {
    let mut bytes = vec![];
    for paragraph in plan.chapters.iter().flat_map(|ch| &ch.paragraphs) {
        let words = paragraph
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| json!({"w":w,"frame":i*9600}))
            .collect::<Vec<_>>();
        let frames = words.len() * 9600;
        let header =
            serde_json::to_vec(&json!({"frames":frames,"last":true,"words":words})).unwrap();
        bytes.extend((header.len() as u32).to_le_bytes());
        bytes.extend(header);
        for i in 0..frames {
            bytes.extend((((i as f64 * 0.08).sin() * 15000.) as i16).to_le_bytes());
        }
    }
    Job {
        dir,
        plan,
        voice: "fixture",
        speed: 1.,
    }
    .collect(tokio::io::sink(), bytes.as_slice(), progress)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::narration::plan;
    use tokio::io::duplex;

    fn frame(header: Value, frames: u64) -> Vec<u8> {
        let h = serde_json::to_vec(&header).unwrap();
        let mut bytes = (h.len() as u32).to_le_bytes().to_vec();
        bytes.extend(h);
        for _ in 0..frames {
            bytes.extend(42i16.to_le_bytes());
        }
        bytes
    }
    #[tokio::test]
    async fn aligns_multi_chunk_words_and_silence() {
        let temp = tempfile::tempdir().unwrap();
        let plan = plan("# A\nFirst second\n\nThird\n# B\nFourth", 1., true, false).unwrap();
        let job = Job {
            dir: temp.path(),
            plan: &plan,
            voice: "fixture",
            speed: 1.,
        };
        let mut bytes = Vec::new();
        for (word, last) in [
            ("First", false),
            ("second", true),
            ("Third", true),
            ("Fourth", true),
        ] {
            bytes.extend(frame(
                json!({"frames":RATE,"last":last,"words":[{"w":word,"frame":240}]}),
                RATE,
            ));
        }
        let mut input = Vec::new();
        let mut progress = vec![];
        let rendered = job
            .collect(&mut input, bytes.as_slice(), |n, total| {
                progress.push((n, total))
            })
            .await
            .unwrap();
        let mut sent = input.as_slice();
        for text in ["First second", "Third", "Fourth"] {
            let len = sent.read_u32_le().await.unwrap() as usize;
            let request: Value = serde_json::from_slice(&sent[..len]).unwrap();
            assert_eq!(
                request,
                json!({"text":text,"speed":1.0,"voice":"fixture","rate":24000})
            );
            sent = &sent[len..];
        }
        assert!(sent.is_empty());
        assert_eq!(progress.last(), Some(&(plan.characters, plan.characters)));
        assert_eq!(rendered.chapters[0]["end"], 4.6);
        assert_eq!(rendered.chapters[1]["start"], 4.6);
        assert_eq!(rendered.text[3]["words"][0]["t"], 4.61);
        let bytes = fs::read(&rendered.pcm).unwrap();
        assert_eq!(bytes.len() as u64, rendered.frames * 2);
        assert!(bytes[96000..115200].iter().all(|b| *b == 0));
        assert_eq!(bytes[115200], 42);
        drop(rendered);
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn rejects_broken_alignment_or_truncated_audio() {
        let temp = tempfile::tempdir().unwrap();
        let plan = plan("First second", 1., true, false).unwrap();
        let job = Job {
            dir: temp.path(),
            plan: &plan,
            voice: "fixture",
            speed: 1.,
        };
        for bytes in [
            frame(
                json!({"frames":2,"last":true,"words":[{"w":"First","frame":0}]}),
                2,
            ),
            frame(
                json!({"frames":2,"last":true,"words":[{"w":"First","frame":1},{"w":"second","frame":0}]}),
                2,
            ),
            frame(
                json!({"frames":2,"last":true,"words":[{"w":"First","frame":0},{"w":"second","frame":1}]}),
                1,
            ),
            u32::MAX.to_le_bytes().to_vec(),
        ] {
            assert!(
                job.collect(tokio::io::sink(), bytes.as_slice(), |_, _| {})
                    .await
                    .is_err()
            );
            assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn cancelling_waiting_worker_drops_partial_audio() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_owned();
        let (send, ready) = tokio::sync::oneshot::channel();
        let (mut worker, reader) = duplex(512);
        worker
            .write_all(&frame(
                json!({"frames":2,"last":true,"words":[{"w":"One","frame":0}]}),
                2,
            ))
            .await
            .unwrap();
        let task = tokio::spawn(async move {
            let plan = plan("One\n\nTwo", 1., true, false).unwrap();
            let job = Job {
                dir: &dir,
                plan: &plan,
                voice: "fixture",
                speed: 1.,
            };
            let mut send = Some(send);
            job.collect(tokio::io::sink(), reader, |_, _| {
                send.take().unwrap().send(()).unwrap();
            })
            .await
        });
        ready.await.unwrap();
        task.abort();
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .unwrap();
        assert!(matches!(outcome,Err(e) if e.is_cancelled()));
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }
}
