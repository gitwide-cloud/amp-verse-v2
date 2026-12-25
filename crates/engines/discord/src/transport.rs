//! Explicitly started, guild-scoped Gateway v10 and interaction transport.
//! Never accept an endpoint, credential, guild member or role from the wire API.
use super::*;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Method, header};
use tokio::net::TcpStream;
use tokio_native_tls::{TlsConnector, TlsStream, native_tls};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use zeroize::Zeroizing;

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Connect {
    guild: String,
    #[serde(default)]
    register: bool,
}

pub(super) struct Connection {
    state: tokio::sync::watch::Receiver<&'static str>,
    guild: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort()
    }
}
impl Discord {
    pub(super) fn gateway_status(&self) -> Value {
        if let Some(c) = &self.connection {
            json!({"state":*c.state.borrow(),"guild":c.guild})
        } else {
            json!({"state":"stopped","guild":null})
        }
    }
    pub(super) async fn disconnect(&mut self) {
        if let Some(mut c) = self.connection.take() {
            c.task.abort();
            let _ = (&mut c.task).await;
        }
    }
    pub(super) async fn connect(&mut self, ctx: &Ctx, spec: Connect) -> Result<Value, ApiError> {
        if !id(&spec.guild) || spec.guild.starts_with('0') {
            return Err(bad());
        }
        let stored = ctx.settings().get();
        if !stored["guild"].is_null() && stored["guild"] != spec.guild {
            return Err(denied());
        }
        if self
            .connection
            .as_ref()
            .is_some_and(|c| !c.task.is_finished())
        {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Disconnect Discord before starting another session.",
            ));
        }
        let vault = self.vault.clone();
        let token = tokio::task::spawn_blocking(move || vault.load().map(Zeroizing::new))
            .await
            .map_err(|_| failed())??;
        if token.is_empty()
            || token.len() > 512
            || !token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(denied());
        }
        let client = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("DiscordBot (https://github.com/gitwide-cloud/amp-verse-v2, 2.0)")
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| failed())?;
        let mut worker = Self {
            invite: self.invite.clone(),
            vault: self.vault.clone(),
            connection: None,
        };
        let (tx, state) = tokio::sync::watch::channel("connecting");
        let guild = spec.guild.clone();
        let context = ctx.clone();
        let task = tokio::spawn(async move {
            let api = Http(client);
            if spec.register {
                tx.send_replace("registering");
                if register(&api, &spec.guild, &token).await.is_err() {
                    tx.send_replace("registration_failed");
                    return;
                }
            }
            let mut delay = 5;
            loop {
                tx.send_replace("connecting");
                if let Ok(Ok(mut socket)) = tokio::time::timeout(
                    Duration::from_secs(15),
                    Socket::open(api.clone(), &spec.guild, tx.clone()),
                )
                .await
                {
                    let _ = worker.serve_gateway(&context, &mut socket, &token).await;
                    if socket.fatal {
                        tx.send_replace("rejected");
                        return;
                    }
                    if *tx.borrow() == "connected" {
                        delay = 5;
                    }
                }
                tx.send_replace("reconnecting");
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(300);
            }
        });
        self.connection = Some(Connection { state, guild, task });
        Ok(self.gateway_status())
    }
}

#[async_trait::async_trait]
trait Api: Send + Sync {
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        auth: Option<&str>,
    ) -> Result<Value, ApiError>;
}
#[derive(Clone)]
struct Http(Client);
#[async_trait::async_trait]
impl Api for Http {
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        auth: Option<&str>,
    ) -> Result<Value, ApiError> {
        let mut request = self
            .0
            .request(method, format!("https://discord.com/api/v10{path}"));
        if let Some(token) = auth {
            let mut value =
                header::HeaderValue::from_str(&format!("Bot {token}")).map_err(|_| failed())?;
            value.set_sensitive(true);
            request = request.header(header::AUTHORIZATION, value);
        }
        if let Some(body) = body {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let mut response = request.send().await.map_err(|_| failed())?;
        if !response.status().is_success() {
            return Err(failed());
        }
        if auth.is_none() {
            return Ok(Value::Null);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                return Err(failed());
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| failed())
    }
}

async fn register(api: &dyn Api, guild: &str, token: &str) -> Result<(), ApiError> {
    let info = api
        .request(Method::GET, "/oauth2/applications/@me", None, Some(token))
        .await?;
    let app = info["id"].as_str().filter(|v| id(v)).ok_or_else(failed)?;
    let path = format!("/applications/{app}/guilds/{guild}/commands");
    let known = api.request(Method::GET, &path, None, Some(token)).await?;
    let known = known.as_array().ok_or_else(failed)?;
    for (name, description, option) in [
        ("pair", "Pair this server with AMP Verse", "code"),
        ("request", "Find and request a song", "song"),
        ("playlists", "List available playlists", ""),
        ("switch", "Start a playlist by ID", "playlist"),
        ("next", "Play a request next", "request"),
        ("playnow", "Play a request now", "request"),
        ("skip", "Skip the current song", ""),
    ] {
        if known.iter().any(|c| c["type"] == 1 && c["name"] == name) {
            continue;
        }
        let mut command = json!({"type":1,"name":name,"description":description});
        if !option.is_empty() {
            command["options"] = json!([{"name":option,"type":3,"required":true,"description":format!("AMP Verse {option}"),"max_length":256}]);
        }
        if name == "request" {
            command["options"][0]["autocomplete"] = json!(true);
        }
        if name == "pair" {
            command["default_member_permissions"] = json!("8");
        }
        api.request(Method::POST, &path, Some(command), Some(token))
            .await?;
    }
    Ok(())
}

struct Socket<A, S = TlsStream<TcpStream>> {
    api: A,
    guild: String,
    channel: WebSocketStream<S>,
    state: tokio::sync::watch::Sender<&'static str>,
    fatal: bool,
}
impl Socket<Http> {
    async fn open(
        api: Http,
        guild: &str,
        state: tokio::sync::watch::Sender<&'static str>,
    ) -> Result<Self, ApiError> {
        let host = "gateway.discord.gg";
        let tcp = TcpStream::connect((host, 443))
            .await
            .map_err(|_| failed())?;
        let tls = TlsConnector::from(native_tls::TlsConnector::new().map_err(|_| failed())?)
            .connect(host, tcp)
            .await
            .map_err(|_| failed())?;
        let bounds = WebSocketConfig::default()
            .max_message_size(Some(1024 * 1024))
            .max_frame_size(Some(1024 * 1024));
        let (channel, _) = tokio_tungstenite::client_async_with_config(
            "wss://gateway.discord.gg/?v=10&encoding=json",
            tls,
            Some(bounds),
        )
        .await
        .map_err(|_| failed())?;
        Ok(Self {
            api,
            guild: guild.into(),
            channel,
            state,
            fatal: false,
        })
    }
}
#[async_trait::async_trait]
impl<A: Api, S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> gateway::GatewayIo
    for Socket<A, S>
{
    fn accepts(&self, guild: &str) -> bool {
        self.guild == guild
    }
    fn ready(&mut self, _: &str) -> Result<(), ApiError> {
        self.state.send_replace("connected");
        Ok(())
    }
    async fn receive(&mut self) -> Result<Value, ApiError> {
        loop {
            match self
                .channel
                .next()
                .await
                .ok_or_else(failed)?
                .map_err(|_| failed())?
            {
                Message::Text(s) => return serde_json::from_str(&s).map_err(|_| bad()),
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Close(Some(frame)) => {
                    self.fatal = matches!(u16::from(frame.code), 4004 | 4010..=4014);
                    return Err(failed());
                }
                _ => return Err(failed()),
            }
        }
    }
    async fn send(&mut self, frame: Value) -> Result<(), ApiError> {
        tokio::time::timeout(
            Duration::from_secs(8),
            self.channel.send(Message::Text(frame.to_string().into())),
        )
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())
    }
    async fn defer(
        &mut self,
        interaction: &str,
        callback: &str,
        body: Value,
    ) -> Result<(), ApiError> {
        self.api
            .request(
                Method::POST,
                &format!("/interactions/{interaction}/{callback}/callback"),
                Some(body),
                None,
            )
            .await?;
        Ok(())
    }
    async fn edit(
        &mut self,
        application: &str,
        callback: &str,
        body: Value,
    ) -> Result<(), ApiError> {
        self.api
            .request(
                Method::PATCH,
                &format!("/webhooks/{application}/{callback}/messages/@original"),
                Some(body),
                None,
            )
            .await?;
        Ok(())
    }
}
