//! One local audiobook at a time. Only a complete folder becomes visible.
use super::*;
use std::path::PathBuf;
type Result<T> = std::result::Result<T, ApiError>;

async fn shelf(c: &Ctx, method: &str, params: Value) -> Result<Value> {
    match c.ask("bookshelf", method, params).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
async fn folder(c: &Ctx) -> Result<PathBuf> {
    let p = shelf(c, "made_folder", json!({})).await?;
    let root = PathBuf::from(p["path"].as_str().ok_or_else(failed)?);
    if !root.is_absolute() || root.canonicalize().map_err(|_| failed())? != root || !root.is_dir() {
        return Err(failed());
    }
    Ok(root)
}
fn validate_voice(dir: &Path, voice: &str, speed: f64) -> Result<()> {
    if !(0.75..=1.5).contains(&speed) {
        return Err(bad());
    }
    #[cfg(all(test, windows))]
    if voice == "lab_fixture" {
        return Ok(());
    }
    if !voices::installed(dir, voice) {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "Install the selected local voice first.",
        ));
    }
    Ok(())
}

async fn render(
    dir: &Path,
    plan: &narration::Plan,
    voice: &str,
    speed: f64,
    progress: impl FnMut(usize, usize),
) -> Result<audiobook::Render> {
    #[cfg(all(test, windows))]
    if voice == "lab_fixture" {
        return audiobook::fixture(dir, plan, progress).await;
    }
    audiobook::render(dir, plan, voice, speed, progress).await
}
async fn preview(c: &Ctx, p: TtsPreview) -> Result<Value> {
    validate_voice(&c.data_dir(), &p.voice, p.speed)?;
    let plan=tokio::task::spawn_blocking(move||{
        let text=if let Some(path)=p.path{
            document::extract(Path::new(&path),true)?.text
        }else{
            "Welcome to AMP Verse. This is a sample of your audiobook voice. Choose a comfortable speed, then sit back and listen to the story.".into()
        };
        let all=narration::plan(&text,p.speed,true,true)?;
        let paragraph=all.preview().ok_or_else(bad)?;
        let sample=paragraph.split_whitespace().take(48).collect::<Vec<_>>().join(" ");
        narration::plan(&sample,p.speed,false,false)
    }).await.map_err(|_|failed())??;
    let render = render(&c.data_dir(), &plan, &p.voice, p.speed, |_, _| {}).await?;
    tokio::task::spawn_blocking(move || voices::preview(&render))
        .await
        .map_err(|_| failed())?
}

#[derive(Default)]
pub(super) struct Jobs {
    #[cfg(windows)]
    active: Option<desktop::Active>,
}

impl Jobs {
    pub(super) async fn request(&mut self, c: &Ctx, m: &str, p: Value) -> Result<Value> {
        #[cfg(windows)]
        if m == "cancel" {
            return self.cancel(c, &p);
        }
        let _root = folder(c).await?;
        match m {
            "tts_voices" if p == json!({}) => Ok(voices::list(&c.data_dir())),
            "install_voice" => voices::install(&c.data_dir(), parse(p)?),
            "tts_preview" => preview(c, parse(p)?).await,
            #[cfg(windows)]
            "make_audiobook" => self.create(c, _root, parse(p)?).await,
            #[cfg(not(windows))]
            "make_audiobook" | "cancel" => Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Audiobook encoding requires Windows media components.",
            )),
            _ => Err(bad()),
        }
    }
}

#[cfg(windows)]
mod desktop {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    };
    use std::time::{Duration, Instant};
    use tokio::task::JoinHandle;
    const RUNNING: u8 = 0;
    const CANCELLED: u8 = 1;
    const PUBLISHING: u8 = 2;

    #[derive(Serialize, Deserialize)]
    struct Job {
        id: String,
        title: String,
        author: Option<String>,
        voice: String,
        speed: f64,
        plan: narration::Plan,
        root: PathBuf,
        #[serde(default)]
        published: Option<[String; 2]>,
        #[serde(default)]
        pages: usize,
    }

    // A compact, private receipt survives a rejected or unacknowledged
    // Bookshelf handoff. Never infer ownership from the title alone.
    fn receipt(c: &Ctx, title: &str) -> PathBuf {
        c.data_dir().join(format!(
            "book-registration-{:x}.json",
            Sha256::digest(title.as_bytes())
        ))
    }

    fn pending(c: &Ctx, root: &Path, title: &str) -> Result<Job> {
        let file = fs::File::open(receipt(c, title)).map_err(|_| {
            ApiError::new(
                ErrorCode::BadParams,
                "This title already exists. Choose another title.",
            )
        })?;
        let job: Job = serde_json::from_reader(file.take(16384)).map_err(|_| bad())?;
        check(&job.id)?;
        if job.root != root
            || job.title != title
            || job.published.is_none()
            || !job.plan.chapters.is_empty()
        {
            return Err(bad());
        }
        Ok(job)
    }

    fn fingerprints(book: &Path) -> Result<[String; 2]> {
        fn hash(path: &Path, limit: u64) -> Result<String> {
            let m = path.symlink_metadata().map_err(|_| failed())?;
            if !m.is_file()
                || m.len() == 0
                || m.len() > limit
                || path.canonicalize().map_err(|_| failed())? != path
            {
                return Err(bad());
            }
            let mut digest = Sha256::new();
            let mut file = fs::File::open(path).map_err(|_| failed())?.take(limit + 1);
            if std::io::copy(&mut file, &mut digest).map_err(|_| failed())? != m.len() {
                return Err(bad());
            }
            Ok(format!("{:x}", digest.finalize()))
        }
        Ok([
            hash(book, 4 * 1024 * 1024 * 1024)?,
            hash(&book.with_extension("json"), 32 * 1024 * 1024)?,
        ])
    }
    fn check_title(title: &str) -> Result<()> {
        let head = title
            .split('.')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        if title.is_empty()
            || title.len() > 180
            || title.trim() != title
            || title.ends_with('.')
            || title.chars().any(char::is_control)
            || title.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || matches!(head.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|p| {
                head.strip_prefix(p)
                    .is_some_and(|v| v.len() == 1 && v.as_bytes()[0].is_ascii_digit())
            })
        {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "Choose a title that can be used as a folder name.",
            ));
        }
        Ok(())
    }
    fn journal(c: &Ctx) -> PathBuf {
        c.data_dir().join("make-audiobook.json")
    }
    fn busy() -> ApiError {
        ApiError::new(ErrorCode::Busy, "An audiobook job is already active.")
    }
    fn event(c: &Ctx, id: &str, state: &str, done: usize, total: usize, extra: Value) {
        let mut data = json!({"job":id,"state":state,"done":done,"total":total});
        for key in ["message", "book"] {
            if extra[key].is_string() {
                data[key] = extra[key].clone();
            }
        }
        c.announce("lab.job", data);
    }

    pub(super) struct Active {
        id: String,
        total: usize,
        phase: Arc<AtomicU8>,
        task: JoinHandle<()>,
    }
    impl Drop for Active {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl Jobs {
        pub(crate) fn resume(&mut self, c: Ctx) {
            if let Ok(file) = fs::File::open(journal(&c))
                && let Ok(job) = serde_json::from_reader::<_, Job>(file.take(32 * 1024 * 1024))
                && check(&job.id).is_ok()
                && check_title(&job.title).is_ok()
            {
                self.launch(c, job, true);
            }
        }

        pub(super) async fn create(
            &mut self,
            c: &Ctx,
            root: PathBuf,
            p: MakeAudiobook,
        ) -> Result<Value> {
            if self.active.as_ref().is_some_and(|a| !a.task.is_finished()) {
                return Err(busy());
            }
            check_title(&p.title)?;
            if root.join(&p.title).try_exists().map_err(|_| failed())? {
                let job = pending(c, &root, &p.title)?;
                let answer = json!(AudiobookQueued {
                    job: job.id.clone(),
                    pages: job.pages,
                    minutes: job.plan.estimated_seconds / 60.
                });
                self.launch(c.clone(), job, true);
                return Ok(answer);
            }
            validate_voice(&c.data_dir(), &p.voice, p.speed)?;
            if p.author
                .as_ref()
                .is_some_and(|s| s.len() > 512 || s.chars().any(char::is_control))
            {
                return Err(bad());
            }
            let (plan, pages) = tokio::task::spawn_blocking(move || {
                let d = document::extract(Path::new(&p.path), p.skip_notes)?;
                let plan = narration::plan(&d.text, p.speed, p.chapters_at_headings, p.skip_notes)?;
                if plan.chapters.len() > 255
                    || plan.chapters.iter().any(|ch| ch.heading.len() > 255)
                {
                    return Err(ApiError::new(
                        ErrorCode::BadParams,
                        "Use up to 255 chapters with headings of up to 255 UTF-8 bytes.",
                    ));
                }
                Ok((plan, d.pages))
            })
            .await
            .map_err(|_| failed())??;
            let job = Job {
                id: id(),
                title: p.title,
                author: p.author.filter(|a| !a.trim().is_empty()),
                voice: p.voice,
                speed: p.speed,
                plan,
                root,
                published: None,
                pages,
            };
            let answer = json!(AudiobookQueued {
                job: job.id.clone(),
                pages,
                minutes: job.plan.estimated_seconds / 60.
            });
            let mut tmp = tempfile::NamedTempFile::new_in(c.data_dir()).map_err(|_| failed())?;
            serde_json::to_writer(&mut tmp, &job).map_err(|_| failed())?;
            if tmp.as_file().metadata().map_err(|_| failed())?.len() > 32 * 1024 * 1024 {
                return Err(bad());
            }
            tmp.as_file().sync_all().map_err(|_| failed())?;
            tmp.persist_noclobber(journal(c)).map_err(|_| busy())?;
            self.launch(c.clone(), job, false);
            Ok(answer)
        }

        fn launch(&mut self, c: Ctx, job: Job, resume: bool) {
            let id = job.id.clone();
            let total = job.plan.characters;
            let phase = Arc::new(AtomicU8::new(if job.published.is_some() {
                PUBLISHING
            } else {
                RUNNING
            }));
            let state = phase.clone();
            let task = tokio::spawn(async move {
                let outcome = job.run(&c, &state, resume).await;
                if state.swap(PUBLISHING, Ordering::SeqCst) == CANCELLED {
                    return;
                }
                if job.published.is_none() {
                    let _ = fs::remove_file(journal(&c));
                }
                let record = receipt(&c, &job.title);
                let outcome = match outcome {
                    Ok(id) => {
                        let _ = fs::remove_file(record);
                        Ok(id)
                    }
                    Err(_) if record.is_file() && job.published.is_none() => Err(ApiError::new(
                        ErrorCode::Failed,
                        "The audiobook was saved but not registered. Retry the same title to register the existing files.",
                    )),
                    Err(e) => Err(e),
                };
                match outcome {
                    Ok(book) => event(&c, &job.id, "done", total, total, json!({"book":book})),
                    Err(e) => event(
                        &c,
                        &job.id,
                        "failed",
                        0,
                        total,
                        json!({"message":e.message}),
                    ),
                }
            });
            self.active = Some(Active {
                id,
                total,
                phase,
                task,
            });
        }
        pub(super) fn cancel(&mut self, c: &Ctx, p: &Value) -> Result<Value> {
            let active = self
                .active
                .as_ref()
                .filter(|a| p["job"] == a.id && !a.task.is_finished())
                .ok_or_else(bad)?;
            active
                .phase
                .compare_exchange(RUNNING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
                .map_err(|_| busy())?;
            active.task.abort();
            fs::remove_file(journal(c)).map_err(|_| failed())?;
            event(c, &active.id, "cancelled", 0, active.total, Value::Null);
            self.active = None;
            Ok(Value::Null)
        }
    }

    impl Job {
        async fn run(&self, c: &Ctx, phase: &AtomicU8, resume: bool) -> Result<String> {
            event(c, &self.id, "queued", 0, self.plan.characters, Value::Null);
            if resume {
                // The standalone proxy may still be completing its handshake.
                let mut attempts = 0;
                loop {
                    match folder(c).await {
                        Ok(root) if root == self.root => break,
                        Err(e)
                            if attempts < 10
                                && matches!(
                                    e.code,
                                    ErrorCode::NotInstalled | ErrorCode::Busy | ErrorCode::Timeout
                                ) =>
                        {
                            attempts += 1;
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        Err(e) => return Err(e),
                        _ => return Err(bad()),
                    }
                }
            }
            let dest = self.root.join(&self.title);
            let book = dest.join(format!("{}.m4b", self.title));
            if resume && (self.published.is_some() || dest.try_exists().map_err(|_| failed())?) {
                let sidecar = book.with_extension("json");
                if dest.canonicalize().map_err(|_| failed())? != dest
                    || sidecar.canonicalize().map_err(|_| failed())? != sidecar
                    || !sidecar
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_file() && m.len() <= 32 * 1024 * 1024)
                {
                    return Err(bad());
                }
                let metadata: Value =
                    serde_json::from_reader(fs::File::open(sidecar).map_err(|_| failed())?)
                        .map_err(|_| bad())?;
                if metadata["job"] != self.id {
                    return Err(bad());
                }
                // Crash recovery may enter through the original full journal
                // even though the compact registration receipt already exists.
                let mut expected = self.published.clone();
                if expected.is_none()
                    && receipt(c, &self.title).try_exists().map_err(|_| failed())?
                {
                    let note = pending(c, &self.root, &self.title)?;
                    if note.id != self.id {
                        return Err(bad());
                    }
                    expected = note.published;
                }
                if let Some(expected) = &expected {
                    let path = book.clone();
                    let actual = tokio::task::spawn_blocking(move || fingerprints(&path))
                        .await
                        .map_err(|_| failed())??;
                    if &actual != expected {
                        return Err(ApiError::new(
                            ErrorCode::Denied,
                            "The saved audiobook files have changed.",
                        ));
                    }
                }
                if self.published.is_none() {
                    phase
                        .compare_exchange(RUNNING, PUBLISHING, Ordering::SeqCst, Ordering::SeqCst)
                        .map_err(|_| busy())?;
                }
            } else {
                validate_voice(&c.data_dir(), &self.voice, self.speed)?;
                let dir = c.data_dir();
                let mut last = Instant::now();
                let progress = |done, total| {
                    if done == total || last.elapsed() >= Duration::from_millis(300) {
                        event(c, &self.id, "running", done, total, Value::Null);
                        last = Instant::now();
                    }
                };
                let render = render(&dir, &self.plan, &self.voice, self.speed, progress).await?;
                let title = self.title.clone();
                let author = self.author.clone();
                let id = self.id.clone();
                let root = self.root.clone();
                let output = tokio::task::spawn_blocking(move || {
                    let stage = tempfile::Builder::new()
                        .prefix("amp-audiobook-")
                        .tempdir_in(&root)
                        .map_err(|_| failed())?;
                    let audio = m4b::encode(&dir, &render, &title, author.as_deref())?;
                    let mut metadata = json!({
                    "job":id,
                    "title":title,
                    "chapters":render.chapters,
                    "text":render.text
                    });
                    if let Some(author) = author {
                        metadata["author"] = json!(author);
                    }
                    let mut file = fs::File::create_new(stage.path().join(format!("{title}.json")))
                        .map_err(|_| failed())?;
                    serde_json::to_writer(&mut file, &metadata).map_err(|_| failed())?;
                    if file.metadata().map_err(|_| failed())?.len() > 32 * 1024 * 1024 {
                        return Err(bad());
                    }
                    file.sync_all().map_err(|_| failed())?;
                    let mut source = fs::File::open(&audio).map_err(|_| failed())?;
                    let mut copy = fs::File::create_new(stage.path().join(format!("{title}.m4b")))
                        .map_err(|_| failed())?;
                    std::io::copy(&mut source, &mut copy).map_err(|_| failed())?;
                    copy.sync_all().map_err(|_| failed())?;
                    drop(copy);
                    drop(file);
                    let hashes = fingerprints(&stage.path().join(format!("{title}.m4b")))?;
                    Ok::<_, ApiError>((stage, hashes))
                })
                .await
                .map_err(|_| failed())??;
                if folder(c).await? != self.root {
                    return Err(bad());
                }
                phase
                    .compare_exchange(RUNNING, PUBLISHING, Ordering::SeqCst, Ordering::SeqCst)
                    .map_err(|_| busy())?;
                let (output, hashes) = output;
                let compact = Job {
                    id: self.id.clone(),
                    title: self.title.clone(),
                    author: self.author.clone(),
                    voice: self.voice.clone(),
                    speed: self.speed,
                    root: self.root.clone(),
                    plan: narration::Plan {
                        chapters: Vec::new(),
                        characters: self.plan.characters,
                        estimated_seconds: self.plan.estimated_seconds,
                    },
                    published: Some(hashes),
                    pages: self.pages,
                };
                let mut note =
                    tempfile::NamedTempFile::new_in(c.data_dir()).map_err(|_| failed())?;
                serde_json::to_writer(&mut note, &compact).map_err(|_| failed())?;
                note.as_file().sync_all().map_err(|_| failed())?;
                let record = receipt(c, &self.title);
                note.persist(&record).map_err(|_| failed())?;
                // Windows directory rename refuses an existing destination.
                if fs::rename(output.path(), &dest).is_err() {
                    let _ = fs::remove_file(record);
                    return Err(failed());
                }
                let _ = output.keep();
            }
            let reply = shelf(c, "add_made", json!({"path":book,"sidecar":true})).await?;
            reply["id"].as_str().map(str::to_owned).ok_or_else(failed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[tokio::test]
    async fn shelf_required_before_any_document_access() {
        let temp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("lab".parse().unwrap(), temp.path().to_owned());
        let mut jobs = Jobs::default();
        for m in [
            "tts_voices",
            "tts_preview",
            "make_audiobook",
            "install_voice",
        ] {
            let error = jobs.request(&ctx, m, json!({})).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::NotInstalled);
        }
        assert!(
            fake.calls
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.method == "made_folder")
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires a staged local voice and amp-narrator"]
    async fn packaged_voice_job() {
        assert!(voices::installed(Path::new("."), "af_heart"));
        let temp = tempfile::Builder::new()
            .prefix("lab-voice-")
            .tempdir()
            .unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("lab".parse().unwrap(), temp.path().to_owned());
        let root = temp.path().canonicalize().unwrap().join("made");
        fs::create_dir(&root).unwrap();
        fake.replies.lock().unwrap().extend([
            (
                "bookshelf.made_folder".into(),
                Outcome::Ok(json!({"path":root})),
            ),
            (
                "bookshelf.add_made".into(),
                Outcome::Ok(json!({"id":"a".repeat(64)})),
            ),
        ]);
        let path = temp.path().join("book.md");
        fs::write(
            &path,
            "# Intro\nHello there. Welcome to a short story.\n# Finale\nThe little bird flew home.",
        )
        .unwrap();
        let mut jobs = Jobs::default();
        let p = json!({"path":path,"title":"Generated","voice":"af_heart","speed":1.0,"author":null,"chapters_at_headings":true,"skip_notes":true});
        let preview = jobs
            .request(
                &ctx,
                "tts_preview",
                json!({"voice":"af_heart","speed":1.0,"path":path}),
            )
            .await
            .unwrap();
        assert!(
            preview["audio"]
                .as_str()
                .unwrap()
                .starts_with("data:audio/ogg;base64,")
        );
        jobs.request(&ctx, "make_audiobook", p).await.unwrap();
        let event = tokio::time::timeout(std::time::Duration::from_secs(120), async {
            loop {
                if let Some(v) = fake
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|a| a.data["state"] == "done" || a.data["state"] == "failed")
                    .cloned()
                {
                    break v.data;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(event["state"], "done", "{event}");
        let file = root.join("Generated/Generated.m4b");
        assert!(
            amp_pcm::decode(&file)
                .unwrap()
                .iter()
                .any(|s| s.abs() > 0.02)
        );
        let metadata: Value =
            serde_json::from_slice(&fs::read(file.with_extension("json")).unwrap()).unwrap();
        assert_eq!(metadata["chapters"].as_array().unwrap().len(), 2);
        assert_eq!(metadata["text"][0]["words"][0]["w"], "Hello");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn fixture_worker_resume_publish_and_cancel() {
        let temp = tempfile::Builder::new()
            .prefix("lab-jobs-")
            .tempdir()
            .unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("lab".parse().unwrap(), temp.path().to_owned());
        let root = temp.path().canonicalize().unwrap().join("made");
        fs::create_dir(&root).unwrap();
        fake.replies.lock().unwrap().extend([
            (
                "bookshelf.made_folder".into(),
                Outcome::Ok(json!({"path":root})),
            ),
            (
                "bookshelf.add_made".into(),
                Outcome::Ok(json!({"id":"a".repeat(64)})),
            ),
        ]);
        let path = temp.path().join("book.md");
        fs::write(
            &path,
            "# Intro\nOne two three four five.\n# Finale\nSix seven eight nine ten.",
        )
        .unwrap();
        let mut p = json!({"path":path,"title":"Generated","voice":"lab_fixture","speed":1.0,"author":null,"chapters_at_headings":true,"skip_notes":true});
        let mut jobs = Jobs::default();
        let preview = jobs
            .request(
                &ctx,
                "tts_preview",
                json!({"voice":"lab_fixture","speed":1.0,"path":path}),
            )
            .await
            .unwrap();
        assert!(
            preview["audio"]
                .as_str()
                .unwrap()
                .starts_with("data:audio/ogg;base64,")
        );
        for title in ["../other", "CON", "a/b", "x."] {
            let mut invalid = p.clone();
            invalid["title"] = json!(title);
            assert!(jobs.request(&ctx, "make_audiobook", invalid).await.is_err());
        }
        let answer = jobs
            .request(&ctx, "make_audiobook", p.clone())
            .await
            .unwrap();
        assert_eq!(answer["pages"], 1);
        let checkpoint = fs::read(temp.path().join("make-audiobook.json")).unwrap();
        drop(jobs);
        fs::remove_file(&path).unwrap();
        let mut jobs = Jobs::default();
        jobs.resume(ctx.clone());
        let wait = || async {
            tokio::time::timeout(std::time::Duration::from_secs(60), async {
                loop {
                    if let Some(v) = fake
                        .events
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|a| a.data["state"] == "done" || a.data["state"] == "failed")
                        .cloned()
                    {
                        return v.data;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap()
        };
        let event = wait().await;
        assert_eq!(event["state"], "done", "{event}");
        assert_eq!(event["job"], answer["job"]);
        assert_eq!(event["book"], "a".repeat(64));
        assert_eq!(event["done"], event["total"]);
        let file = root.join("Generated/Generated.m4b");
        let audio = amp_pcm::decode(&file).unwrap();
        let expected = answer["minutes"].as_f64().unwrap() * 60.;
        let duration = audio.len() as f64 / 96000.;
        assert!((duration - expected).abs() < 0.15);
        let metadata: Value =
            serde_json::from_slice(&fs::read(file.with_extension("json")).unwrap()).unwrap();
        assert_eq!(metadata["chapters"][1]["start"], 3.2);
        assert_eq!(metadata["text"][1]["words"][0]["t"], 3.2);
        assert!(metadata.get("author").is_none());
        assert_eq!(
            fake.calls.lock().unwrap().last().unwrap().params,
            json!({"path":file,"sidecar":true})
        );
        // Crash after publishing both files but before acknowledgement.
        let stamp = file.metadata().unwrap().modified().unwrap();
        fs::write(temp.path().join("make-audiobook.json"), checkpoint).unwrap();
        fake.events.lock().unwrap().clear();
        jobs.resume(ctx.clone());
        assert_eq!(wait().await["state"], "done");
        assert_eq!(file.metadata().unwrap().modified().unwrap(), stamp);
        fs::write(&path, "A new document.").unwrap();
        assert!(
            jobs.request(&ctx, "make_audiobook", p.clone())
                .await
                .is_err()
        );
        assert_eq!(file.metadata().unwrap().modified().unwrap(), stamp);
        p["title"] = json!("Cancelled");
        let answer = jobs.request(&ctx, "make_audiobook", p).await.unwrap();
        jobs.request(&ctx, "cancel", json!({"job":answer["job"]}))
            .await
            .unwrap();
        assert!(!temp.path().join("make-audiobook.json").exists());
        assert!(!root.join("Cancelled").exists());
        assert_eq!(
            fake.events.lock().unwrap().last().unwrap().data["state"],
            "cancelled"
        );
    }
}
