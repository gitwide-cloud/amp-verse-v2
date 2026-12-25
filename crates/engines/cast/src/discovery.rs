use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Speaker {
    pub id: String,
    pub ip: Ipv4Addr,
    pub port: u16,
    #[serde(rename = "fn")]
    pub name: String,
    #[serde(rename = "md", default)]
    model: String,
    #[serde(rename = "ca", default)]
    capabilities: String,
}
impl Speaker {
    pub fn parse(row: Value) -> Option<Self> {
        let mut s: Self = serde_json::from_value(row).ok()?;
        if !s.ip.is_private()
            || s.port == 0
            || s.id.is_empty()
            || s.id.len() > 64
            || !s.id.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'-')
            || s.name.trim().is_empty()
            || [&s.name, &s.model]
                .iter()
                .any(|v| v.len() > 255 || v.chars().any(char::is_control))
            || (!s.capabilities.is_empty() && s.capabilities.parse::<u32>().is_err())
        {
            return None;
        }
        s.id = format!("google-{}", s.id.to_ascii_lowercase());
        Some(s)
    }
    pub fn note(&self) -> Option<String> {
        match self.model.as_str() {
            "Google Cast Group" => Some("Speaker group".into()),
            "" => None,
            _ => Some(self.model.clone()),
        }
    }
}

#[cfg(not(target_os = "android"))]
pub async fn scan() -> Option<Vec<Speaker>> {
    use mdns_sd::{ServiceDaemon, ServiceEvent};
    struct Browser(ServiceDaemon);
    impl Drop for Browser {
        fn drop(&mut self) {
            let _ = self.0.shutdown();
        }
    }
    let browser = Browser(ServiceDaemon::new().ok()?);
    let events = browser.0.browse("_googlecast._tcp.local.").ok()?;
    let until = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut speakers = Vec::new();
    while let Ok(event) = tokio::time::timeout_at(until, events.recv_async()).await {
        let ServiceEvent::ServiceResolved(info) = event.ok()? else {
            continue;
        };
        let txt = |key: &str| info.get_property_val_str(key).unwrap_or_default();
        for address in info.get_addresses() {
            let IpAddr::V4(ip) = address.to_ip_addr() else {
                continue;
            };
            if let Some(s) = Speaker::parse(
                json!({"id":txt("id"),"fn":txt("fn"),"md":txt("md"),"ca":txt("ca"),"ip":ip,"port":info.get_port()}),
            ) {
                speakers.push(s);
                break;
            }
        }
        if speakers.len() >= 64 {
            break;
        }
    }
    Some(speakers)
}

#[cfg(target_os = "android")]
static NSD: std::sync::OnceLock<Box<dyn Fn() -> Option<String> + Send + Sync>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub fn register_cast_discovery(f: impl Fn() -> Option<String> + Send + Sync + 'static) {
    let _ = NSD.set(Box::new(f));
}

#[cfg(target_os = "android")]
pub async fn scan() -> Option<Vec<Speaker>> {
    let callback = NSD.get()?;
    let response = tokio::time::timeout(
        Duration::from_secs(6),
        tokio::task::spawn_blocking(callback),
    )
    .await
    .ok()?
    .ok()??;
    let rows: Vec<Value> = serde_json::from_str(&response).ok()?;
    Some(
        rows.into_iter()
            .take(64)
            .filter_map(Speaker::parse)
            .collect(),
    )
}
