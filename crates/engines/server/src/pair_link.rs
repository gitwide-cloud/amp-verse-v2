use serde_json::{Value, json};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

pub(super) fn slug(name: &str) -> String {
    let mut result = String::new();
    for c in name.chars() {
        if result.len() == 63 {
            break;
        }
        if c.is_ascii_alphanumeric() {
            result.push(c.to_ascii_lowercase());
        } else if !matches!(c, '\'' | '’') && !result.is_empty() && !result.ends_with('-') {
            result.push('-');
        }
    }
    if result.ends_with('-') {
        result.pop();
    }
    if result.is_empty() {
        "amp-verse".into()
    } else {
        result
    }
}

fn label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
fn valid(host: &str, port: Option<u16>, fp: Option<&str>) -> bool {
    if fp.is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
        return false;
    }
    match port {
        None => label(host),
        Some(0) => false,
        Some(_) => {
            host.parse::<IpAddr>().is_ok()
                || (host.len() <= 253
                    && host
                        .strip_suffix(".local")
                        .is_some_and(|h| h.split('.').all(label)))
        }
    }
}

/// Parse data from an external intent without URL normalization or DNS lookups.
pub fn parse_pair_link(uri: &str) -> Option<Value> {
    if uri.len() > 350 || !uri.is_ascii() {
        return None;
    }
    let raw = uri.strip_prefix("ampverse://")?;
    let (authority, fp) = match raw.split_once('?') {
        Some((a, q)) => (a, Some(q.strip_prefix("fp=")?)),
        None => (raw, None),
    };
    let (host, port) = if let Some((host, port)) = authority.rsplit_once(':') {
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let host = if let Some(v6) = host.strip_prefix('[') {
            v6.strip_suffix(']')?.parse::<Ipv6Addr>().ok()?.to_string()
        } else {
            if host.contains(':') {
                return None;
            }
            host.to_ascii_lowercase()
        };
        (host, Some(port.parse::<u16>().ok()?))
    } else {
        (authority.to_ascii_lowercase(), None)
    };
    valid(&host, port, fp)
        .then(|| json!({"host":host,"port":port,"fp":fp.map(str::to_ascii_lowercase)}))
}

/// Both cold and warm Android launches use this payload after native confirmation.
/// Keep the original link for server.connect, which independently verifies the target.
pub fn pair_intent(raw: &str) -> Option<Value> {
    let params = if raw.starts_with('{') {
        serde_json::from_str::<Value>(raw).ok()?
    } else {
        json!({"link":raw})
    };
    let link = params["link"].as_str()?;
    if let Some(mut parsed) = parse_pair_link(link) {
        parsed["link"] = json!(link);
        return Some(parsed);
    }
    // Only private invitations support the optional VPN address override.
    let (address, _, _) = super::manual_pair::parse_manual(&params).ok()?;
    Some(json!({"link":link,"address":address}))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Link {
    pub host: String,
    pub port: Option<u16>,
    pub fp: Option<String>,
}
impl Link {
    pub fn valid(&self) -> bool {
        valid(&self.host, self.port, self.fp.as_deref())
    }
    pub fn matches(&self, name: &str, addr: SocketAddr, actual: &str) -> bool {
        match self.port {
            Some(port) => {
                port == addr.port()
                    && (self.host.parse::<IpAddr>().ok() == Some(addr.ip())
                        || self.host == format!("amp-{}.local", &actual[..16]))
            }
            None => self.host == slug(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_pair_intent_payloads() {
        let link = format!("ampverse://Pedros-PC?fp={}", "AB".repeat(32));
        let expected = json!({"link":link,"host":"pedros-pc","port":null,"fp":"ab".repeat(32)});
        assert_eq!(pair_intent(&link), Some(expected.clone()));
        let wrapped = json!({"link":link, "address":"192.168.0.3:1234","code":"ignored"});
        assert_eq!(pair_intent(&wrapped.to_string()), Some(expected));
        let private = json!({
            "link":format!("ampverse://192.168.0.3:18791?fp={}&code=12345678","ab".repeat(32)),
            "address":"192.168.0.4:18791"
        });
        assert_eq!(pair_intent(&private.to_string()), Some(private));
        for invalid in [
            "https://example.test",
            "ampverse://server?fp=x",
            "ampverse://[::1]:0",
        ] {
            assert_eq!(pair_intent(&json!({"link":invalid}).to_string()), None);
        }
    }

    #[test]
    fn server_slugs() {
        assert_eq!(slug("Pedro's PC"), "pedros-pc");
        assert_eq!(slug("  Héllo -- 🎵 Room "), "h-llo-room");
        assert_eq!(slug(" 🎶 "), "amp-verse");
        assert_eq!(slug(&"a".repeat(65)).len(), 63);
        assert_eq!(slug(&format!("{} b", "a".repeat(62))), "a".repeat(62));
    }
    #[test]
    fn strict_pairing_intents() {
        let fp = "AB".repeat(32);
        for uri in [
            "ampverse://pedros-pc",
            "ampverse://192.168.1.1:1",
            "ampverse://amp-test.local:65535",
            "ampverse://[fd00::2]:18791",
        ] {
            assert!(parse_pair_link(uri).is_some());
            let data = parse_pair_link(&format!("{uri}?fp={fp}")).unwrap();
            assert_eq!(data["fp"], fp.to_lowercase());
            assert!(serde_json::from_value::<Link>(data).unwrap().valid());
        }
        for raw in [
            "javascript:alert(1)",
            "https://pc",
            "ampverse://",
            "ampverse://host.local",
            "ampverse://127.0.0.1",
            "ampverse://pc:1",
            "ampverse://a.local:0",
            "ampverse://a.local:+1",
            "ampverse://a.local:65536",
            "ampverse://[::1]",
            "ampverse://fd00::2:80",
            "ampverse://a.local:8/",
            "ampverse://a.local:42#x",
            "ampverse://a..local:7",
            "ampverse://user@a.local:7",
            "ampverse://evil.com:7",
            "ampverse://pc?fp=fff",
            "ampverse://pc?token=1",
            "ampverse://%70c",
            "ampverse://pc\n",
        ] {
            assert!(parse_pair_link(raw).is_none(), "{raw}");
        }
    }
}
