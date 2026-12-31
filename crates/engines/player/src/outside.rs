use super::*;

pub(super) struct Preview {
    voice: Box<Mixer>,
    resume: bool,
}
impl Mixer {
    pub(super) fn render_preview(&mut self, out: &mut [f32]) -> bool {
        if let Some(preview) = &mut self.preview {
            preview.voice.settings.volume = self.settings.volume;
            preview.voice.render(out);
            return true;
        }
        false
    }
    pub(super) fn preview_tick(&mut self, ctx: &Ctx) {
        let Some(preview) = &self.preview else { return };
        if preview.voice.status == Status::Stopped {
            self.stop_preview(ctx, true);
        } else {
            let pos = preview.voice.position();
            ctx.announce(
                "player.preview",
                json!({"state":preview.voice.status,"seconds":pos.seconds,"duration":pos.duration}),
            );
        }
    }
    pub(super) fn stop_preview(&mut self, ctx: &Ctx, resume: bool) {
        if let Some(preview) = self.preview.take() {
            let pos = preview.voice.position();
            ctx.announce(
                "player.preview",
                json!({"state":"stopped","seconds":pos.seconds,"duration":pos.duration}),
            );
            if resume && preview.resume && self.status == Status::Paused {
                self.status = Status::Playing;
                self.changed(ctx, false);
            }
        }
    }
    pub(super) fn report(&self) -> Value {
        let mut state = self.state_json();
        if self.status == Status::Stopped
            && self
                .episode
                .as_ref()
                .is_some_and(|s| s.request.episode.starts_with("server:") && s.interrupted())
        {
            state["stream_interrupted"] = json!(true);
        }
        if self.stream_boundary().is_some() {
            state["advancing_stream"] = json!(true);
        }
        if let Some(stream) = &self.episode
            && let Some((title, artist)) = &stream.label
        {
            state["title"] = json!(title);
            state["artist"] = json!(artist);
        }
        if let Some(meta) = &self.file
            && meta["song"] == state["song"]
        {
            state["title"] = meta["title"].clone();
            state["artist"] = meta["artist"].clone();
        }
        state
    }
}
impl Player {
    pub(super) async fn outside(
        &mut self,
        ctx: &Ctx,
        name: &str,
        p: Value,
    ) -> Result<Value, ApiError> {
        if name == "preview_stop" {
            let resume = p["resume_main"].as_bool().ok_or_else(bad)?;
            self.mixer.lock().unwrap().stop_preview(ctx, resume);
            return Ok(Value::Null);
        }
        if name == "preview_control" {
            let mut m = self.mixer.lock().unwrap();
            let voice = &mut m.preview.as_mut().ok_or_else(bad)?.voice;
            match p["action"].as_str() {
                Some("pause") => voice.status = Status::Paused,
                Some("resume") => voice.status = Status::Playing,
                Some("seek") => {
                    let seconds = p["seconds"]
                        .as_f64()
                        .filter(|v| (0.0..=voice.position().duration).contains(v))
                        .ok_or_else(bad)?;
                    voice.rewind((seconds * RATE as f64).round() as usize);
                }
                _ => return Err(bad()),
            }
            m.preview_tick(ctx);
            return Ok(Value::Null);
        }
        let (clip, meta, start) = if name == "preview" && p.get("song").is_some() {
            let id = p["song"].as_str().ok_or_else(bad)?;
            let from = p["from"].as_f64().filter(|v| *v >= 0.).ok_or_else(bad)?;
            let mut clip = load(ctx, id).await?;
            let start = (from * RATE as f64).round() as usize;
            if start >= clip.frames() {
                return Err(bad());
            }
            clip.samples.truncate((start + 5 * RATE) * 2);
            (clip, Value::Null, start)
        } else {
            let path = std::path::PathBuf::from(p["path"].as_str().ok_or_else(bad)?);
            let (clip, meta) = tokio::task::spawn_blocking(move || {
                let file = decode::opened(&path).map_err(|_| failed())?;
                let mut title = file.title;
                if path.starts_with("/proc/self/fd")
                    && path.file_name().and_then(|s| s.to_str()) == Some(title.as_str())
                    && let Some(stem) = p["name"]
                        .as_str()
                        .and_then(|name| std::path::Path::new(name).file_stem())
                        .and_then(|s| s.to_str())
                {
                    title = stem.to_owned();
                }
                let meta = json!({"song":file.id,"title":title,"artist":file.artist});
                let lufs = dsp::measure(&file.samples);
                Ok::<_, ApiError>((
                    Clip {
                        samples: file.samples,
                        lufs,
                    },
                    meta,
                ))
            })
            .await
            .map_err(|_| failed())??;
            (clip, meta, 0)
        };
        if self
            .output
            .as_ref()
            .is_none_or(|d| d.lock().unwrap().failed())
        {
            let device = self.mixer.lock().unwrap().settings.device_id.clone();
            self.open(&device)?;
        }
        if name == "play_file" {
            self.remember(None);
        }
        {
            let mut m = self.mixer.lock().unwrap();
            // Save audiobook progress before an external file pauses or replaces the book.
            if name == "preview" {
                m.checkpoint(ctx);
                let resume =
                    m.status == Status::Playing || m.preview.as_ref().is_some_and(|p| p.resume);
                if m.status == Status::Playing {
                    m.status = Status::Paused;
                }
                let mut voice = Box::new(Mixer {
                    current: Some(clip),
                    status: Status::Playing,
                    settings: m.settings.clone(),
                    ..Default::default()
                });
                voice.rewind(start);
                m.preview = Some(Preview { voice, resume });
                m.changed(ctx, false);
                m.preview_tick(ctx);
            } else {
                m.stop_preview(ctx, false);
                m.reset();
                m.ids = vec![meta["song"].as_str().ok_or_else(failed)?.to_owned()];
                m.index = 0;
                m.file = Some(meta);
                m.current = Some(clip);
                m.status = Status::Playing;
                m.changed(ctx, true);
            }
        }
        self.watch(ctx.clone());
        Ok(Value::Null)
    }
}
