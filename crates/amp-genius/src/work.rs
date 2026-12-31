use super::*;
use std::time::Duration;
// Only known messages may leave the worker. Never pass decoder or OS details to clients.
fn reason(code: ErrorCode, text: &str) -> (&'static str, &'static str) {
    match (code, text) {
        (ErrorCode::Timeout, _) => (
            "timeout",
            "Analysis timed out. Try again when the server is responding.",
        ),
        (ErrorCode::NotFound, _) => (
            "unreadable",
            "Could not read the audio file. Check the folder and try again.",
        ),
        (_, "No audible signal.") => ("decode", "No audible signal."),
        (_, "Cannot decode this track.") => ("decode", "Cannot decode this track."),
        (_, "The file changed during analysis. Try again.") => {
            ("changed", "The file changed during analysis. Try again.")
        }
        _ => (
            "internal",
            "Genius could not finish this analysis. Try again.",
        ),
    }
}
// A full inbox must not strand the queue. Completed or cancelled serials are ignored.
async fn deliver(ctx: &Ctx, message: Value) {
    while let Outcome::Error(e) = ctx.ask("genius", "complete", &message).await {
        if !matches!(e.code, ErrorCode::Busy | ErrorCode::Timeout) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn identify(
    ctx: &Ctx,
    role: Role,
    id: &str,
    scan: &Value,
    by_sound: bool,
) -> Result<Value> {
    let online = ctx.settings().get()["online"] == true;
    let key = if online {
        vault::read(&ctx.data_dir(), role)
    } else {
        None
    };
    ask(ctx,"quick","identify",json!({"id":id,"online":online,"by_sound":by_sound,"key":key,"fingerprint":scan["fingerprint"],"duration":scan["duration"]})).await
}
async fn run(
    ctx: &Ctx,
    role: Role,
    job: &wire::Job,
    input: Option<PathBuf>,
    weights: [f64; 4],
    fields: Value,
) -> Result<Value> {
    let id = job.id.as_str();
    let stage = job.stage.as_str();
    let scan_lyrics = !matches!(job.priority, Priority::Deck) && input.is_none();
    let song = if input.is_some() {
        Value::Null
    } else {
        ask(ctx, "library", "song", json!({"id":id})).await?
    };
    let shared = song["path"].as_str().is_some_and(|path| {
        path.starts_with(r"\\?\UNC\") || (path.starts_with(r"\\") && !path.starts_with(r"\\?\"))
    });
    if shared {
        let claim = ctx
            .ask(
                "library",
                "apply_analysis",
                json!({"id":id,"checkout":true}),
            )
            .await;
        match claim {
            Outcome::Ok(v) if v["checkout"] == "owned" => (),
            Outcome::Ok(v) if v["checkout"] == "complete" => {
                return Ok(v);
            }
            Outcome::Ok(v) if v["checkout"] == "busy" => return Ok(json!({"checkout":"busy"})),
            _ => return Ok(json!({"checkout":"unavailable"})),
        }
    }
    let folder = song["path"]
        .as_str()
        .and_then(|s| std::path::Path::new(s).parent());
    let features =
        json!({"genre":song["tags"]["genre"],"artist":song["tags"]["artist"],"folder":folder});
    let priors = learning::Db::open(&ctx.data_dir())?.priors(&features)?;
    if stage == "quick" {
        if input.is_none() {
            ask(
                ctx,
                "library",
                "apply_analysis",
                json!({"id":id,"state":"running"}),
            )
            .await?;
        }
        let mut scan = ask(
            ctx,
            "quick",
            "scan",
            json!({"id":id,"priors":priors,"input":input}),
        )
        .await?;
        let fingerprint = scan
            .as_object_mut()
            .ok_or_else(failed)?
            .remove("fingerprint");
        let reply = ask(
            ctx,
            "genius",
            "complete",
            json!({"serial":fields,"stage":"quick","data":scan,"features":features}),
        )
        .await?;
        if reply != true {
            return Err(failed());
        }
        scan["fingerprint"] = json!(fingerprint);
        let mut result =
            if role == Role::Desktop && ctx.settings().get()["paired"] == true || input.is_some() {
                json!({"identify":"offline"})
            } else {
                identify(ctx, role, id, &scan, false)
                    .await
                    .unwrap_or(json!({"identify":"offline"}))
            };
        if shared {
            result["checkout"] = json!("owned");
        }
        return Ok(result);
    }
    let quick: serde_json::Map<String, Value> = fields
        .as_object()
        .ok_or_else(failed)?
        .iter()
        .map(|(k, v)| (k.clone(), v["value"].clone()))
        .collect();
    loop {
        let v = ask(
            ctx,
            "deep",
            "analyze",
            json!({"id":id,"priors":priors,"weights":weights,"quick":quick,"input":input,"scan_lyrics":scan_lyrics}),
        )
        .await?;
        if v["pending"] != true {
            return Ok(v);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
fn put(fields: &mut Value, k: &str, v: &Value, source: &str, c: f64) {
    if !v.is_null() && (source == "manual" || fields[k]["source"] != "manual") {
        fields[k] = json!({"value":v,"source":source,"confidence":c.clamp(0.,1.)})
    }
}
fn mbid(raw: &str) -> Result<Value> {
    let s = raw.trim().trim_end_matches('/');
    let (name, id) = if let Some(r) = s.strip_prefix("https://musicbrainz.org/release/") {
        ("release_mbid", r)
    } else {
        (
            "mbid",
            s.strip_prefix("https://musicbrainz.org/recording/")
                .unwrap_or(s),
        )
    };
    if id.len() != 36
        || !id.bytes().enumerate().all(|(n, b)| {
            if matches!(n, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(bad());
    }
    Ok(json!({(name):id}))
}
impl Genius {
    pub(super) async fn interrupt(&mut self, ctx: &Ctx) {
        if let Some(t) = self.task.take() {
            t.abort();
            self.serial += 1;
            let id = &self.jobs[0].id;
            if self.role == Role::Phone && id.starts_with("server:") {
                return;
            }
            if self.jobs[0].stage == "deep" {
                let _ = ctx.ask("deep", "cancel", json!({"id":id})).await;
            }
            let _ = ctx
                .ask(
                    "library",
                    "apply_analysis",
                    json!({"id":id,"state":"waiting","interrupt":true}),
                )
                .await;
            Self::checkin(ctx, id).await;
        }
    }
    pub(super) fn schedule(&mut self, ctx: &Ctx) {
        if self.task.is_some() || self.jobs.is_empty() {
            return;
        }
        let now = tokio::time::Instant::now();
        // Keep delayed work in the existing queue. Prefer the first ready job,
        // sleeping only if every runnable track is waiting on a shared file.
        let mut next = None;
        for (pos, j) in self.jobs.iter().enumerate() {
            if (self.paused || (self.live && j.stage == "deep"))
                && !matches!(j.priority, Priority::Deck)
            {
                continue;
            }
            let due = self.checkout_backoff.get(&j.id).map_or(now, |entry| {
                if entry.0 == 0 && !matches!(j.priority, Priority::Normal) {
                    now
                } else {
                    entry.1
                }
            });
            if due <= now {
                next = Some((pos, now));
                break;
            }
            if next.is_none_or(|(_, best)| due < best) {
                next = Some((pos, due));
            }
        }
        let Some((pos, due)) = next else {
            return;
        };
        self.jobs.rotate_left(pos);
        let job = self.jobs[0].clone();
        let id = job.id.as_str();
        let stage = job.stage.as_str();
        self.serial += 1;
        let serial = self.serial;
        let role = self.role;
        let path = self.input_path(id);
        let ctx = ctx.clone();
        if role == Role::Phone {
            self.phone_progress = Default::default();
            let progress = self.phone_progress.clone();
            let upload = self.phone_uploads.contains(id);
            let done = self.phone_done;
            let total = done + self.jobs.len();
            self.task = Some(tokio::spawn(async move {
                let reply = transfer::phone(&ctx, &job, done, total, upload, &progress).await;
                let error = reply.as_ref().err();
                let message = json!({"serial":serial,"stage":"received","data":reply.as_ref().ok(),"error":error.map(|e|&e.message),"code":error.map(|e|e.code)});
                deliver(&ctx, message).await;
            }));
            return;
        }
        ctx.announce("genius.progress", json!({"id":id,"stage":stage}));
        let input = self.db().and_then(|db| {
            Ok((
                db.weights()?,
                if stage == "quick" {
                    json!(serial)
                } else {
                    db.read(id)?
                },
            ))
        });
        self.task = Some(tokio::spawn(async move {
            if due > now {
                tokio::time::sleep_until(due).await;
            }
            let result = match input {
                Ok((weights, fields)) => run(&ctx, role, &job, path, weights, fields).await,
                Err(e) => Err(e),
            };
            let code = result.as_ref().err().map(|e| e.code);
            let message = result.as_ref().err().map(|e| reason(e.code, &e.message).1);
            let data = result.ok();
            let stage = if job.stage == "quick" {
                "identified"
            } else {
                "deep"
            };
            deliver(
                &ctx,
                json!({"serial":serial,"stage":stage,"data":data,"code":code,"error":message}),
            )
            .await;
        }));
    }
    pub(super) async fn complete(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        if self.task.is_none() || p["serial"] != self.serial {
            return Ok(json!(false));
        }
        let id = self.jobs[0].id.clone();
        let stage = p["stage"].as_str().ok_or_else(bad)?;
        if stage == "quick" {
            let fields = self.db()?.read(&id)?;
            self.db()?.save(&id, &fields, &p["features"])?;
            let merged = self.merge(ctx, &id, stage, p["data"].clone()).await;
            // A rejected online tag must not discard the completed scan or skip the grid.
            if stage == "identified" && matches!(&merged, Err(e) if e.code==ErrorCode::BadParams) {
                self.merge(ctx, &id, stage, json!({"identify":"needs_check"}))
                    .await
            } else {
                merged
            }?;
            return Ok(json!(true));
        }
        self.task = None;
        let mut job = self.jobs.remove(0);
        if self.role == Role::Phone {
            self.phone_done += 1;
            self.phone_uploads.remove(&id);
            let fields = &p["data"];
            let error = if fields.as_object().is_none_or(|v| v.is_empty()) {
                Some(
                    p["error"]
                        .as_str()
                        .unwrap_or("No analysis was returned.")
                        .to_owned(),
                )
            } else if let Err(e) = self.receive(&id, fields) {
                Some(format!("Could not cache the analysis. {}", e.message))
            } else if id.starts_with("server:") {
                // The remote preparation file belongs to the server. Only cache on the phone.
                None
            } else if let Err(e) = ask(
                ctx,
                "library",
                "apply_analysis",
                json!({"id":id,"state":"done","fields":fields}),
            )
            .await
            {
                Some(format!(
                    "Could not save the analysis in Library. {}",
                    e.message
                ))
            } else {
                None
            };
            let success = error.is_none();
            let (kind, detail) = reason(
                parse(p["code"].clone()).unwrap_or(ErrorCode::Failed),
                error.as_deref().unwrap_or_default(),
            );
            if success {
                ctx.announce("genius.done", json!({"id":id,"stage":"deep"}));
            } else if !id.starts_with("server:") {
                let _ = ctx
                    .ask(
                        "library",
                        "apply_analysis",
                        json!({"id":id,"state":"failed","analysis_error":detail,"analysis_error_code":kind}),
                    )
                    .await;
            }
            let state = if success { "done" } else { "failed" };
            let code = if success {
                Value::Null
            } else if p["code"].is_null() {
                json!("failed")
            } else {
                p["code"].clone()
            };
            ctx.announce("genius.progress",json!({"id":id,"done":self.phone_done,"total":self.phone_done+self.jobs.len(),"state":state,"stage":state,"message":error,"code":code,"analysis_error":(!success).then_some(detail),"analysis_error_code":(!success).then_some(kind)}));
            return Ok(json!(success));
        }
        let attempts = self.checkout_backoff.remove(&id).map_or(0, |entry| entry.0);
        if matches!(
            p["data"]["checkout"].as_str(),
            Some("busy" | "complete" | "unavailable")
        ) {
            // A checkout may have completed after the caller timed out.
            if p["data"]["checkout"] == "unavailable" {
                Self::checkin(ctx, &id).await;
            }
            if p["data"]["checkout"] == "complete"
                && let Some(shared) = p["data"]["fields"].as_object()
            {
                let db = self.db()?;
                let mut fields = db.read(&id)?;
                for (name, value) in shared {
                    if fields[name]["source"] != "manual" {
                        fields[name] = value.clone();
                    }
                }
                db.save(&id, &fields, &db.features(&id)?)?;
                ctx.announce("genius.done", json!({"id":id,"stage":"deep"}));
            }
            let retry = p["data"]["checkout"] != "complete" && attempts < 3;
            if retry {
                let due = tokio::time::Instant::now() + Duration::from_secs(1 << attempts);
                self.checkout_backoff
                    .insert(id.clone(), (attempts + 1, due));
                self.jobs.push(job);
            }
            ctx.announce(
                "genius.progress",
                json!({"id":id,"stage":p["data"]["checkout"],"retrying":retry}),
            );
            return Ok(json!(true));
        }
        let result = if p["data"].is_null() {
            let code = parse::<ErrorCode>(p["code"].clone()).unwrap_or(ErrorCode::Failed);
            Err(ApiError::new(
                code,
                reason(code, p["error"].as_str().unwrap_or_default()).1,
            ))
        } else {
            let merged = self.merge(ctx, &id, stage, p["data"].clone()).await;
            // A rejected online tag must not discard the completed scan or skip the grid.
            if stage == "identified" && matches!(&merged, Err(e) if e.code==ErrorCode::BadParams) {
                self.merge(ctx, &id, stage, json!({"identify":"needs_check"}))
                    .await
            } else {
                merged
            }
        };
        if result.is_err() || stage == "deep" {
            self.inputs.remove(&id);
        }
        if let Err(err) = result {
            let (kind, detail) = reason(err.code, &err.message);
            let transient = matches!(
                err.code,
                ErrorCode::Timeout
                    | ErrorCode::Busy
                    | ErrorCode::RateLimited
                    | ErrorCode::NotInstalled
            );
            let state = if transient { "waiting" } else { "failed" };
            let mut effective = json!(state);
            if !transfer::uploaded(&id)
                && let Outcome::Ok(report) = ctx
                    .ask("library", "apply_analysis", json!({"id":id,"state":state,"analysis_error":detail,"analysis_error_code":kind}))
                    .await
                && report["state"].is_string()
            {
                effective = report["state"].clone();
            }
            let step = if p["data"].is_null() {
                job.stage.as_str()
            } else {
                stage
            };
            ctx.announce("genius.progress",json!({"id":id,"stage":"failed","operation":step,"code":err.code,"state":effective,"retryable":transient,"message":detail,"analysis_error":detail,"analysis_error_code":kind}));
            return Err(err);
        } else if stage == "identified" {
            if p["data"]["checkout"] == "owned" {
                job.stage = "deep".into();
                if self.live && !matches!(job.priority, Priority::Deck) {
                    Self::checkin(ctx, &id).await;
                }
                self.jobs.insert(0, job);
                return Ok(json!(true));
            }
            job.stage = "deep".into();
            self.jobs.push(job);
            self.jobs
                .sort_by_key(|j| (j.priority as u8, j.stage == "deep"));
        } else if stage == "deep" {
            Self::checkin(ctx, &id).await;
        }
        Ok(json!(true))
    }
    async fn checkin(ctx: &Ctx, id: &str) {
        let _ = ctx
            .ask("library", "apply_analysis", json!({"id":id,"checkin":true}))
            .await;
    }
    pub(super) async fn merge(
        &mut self,
        ctx: &Ctx,
        id: &str,
        stage: &str,
        data: Value,
    ) -> Result<()> {
        let mut fields = self.db()?.read(id)?;
        let mut tags = Value::Null;
        if stage == "identified" {
            let best = &data["candidates"][0];
            let c = best["score"].as_f64().unwrap_or_default();
            put(&mut fields, "identify", &data["identify"], "online", c);
            put(&mut fields, "candidates", &data["candidates"], "online", c);
            if c >= 0.9 && fields["identity"]["source"] != "manual" {
                put(&mut fields, "identity", best, "online", c);
                if fields["tags"]["source"] != "manual" {
                    tags = best.clone();
                    put(&mut fields, "tags", &tags, "online", c)
                }
            } else if data["needs_check"] == true || data["identify"] == "needs_check" {
                ctx.announce(
                    "genius.needs_check",
                    json!({"id":id,"reason":"Check the recording match."}),
                )
            }
        } else {
            for (k, v) in data.as_object().ok_or_else(failed)? {
                if k.ends_with("confidence") || k == "fingerprint" {
                    continue;
                }
                let c = data[format!("{k}_confidence")]
                    .as_f64()
                    .or_else(|| data["confidence"].as_f64())
                    .unwrap_or(0.5);
                put(&mut fields, k, v, stage, c)
            }
        }
        if transfer::uploaded(id) {
            return self
                .db()?
                .save(id, &fields, &json!({"complete":stage=="deep"}));
        }
        self.persist(
            ctx,
            id,
            &fields,
            tags,
            if stage == "deep" { "done" } else { "running" },
        )
        .await?;
        ctx.announce("genius.done", json!({"id":id,"stage":stage}));
        if self.paired {
            let p = json!({"id":id,"fields":fields,"stage":stage});
            if forward(ctx, "upload", p.clone()).await.is_err() {
                self.db()?.enqueue("upload", &p)?
            }
        }
        Ok(())
    }
    async fn persist(
        &mut self,
        ctx: &Ctx,
        id: &str,
        fields: &Value,
        tags: Value,
        state: &str,
    ) -> Result<()> {
        let s = ctx.settings().get();
        let state = if fields
            .as_object()
            .is_some_and(|o| o.values().any(|v| v["source"] == "manual"))
        {
            "yours"
        } else {
            state
        };
        let mut p = json!({"id":id,"state":state,"fields":fields});
        if !tags.is_null() {
            p["tags"] = tags;
            let owner = self.assisting.as_deref() != Some(id);
            p["write_tags"] = json!(owner && s["write_tags"] == true);
            p["organize"] = json!(owner && s["organize"] == true)
        }
        ask(ctx, "library", "apply_analysis", p).await?;
        let features = self.db()?.features(id)?;
        self.db()?.save(id, fields, &features)
    }
    pub(super) async fn edit_analysis(&mut self, ctx: &Ctx, id: &str, p: &Value) -> Result<Value> {
        let mut fields = self.db()?.read(id)?;
        let mut patch = json!({});
        let restore = p["restore"] == true;
        if restore {
            for k in ["bpm", "key", "energy", "mood", "vocal", "beat_offset"] {
                if fields[k]["editor"] == true {
                    patch[k] = fields[k]["previous"].clone();
                    if patch[k].is_null() {
                        fields.as_object_mut().ok_or_else(bad)?.remove(k);
                    } else {
                        fields[k] = patch[k].clone();
                    }
                }
            }
        } else {
            for (k, value) in p["changes"].as_object().ok_or_else(bad)? {
                let valid = match k.as_str() {
                    "key" => {
                        Self::validate_manual("set_key", &json!({"id":id,"key":value})).is_ok()
                    }
                    "bpm" => value.as_f64().is_some_and(|n| (20.0..=400.0).contains(&n)),
                    "beat_offset" => value.as_f64().is_some_and(|n| (0.0..=600.0).contains(&n)),
                    "energy" => value.as_f64().is_some_and(|n| (1.0..=10.0).contains(&n)),
                    "mood" => value
                        .as_str()
                        .is_some_and(|v| !v.trim().is_empty() && v.len() <= 100),
                    "vocal" => value.is_boolean(),
                    _ => false,
                };
                if !valid {
                    return Err(bad());
                }
                let previous = if fields[k]["editor"] == true {
                    &fields[k]["previous"]
                } else {
                    &fields[k]
                };
                patch[k] = json!({"value":value,"source":"manual","confidence":1.0,"editor":true,"previous":previous});
                fields[k] = patch[k].clone();
            }
        }
        if patch == json!({}) {
            return Err(bad());
        }
        let state = if fields
            .as_object()
            .ok_or_else(bad)?
            .values()
            .any(|f| f["source"] == "manual")
        {
            "yours"
        } else if fields["bpm"]["value"].is_number() {
            "done"
        } else {
            "waiting"
        };
        ask(
            ctx,
            "library",
            "apply_analysis",
            json!({"id":id,"state":state,"fields":patch,"restore_editor":restore}),
        )
        .await?;
        let features = self.db()?.features(id)?;
        self.db()?.save(id, &fields, &features)?;
        ctx.announce("genius.done", json!({"id":id,"stage":state}));
        Ok(fields)
    }
    pub(super) fn validate_manual(m: &str, p: &Value) -> Result<()> {
        if p["id"].as_str().is_none_or(|id| id.trim().is_empty()) {
            return Err(bad());
        }
        match m {
            "set_key" => {
                let key = p["key"].as_str().ok_or_else(bad)?;
                if !key
                    .strip_suffix(['A', 'B'])
                    .and_then(|s| s.parse::<u8>().ok())
                    .is_some_and(|n| (1..=12).contains(&n))
                {
                    return Err(bad());
                }
            }
            "set_grid" => {
                let g = &p["grid"];
                if !g["bpm"]
                    .as_f64()
                    .is_some_and(|b| (20.0..=400.).contains(&b))
                    || !g["beat_offset"].is_number()
                {
                    return Err(bad());
                }
            }
            "set_tags" if p["tags"].is_object() => {}
            "accept_id" if p["candidate"].is_object() => {}
            "accept_id" => {
                mbid(p["candidate"].as_str().ok_or_else(bad)?)?;
            }
            "reject_id" => {}
            _ => return Err(bad()),
        }
        Ok(())
    }
    pub(super) async fn manual(&mut self, ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
        Self::validate_manual(m, &p)?;
        let id = p["id"].as_str().ok_or_else(bad)?;
        let mut fields = self.db()?.read(id)?;
        let mut tags = Value::Null;
        let (name, kind, v) = match m {
            "set_key" => ("key", "key_fix", p["key"].clone()),
            "set_grid" => {
                let g = &p["grid"];
                for k in ["bpm", "beat_offset", "beats", "downbeats"] {
                    put(&mut fields, k, &g[k], "manual", 1.)
                }
                ("grid", "grid_shift", g.clone())
            }
            "set_tags" if p["tags"].is_object() => {
                tags = p["tags"].clone();
                ("tags", "tag_edit", tags.clone())
            }
            "accept_id" => {
                let candidate = &p["candidate"];
                tags = if let Some(s) = candidate.as_str() {
                    mbid(s)?
                } else if candidate.is_object()
                    && fields["candidates"]["value"]
                        .as_array()
                        .is_some_and(|a| a.contains(candidate))
                {
                    candidate.clone()
                } else {
                    return Err(bad());
                };
                put(&mut fields, "identify", &json!("matched"), "manual", 1.);
                ("identity", "id_accept", tags.clone())
            }
            "reject_id" => {
                put(
                    &mut fields,
                    "identify",
                    &json!("unidentified"),
                    "manual",
                    1.,
                );
                ("identity", "id_reject", json!(false))
            }
            _ => return Err(bad()),
        };
        let before = fields[name]["value"].clone();
        put(&mut fields, name, &v, "manual", 1.);
        self.persist(ctx, id, &fields, tags, "yours").await?;
        let features = self.db()?.features(id)?;
        self.learn(
            ctx,
            wire::Feedback {
                id: id.into(),
                kind: kind.into(),
                before,
                after: v,
                features,
            },
        )?;
        Ok(fields)
    }
}
