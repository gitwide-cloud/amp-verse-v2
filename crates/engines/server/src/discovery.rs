use super::*;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
const KIND: &str = "_ampverse._tcp.local.";
pub(super) fn name(ctx: &Ctx) -> String {
    ctx.settings().get()["name"]
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .ok()
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "AMP Verse".into())
        .chars()
        .take(48)
        .collect()
}
pub(super) fn private(ip: IpAddr) -> bool {
    lan(ip) && !ip.to_canonical().is_loopback()
}
fn matches_network(ip: IpAddr, interface: &if_addrs::IfAddr) -> bool {
    match (ip, interface) {
        (IpAddr::V4(a), if_addrs::IfAddr::V4(i)) => {
            i.ip.is_private()
                && !i.netmask.is_unspecified()
                && (a.to_bits() ^ i.ip.to_bits()) & i.netmask.to_bits() == 0
        }
        (IpAddr::V6(a), if_addrs::IfAddr::V6(i)) => {
            i.ip.is_unique_local()
                && !i.netmask.is_unspecified()
                && (a.to_bits() ^ i.ip.to_bits()) & i.netmask.to_bits() == 0
        }
        _ => false,
    }
}
pub(super) fn vpn_network(cidr: &str) -> Option<(u32, u32)> {
    let (network, prefix) = cidr.split_once('/')?;
    if !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix = prefix
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=32).contains(n))?;
    let network = network.parse::<std::net::Ipv4Addr>().ok()?;
    let mask = u32::MAX << (32 - prefix);
    let base = network.to_bits();
    (network.is_private()
        && base & !mask == 0
        && std::net::Ipv4Addr::from_bits(base | !mask).is_private())
    .then_some((base, mask))
}
pub(super) fn trusted_vpn(cfg: &Value, ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip.to_canonical() else {
        return false;
    };
    cfg["trusted_vpn"]
        .as_str()
        .and_then(vpn_network)
        .is_some_and(|(base, mask)| ip.to_bits() & mask == base)
}
pub(super) fn easy_pair(ctx: &Ctx, ip: IpAddr) -> bool {
    ctx.settings().get()["require_lan_code"] != true && same_lan(ip)
}
pub(super) fn same_lan(ip: IpAddr) -> bool {
    private(ip)
        && if_addrs::get_if_addrs()
            .is_ok_and(|interfaces| interfaces.iter().any(|i| matches_network(ip, &i.addr)))
}
pub(super) struct Mdns(ServiceDaemon);
impl Drop for Mdns {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}
pub(super) fn advertise(ctx: &Ctx, address: SocketAddr, cert: &str) -> Result<Mdns> {
    let daemon = Mdns(ServiceDaemon::new().map_err(|_| failed())?);
    daemon.refresh(ctx, address, cert)?;
    Ok(daemon)
}
impl Mdns {
    pub(super) fn refresh(&self, ctx: &Ctx, address: SocketAddr, cert: &str) -> Result<()> {
        let fp = transport::fingerprint(cert)?;
        let host = format!("amp-{}", &fp[..16]);
        let mut txt = HashMap::from([
            ("name".to_string(), name(ctx)),
            ("fp".to_string(), fp),
            ("version".to_string(), env!("CARGO_PKG_VERSION").to_string()),
            ("port".to_string(), address.port().to_string()),
        ]);
        for (i, chunk) in cert.as_bytes().chunks(220).enumerate() {
            txt.insert(
                format!("cert{i}"),
                String::from_utf8_lossy(chunk).into_owned(),
            );
        }
        let info = ServiceInfo::new(
            KIND,
            &host,
            &format!("{host}.local."),
            address.ip(),
            address.port(),
            txt,
        )
        .map_err(|_| failed())?;
        self.0.register(info).map_err(|_| failed())
    }
}
#[derive(Default)]
pub(super) struct Cache(HashMap<SocketAddr, (String, Value)>);
impl Cache {
    pub(super) async fn browse(&mut self) -> Result<Value> {
        let daemon = Mdns(ServiceDaemon::new().map_err(|_| failed())?);
        let events = daemon.0.browse(KIND).map_err(|_| failed())?;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, events.recv_async()).await {
            let ServiceEvent::ServiceResolved(info) = event else {
                continue;
            };
            let cert: String = (0..38)
                .map_while(|i| info.get_property_val_str(&format!("cert{i}")))
                .collect();
            let Ok(fp) = transport::fingerprint(&cert) else {
                continue;
            };
            if info.get_property_val_str("fp") != Some(fp.as_str()) {
                continue;
            }
            for ip in info.get_addresses() {
                let address = SocketAddr::new(ip.to_ip_addr(), info.get_port());
                if private(address.ip()) && (self.0.len() < 64 || self.0.contains_key(&address)) {
                    self.0.insert(address,(cert.clone(),json!({"address":address,"fingerprint":fp,"name":info.get_property_val_str("name").unwrap_or("AMP Verse"),"version":info.get_property_val_str("version").unwrap_or_default()})));
                }
            }
        }
        Ok(Value::Array(
            self.0.values().map(|(_, v)| v.clone()).collect(),
        ))
    }
    #[cfg(any(test, target_os = "android"))]
    pub(super) fn import_nsd(&mut self, rows: Vec<Value>) {
        for row in rows.into_iter().take(64) {
            let Ok(address) = parse::<SocketAddr>(row["address"].clone()) else {
                continue;
            };
            if !private(address.ip()) || address.port() == 0 {
                continue;
            }
            let Some(cert) = row["certificate"].as_str() else {
                continue;
            };
            let Ok(fp) = transport::fingerprint(cert) else {
                continue;
            };
            if row["fingerprint"] != fp {
                continue;
            }
            let Some(name) = row["name"].as_str().filter(|s| {
                !s.is_empty() && s.chars().count() <= 48 && !s.chars().any(char::is_control)
            }) else {
                continue;
            };
            let version = row["version"].as_str().unwrap_or_default();
            self.0.insert(
                address,
                (
                    cert.to_owned(),
                    json!({"address":address,"fingerprint":fp,"name":name,"version":version}),
                ),
            );
        }
    }

    pub(super) async fn resolve(&mut self, link: super::pair_link::Link) -> Result<Value> {
        if !link.valid() {
            return Err(bad());
        }
        let mut discovered = Self::default();
        #[cfg(target_os = "android")]
        {
            let plugin = MOBILE_VAULT.get().ok_or_else(failed)?;
            let scan = tokio::task::spawn_blocking(move || plugin(json!({"pairServices":true})));
            if let Ok(Ok(Some(rows))) =
                tokio::time::timeout(std::time::Duration::from_secs(5), scan).await
                && let Ok(rows) = serde_json::from_str(&rows)
            {
                discovered.import_nsd(rows);
            }
        }
        #[cfg(not(target_os = "android"))]
        discovered.browse().await?;
        let matched = discovered.matching(&link)?;
        *self = discovered;
        Ok(matched)
    }
    fn matching(&self, link: &super::pair_link::Link) -> Result<Value> {
        let mut found = Vec::new();
        let mut mismatch = false;
        for (addr, (_, info)) in &self.0 {
            let Some(actual) = info["fingerprint"].as_str() else {
                continue;
            };
            if !link.matches(info["name"].as_str().unwrap_or_default(), *addr, actual) {
                continue;
            }
            if link
                .fp
                .as_ref()
                .is_some_and(|fp| !fp.eq_ignore_ascii_case(actual))
            {
                mismatch = true;
                continue;
            }
            found.push(info.clone());
        }
        if !found.is_empty() {
            found.sort_by(|a, b| a["address"].as_str().cmp(&b["address"].as_str()));
            return Ok(Value::Array(found));
        }
        if mismatch {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "This isn't the server you scanned.",
            ));
        }
        Err(ApiError::new(
            ErrorCode::NotFound,
            format!(
                "Couldn't find {} on this Wi-Fi. Is the phone on the same network as the server?",
                link.host
            ),
        ))
    }

    pub(super) fn pin(&self, address: SocketAddr, fp: &Value) -> Result<String> {
        self.0
            .get(&address)
            .filter(|(_, v)| v["fingerprint"] == *fp)
            .map(|(cert, _)| cert.clone())
            .ok_or_else(|| ApiError::new(ErrorCode::Denied, "This isn't the server you scanned."))
    }
}
#[test]
fn scanned_pin_filters_duplicates_and_never_trusts_txt_alone() {
    let mut cache = Cache::default();
    let row = |address: &str, bytes: &str| {
        let cert = STANDARD.encode(bytes);
        json!({"name":"Pedro's PC","address":address,"certificate":cert,"fingerprint":transport::fingerprint(&cert).unwrap()})
    };
    let mut forged = row("192.168.0.9:18791", "forged");
    let first = row("192.168.0.2:18791", "first");
    let pin = first["fingerprint"].clone();
    forged["fingerprint"] = pin.clone();
    cache.import_nsd(vec![
        first,
        forged,
        row("192.168.0.3:18791", "second"),
        row("127.0.0.1:18791", "no"),
    ]);
    let link =
        |raw: &str| parse::<super::pair_link::Link>(super::parse_pair_link(raw).unwrap()).unwrap();
    assert_eq!(
        cache
            .matching(&link("ampverse://pedros-pc"))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let pinned = link(&format!(
        "ampverse://pedros-pc?fp={}",
        pin.as_str().unwrap()
    ));
    let found = cache.matching(&pinned).unwrap();
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["address"], "192.168.0.2:18791");
    assert!(found[0].get("certificate").is_none());
    assert!(
        cache
            .pin("192.168.0.3:18791".parse().unwrap(), &pin)
            .is_err()
    );
    let wrong = link(&format!(
        "ampverse://192.168.0.3:18791?fp={}",
        pin.as_str().unwrap()
    ));
    assert_eq!(
        cache.matching(&wrong).unwrap_err().message,
        "This isn't the server you scanned."
    );
    assert_eq!(
        cache
            .matching(&link("ampverse://missing"))
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
}
#[test]
fn subnet_restricts_pairing() {
    let interface = if_addrs::IfAddr::V4(if_addrs::Ifv4Addr {
        ip: "192.168.10.8".parse().unwrap(),
        netmask: "255.255.255.0".parse().unwrap(),
        prefixlen: 24,
        broadcast: None,
    });
    assert!(matches_network("192.168.10.9".parse().unwrap(), &interface));
    assert!(!matches_network(
        "192.168.11.9".parse().unwrap(),
        &interface
    ));
    assert!(private("192.168.11.9".parse().unwrap()));
    assert!(!same_lan("203.0.113.9".parse().unwrap()));
    assert!(!same_lan("127.0.0.1".parse().unwrap()));
}
