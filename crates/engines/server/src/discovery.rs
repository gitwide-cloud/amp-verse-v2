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
fn private(ip: IpAddr) -> bool {
    lan(ip) && !ip.is_loopback()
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
    let daemon = Mdns(ServiceDaemon::new().map_err(|_| failed())?);
    daemon.0.register(info).map_err(|_| failed())?;
    Ok(daemon)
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
    pub(super) fn pin(&self, address: SocketAddr, fp: &Value) -> Result<String> {
        self.0
            .get(&address)
            .filter(|(_, v)| v["fingerprint"] == *fp)
            .map(|(cert, _)| cert.clone())
            .ok_or_else(denied)
    }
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
    assert!(!same_lan("203.0.113.9".parse().unwrap()));
    assert!(!same_lan("127.0.0.1".parse().unwrap()));
}
