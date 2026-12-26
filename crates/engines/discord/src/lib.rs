pub mod gateway;
mod transport;
use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use ts_rs::TS;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the request parameters.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The operation could not be completed.")
}
fn parse<T: serde::de::DeserializeOwned>(p: Value) -> Result<T, ApiError> {
    serde_json::from_value(p).map_err(|_| bad())
}
use std::time::{Duration, Instant};
const COMMANDS: [&str; 6] = ["request", "playlists", "switch", "next", "playnow", "skip"];
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "This command is not allowed.")
}
#[derive(Deserialize, Serialize, TS)]
pub struct Roles {
    pub command: String,
    pub roles: Vec<String>,
}
#[derive(Serialize, TS)]
pub struct Status {
    pub paired: bool,
    pub guild: Option<String>,
}
#[derive(Serialize, TS)]
pub struct PairCode {
    pub code: String,
    pub expires_in: u32,
}
pub trait Vault: Send + Sync {
    fn load(&self) -> Result<String, ApiError> {
        Err(denied())
    }
    fn store(&self, token: &str) -> Result<(), ApiError>;
    fn clear(&self) -> Result<(), ApiError>;
}
pub struct OsVault;
impl OsVault {
    fn entry() -> Result<keyring::Entry, ApiError> {
        #[cfg(target_os = "linux")]
        if std::env::var("AMP_ADDON_ID").as_deref() == Ok("remote")
            && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none()
        {
            return Err(ApiError::new(
                ErrorCode::Failed,
                "Start Remote in a Linux user session with an available Secret Service vault.",
            ));
        }
        keyring::Entry::new("cloud.gitwide.ampverse.discord", "bot").map_err(|_| failed())
    }
}
impl Vault for OsVault {
    fn load(&self) -> Result<String, ApiError> {
        Self::entry()?.get_password().map_err(|_| {
            ApiError::new(
                ErrorCode::Failed,
                "Set the bot credential in the OS vault before connecting.",
            )
        })
    }
    fn store(&self, token: &str) -> Result<(), ApiError> {
        Self::entry()?.set_password(token).map_err(|_| failed())
    }
    fn clear(&self) -> Result<(), ApiError> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(failed()),
        }
    }
}
type Invitation = Arc<Mutex<Option<(String, Instant, u8)>>>;
pub struct Discord {
    vault: Arc<dyn Vault>,
    invite: Invitation,
    connection: Option<transport::Connection>,
}
impl Default for Discord {
    fn default() -> Self {
        Self {
            vault: Arc::new(OsVault),
            invite: Default::default(),
            connection: None,
        }
    }
}
fn id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit())
}
impl Discord {
    // Only the gateway adapter can supply verified Discord identities, roles and a credential.
    pub fn pair(
        &mut self,
        ctx: &Ctx,
        guild: &str,
        code: &str,
        token: &str,
    ) -> Result<(), ApiError> {
        let (key, deadline, tries) = self
            .invite
            .lock()
            .map_err(|_| failed())?
            .take()
            .ok_or_else(denied)?;
        if deadline <= Instant::now() || !id(guild) || token.trim().is_empty() {
            return Err(denied());
        }
        if code != key {
            if tries > 1 {
                *self.invite.lock().map_err(|_| failed())? = Some((key, deadline, tries - 1))
            }
            return Err(denied());
        }
        let mut s = ctx.settings().get();
        if !s["guild"].is_null() {
            return Err(denied());
        }
        self.vault.store(token)?;
        s["guild"] = json!(guild);
        if let Err(e) = ctx.settings().set(s) {
            self.vault.clear()?;
            return Err(e);
        }
        Ok(())
    }
    pub async fn command(
        &self,
        ctx: &Ctx,
        guild: &str,
        user: &str,
        roles: &[String],
        command: &str,
        item: Option<&str>,
    ) -> Result<Value, ApiError> {
        let s = ctx.settings().get();
        if !id(user) || s["guild"] != guild || !(COMMANDS.contains(&command) || command == "search")
        {
            return Err(denied());
        }
        if let Some(r) = s["roles"].get(if command == "search" {
            "request"
        } else {
            command
        }) {
            let allowed: Vec<String> = parse(r.clone())?;
            if !allowed.is_empty() && !roles.iter().any(|role| allowed.contains(role)) {
                return Err(denied());
            }
        }
        match ctx
            .ask(
                "remote",
                "discord_command",
                json!({"command":command,"guest":format!("discord-{user}"),"item":item}),
            )
            .await
        {
            Outcome::Ok(v) => Ok(v),
            Outcome::Error(e) if e.code == ErrorCode::NotInstalled && command == "request" => {
                Ok(json!("Requests are off here"))
            }
            Outcome::Error(e) => Err(e),
        }
    }
    async fn run(&mut self, m: &str, p: Value, ctx: &Ctx) -> Result<Value, ApiError> {
        let mut s = ctx.settings().get();
        match m {
            "connect" => self.connect(ctx, parse(p)?).await,
            "disconnect" => {
                self.disconnect().await;
                Ok(Value::Null)
            }
            "gateway_status" => Ok(self.gateway_status()),
            "status" => {
                let guild = s["guild"].as_str().map(str::to_owned);
                Ok(json!(Status {
                    paired: guild.is_some(),
                    guild
                }))
            }
            "pair_code" => {
                if !s["guild"].is_null() {
                    return Err(denied());
                }
                let code = format!(
                    "{:08}",
                    rand::Rng::gen_range(&mut rand::thread_rng(), 0..100000000u32)
                );
                *self.invite.lock().map_err(|_| failed())? =
                    Some((code.clone(), Instant::now() + Duration::from_secs(300), 5));
                Ok(json!(PairCode {
                    code,
                    expires_in: 300
                }))
            }
            "unpair" => {
                self.disconnect().await;
                *self.invite.lock().map_err(|_| failed())? = None;
                self.vault.clear()?;
                s["guild"] = Value::Null;
                s["roles"] = json!({});
                ctx.settings().set(s)?;
                Ok(Value::Null)
            }
            "set_roles" => {
                let r: Roles = parse(p)?;
                if !COMMANDS.contains(&r.command.as_str())
                    || r.roles.len() > 100
                    || !r.roles.iter().all(|r| id(r))
                {
                    return Err(bad());
                }
                s["roles"][r.command] = json!(r.roles);
                ctx.settings().set(s)?;
                Ok(Value::Null)
            }
            _ => Err(bad()),
        }
    }
}

#[async_trait::async_trait]
impl Engine for Discord {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "discord".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: vec![
                MethodSpec::local("pair_code"),
                MethodSpec::local("status"),
                MethodSpec::local("connect"),
                MethodSpec::local("disconnect"),
                MethodSpec::local("gateway_status"),
                MethodSpec::local("unpair"),
                MethodSpec::local("set_roles"),
            ],
            topics: vec![],
            module: Some("remote".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _ctx: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        match self.run(&r.method, r.params, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.disconnect().await;
        if let Ok(mut invite) = self.invite.lock() {
            *invite = None;
        }
    }
}
#[cfg(test)]
mod tests;
