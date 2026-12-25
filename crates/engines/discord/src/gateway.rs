//! Discord Gateway v10 command session. Only the authenticated transport calls this adapter.
use super::*;

/// The host supplies a bounded, authenticated Discord socket and interaction callbacks.
/// receive must be cancellation safe. Never log frames or callback credentials.
#[async_trait::async_trait]
pub trait GatewayIo: Send {
    fn accepts(&self, _guild: &str) -> bool {
        true
    }
    fn ready(&mut self, _application: &str) -> Result<(), ApiError> {
        Ok(())
    }
    async fn receive(&mut self) -> Result<Value, ApiError>;
    async fn send(&mut self, frame: Value) -> Result<(), ApiError>;
    async fn defer(
        &mut self,
        interaction: &str,
        callback: &str,
        body: Value,
    ) -> Result<(), ApiError>;
    async fn edit(
        &mut self,
        application: &str,
        callback: &str,
        body: Value,
    ) -> Result<(), ApiError>;
}

impl Discord {
    /// Drive one connection. On disconnect the host backs off and starts a fresh session.
    pub async fn serve_gateway(
        &mut self,
        ctx: &Ctx,
        io: &mut dyn GatewayIo,
        credential: &str,
    ) -> Result<(), ApiError> {
        if credential.trim().is_empty() {
            return Err(denied());
        }
        let hello = tokio::time::timeout(Duration::from_secs(15), io.receive())
            .await
            .map_err(|_| failed())??;
        if hello["op"] != 10 {
            return Err(bad());
        }
        let ms = hello["d"]["heartbeat_interval"]
            .as_u64()
            .filter(|n| (1000..=120000).contains(n))
            .ok_or_else(bad)?;
        let period = Duration::from_millis(ms);
        let first = tokio::time::Instant::now()
            + Duration::from_millis(rand::Rng::gen_range(&mut rand::thread_rng(), 0..ms));
        let mut ticks = tokio::time::interval_at(first, period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        io.send(json!({"op":2,"d":{"token":credential,"intents":0,"properties":{"os":std::env::consts::OS,"browser":"AMP Verse","device":"AMP Verse"}}})).await?;
        let mut seq = None;
        let mut pending = false;
        let mut app = None;
        loop {
            let event = tokio::select! {
                _=ticks.tick()=> {
                    if pending {return Err(failed())}
                    io.send(json!({"op":1,"d":seq})).await?;
                    pending=true;
                    continue
                }
                frame=io.receive()=>frame?
            };
            match event["op"].as_u64() {
                Some(11) => pending = false,
                Some(1) => {
                    io.send(json!({"op":1,"d":seq})).await?;
                    pending = true;
                }
                Some(7 | 9) => return Ok(()),
                Some(0) => {
                    let serial = event["s"].as_u64().ok_or_else(bad)?;
                    if seq.is_some_and(|n| serial <= n) {
                        continue;
                    }
                    seq = Some(serial);
                    let d = &event["d"];
                    match event["t"].as_str() {
                        Some("READY") if app.is_none() => {
                            app = Some(
                                d["application"]["id"]
                                    .as_str()
                                    .filter(|s| id(s))
                                    .ok_or_else(bad)?
                                    .to_owned(),
                            );
                            io.ready(app.as_deref().ok_or_else(bad)?)?;
                        }
                        Some("INTERACTION_CREATE")
                            if matches!(d["type"].as_u64(), Some(2 | 4))
                                && d["data"]["type"] == 1 =>
                        {
                            if !d["guild_id"]
                                .as_str()
                                .is_some_and(|guild| io.accepts(guild))
                            {
                                continue;
                            }
                            let Some(application) = app.as_deref() else {
                                continue;
                            };
                            if d["application_id"] != application {
                                continue;
                            }
                            let Some(interaction) = d["id"].as_str().filter(|s| id(s)) else {
                                continue;
                            };
                            let Some(callback) = d["token"].as_str().filter(|s| {
                                !s.is_empty()
                                    && s.len() <= 512
                                    && s.bytes()
                                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                            }) else {
                                continue;
                            };
                            if d["type"] == 4 {
                                let choices = tokio::time::timeout(
                                    Duration::from_millis(1400),
                                    self.autocomplete(ctx, d),
                                )
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .unwrap_or_default();
                                io.defer(
                                    interaction,
                                    callback,
                                    json!({"type":8,"data":{"choices":choices}}),
                                )
                                .await?;
                                continue;
                            }
                            io.defer(interaction, callback, json!({"type":5,"data":{"flags":64}}))
                                .await?;
                            let content = match self.slash(ctx, d, credential).await {
                                Ok(answer) => answer,
                                Err(_) => "Command unavailable or not allowed.".into(),
                            };
                            io.edit(
                                application,
                                callback,
                                json!({"content":content,"allowed_mentions":{"parse":[]}}),
                            )
                            .await?;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn member(d: &Value) -> Result<(&str, &str, Vec<String>), ApiError> {
        let guild = d["guild_id"]
            .as_str()
            .filter(|s| id(s))
            .ok_or_else(denied)?;
        let user = d["member"]["user"]["id"]
            .as_str()
            .filter(|s| id(s))
            .ok_or_else(denied)?;
        let roles: Vec<String> = parse(d["member"]["roles"].clone())?;
        if roles.len() > 250 || !roles.iter().all(|s| id(s)) {
            return Err(denied());
        }
        Ok((guild, user, roles))
    }

    pub(super) async fn autocomplete(&self, ctx: &Ctx, d: &Value) -> Result<Vec<Value>, ApiError> {
        let (guild, user, roles) = Self::member(d)?;
        let data = &d["data"];
        let [field] = data["options"].as_array().ok_or_else(bad)?.as_slice() else {
            return Err(bad());
        };
        if data["name"] != "request"
            || field["name"] != "song"
            || field["type"] != 3
            || field["focused"] != true
        {
            return Err(bad());
        }
        let query = field["value"].as_str().ok_or_else(bad)?.trim();
        if query.is_empty() || query.len() > 128 || query.chars().any(char::is_control) {
            return Err(bad());
        }
        let page = self
            .command(ctx, guild, user, &roles, "search", Some(query))
            .await?;
        Ok(page["songs"]
            .as_array()
            .ok_or_else(failed)?
            .iter()
            .filter_map(|row| {
                let key = row["id"].as_str().filter(|v| {
                    !v.is_empty() && v.len() <= 100 && !v.chars().any(char::is_control)
                })?;
                let title = row["title"].as_str()?;
                let artist = row["artist"].as_str().unwrap_or_default();
                let label = format!("{title} {artist}")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect::<String>();
                if label.trim().is_empty() {
                    return None;
                }
                Some(json!({"name":label.trim(),"value":key}))
            })
            .take(25)
            .collect())
    }

    async fn slash(&mut self, ctx: &Ctx, d: &Value, credential: &str) -> Result<String, ApiError> {
        let (guild, user, roles) = Self::member(d)?;
        let data = &d["data"];
        let cmd = data["name"].as_str().ok_or_else(bad)?;
        let options = data["options"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let item = match (cmd, options) {
            ("playlists" | "skip", []) => None,
            ("pair" | "request" | "switch" | "next" | "playnow", [opt]) if opt["type"] == 3 => {
                let expected = match cmd {
                    "pair" => "code",
                    "request" => "song",
                    "switch" => "playlist",
                    _ => "request",
                };
                if opt["name"] != expected {
                    return Err(bad());
                }
                Some(
                    opt["value"]
                        .as_str()
                        .filter(|v| {
                            !v.trim().is_empty()
                                && v.len() <= 256
                                && !v.chars().any(char::is_control)
                        })
                        .ok_or_else(bad)?,
                )
            }
            _ => return Err(bad()),
        };
        if cmd == "pair" {
            // Require the Discord administrator bit before consuming the invitation.
            if !d["member"]["permissions"]
                .as_str()
                .and_then(|v| v.parse::<u128>().ok())
                .is_some_and(|permissions| permissions & 8 != 0)
            {
                return Err(denied());
            }
            self.pair(ctx, guild, item.ok_or_else(bad)?, credential)?;
            return Ok("Paired.".into());
        }
        let result = self.command(ctx, guild, user, &roles, cmd, item).await?;
        if cmd == "playlists" {
            let rows = result.as_array().ok_or_else(failed)?;
            if rows.is_empty() {
                return Ok("No playlists.".into());
            }
            let mut answer = String::new();
            for row in rows {
                let name = row["name"].as_str().ok_or_else(failed)?;
                let key = row["id"].as_str().ok_or_else(failed)?;
                let line = format!("{name} ({key})\n");
                if answer.len() + line.len() > 1900 {
                    answer.push('…');
                    break;
                }
                answer.push_str(&line);
            }
            return Ok(answer);
        }
        Ok(if result == "Requests are off here" {
            "Requests are off here"
        } else if result["pending"].is_string() {
            "Waiting for approval."
        } else {
            "Accepted."
        }
        .into())
    }
}
