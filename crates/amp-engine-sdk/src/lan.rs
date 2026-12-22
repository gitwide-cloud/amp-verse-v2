use std::net::{IpAddr, Ipv4Addr, UdpSocket};

pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private(),
        IpAddr::V6(v) => v.is_unique_local(),
    }
}

fn select(routes: impl IntoIterator<Item = IpAddr>) -> IpAddr {
    routes
        .into_iter()
        .find(|ip| private(*ip))
        .unwrap_or(Ipv4Addr::LOCALHOST.into())
}

/// Route selection only. UDP connect sends no traffic.
pub fn local_ip() -> IpAddr {
    if std::env::var_os("AMP_TEST_PROFILE").is_some() {
        return Ipv4Addr::LOCALHOST.into();
    }
    select(
        [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")]
            .into_iter()
            .filter_map(|(bind, target)| {
                let socket = UdpSocket::bind(bind).ok()?;
                socket.connect(target).ok()?;
                Some(socket.local_addr().ok()?.ip())
            }),
    )
}
#[test]
fn private_routes_only() {
    for host in ["192.168.1.20", "10.0.0.1", "172.31.0.4", "fd00::4"] {
        let ip = host.parse().unwrap();
        assert_eq!(select([ip]), ip);
    }
    for host in [
        "203.0.113.5",
        "100.64.0.1",
        "169.254.0.1",
        "2001:db8::1",
        "fe80::1",
    ] {
        assert!(select([host.parse().unwrap()]).is_loopback());
    }
    assert!(select([]).is_loopback());
}
