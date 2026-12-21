//! Shared LAN discovery and UPnP AVTransport for AMP Cast and the desktop Cast picker.
use std::io::Read;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

fn renderer_url(value: &str) -> Result<url::Url, String> {
    let parsed = url::Url::parse(value.trim()).map_err(|error| error.to_string())?;
    if parsed.scheme() != "http"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("Expected a local HTTP address for the speaker".into());
    }
    Ok(parsed)
}

fn describe_bytes(location: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    const MAX_DESCRIPTION_BYTES: u64 = 1024 * 1024;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    let mut response = agent
        .get(location)
        .call()
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_DESCRIPTION_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_DESCRIPTION_BYTES {
        return Err("Speaker description is too large".into());
    }
    Ok(bytes)
}

#[derive(Clone, Debug)]
pub struct Renderer {
    pub name: String,
    pub control: String,
    pub service: String,
    pub host: String,
}
fn child(node: roxmltree::Node<'_, '_>, name: &str) -> String {
    node.children()
        .find(|n| n.tag_name().name() == name)
        .and_then(|n| n.text())
        .unwrap_or("")
        .trim()
        .into()
}
pub fn receiver_name(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.len() > 160
        || raw.chars().any(char::is_control)
        || raw.contains("://")
        || raw.contains('@')
        || raw.contains(char::from(92))
        || raw.contains('?')
        || raw.contains('=')
        || raw.starts_with('/')
        || raw.contains("//")
    {
        return "DLNA speaker".into();
    }
    let human = raw
        .split_whitespace()
        .filter(|word| {
            let token = word.trim_matches(['(', ')', '[', ']', ',', ';']);
            token.parse::<std::net::IpAddr>().is_err()
                && word
                    .trim_matches(['(', ')', ',', ';'])
                    .parse::<std::net::SocketAddr>()
                    .is_err()
        })
        .collect::<Vec<_>>()
        .join(" ");
    let human = human.trim_start_matches(|c: char| c == '-' || c.is_whitespace());
    // A spaced slash is a human room separator. Unspaced slashes look like paths.
    let human = human.replace(" / ", " · ");
    if human.is_empty() || human.len() > 160 || human.contains('/') {
        "DLNA speaker".into()
    } else {
        human
    }
}
pub fn description(location: &str, xml: &str) -> Result<Renderer, String> {
    let location = renderer_url(location)?;
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let service = doc
        .descendants()
        .find(|n| {
            n.tag_name().name() == "service"
                && child(*n, "serviceType").starts_with("urn:schemas-upnp-org:service:AVTransport:")
        })
        .ok_or("Device has no AVTransport service")?;
    let base = doc
        .descendants()
        .find(|n| n.tag_name().name() == "URLBase")
        .and_then(|n| n.text())
        .and_then(|v| renderer_url(v).ok())
        .unwrap_or(location.clone());
    let control = base
        .join(&child(service, "controlURL"))
        .map_err(|e| e.to_string())?;
    if !control.username().is_empty()
        || control.password().is_some()
        || control.host_str() != location.host_str()
        || control.scheme() != "http"
    {
        return Err("Renderer control URL must stay on the discovered device".into());
    }
    let device = service
        .ancestors()
        .find(|n| n.tag_name().name() == "device")
        .ok_or("Missing renderer device")?;
    Ok(Renderer {
        name: receiver_name(&child(device, "friendlyName")),
        control: control.to_string(),
        service: child(service, "serviceType"),
        host: location.host_str().ok_or("Missing renderer host")?.into(),
    })
}
pub fn discover() -> Result<Vec<Renderer>, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let message=b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:service:AVTransport:1\r\n\r\n";
    for _ in 0..2 {
        socket
            .send_to(message, "239.255.255.250:1900")
            .map_err(|e| e.to_string())?;
    }
    let start = Instant::now();
    let mut locations = Vec::new();
    let mut buffer = [0u8; 8192];
    while start.elapsed() < Duration::from_secs(4) {
        if let Ok((n, source)) = socket.recv_from(&mut buffer) {
            let response = String::from_utf8_lossy(&buffer[..n]);
            for line in response.lines() {
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("location")
                    && let Ok(u) = renderer_url(value.trim())
                    && matches!(source.ip(),std::net::IpAddr::V4(ip) if ip.is_private())
                    && u.host_str() == Some(source.ip().to_string().as_str())
                    && locations.len() < 64
                    && !locations.contains(&u.to_string())
                {
                    locations.push(u.to_string());
                }
            }
        }
    }
    let mut devices = Vec::new();
    for location in locations {
        let remaining = Duration::from_secs(10).saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break;
        }
        if let Ok(data) = describe_bytes(&location, remaining.min(Duration::from_secs(2)))
            && let Ok(xml) = std::str::from_utf8(&data)
            && let Ok(device) = description(&location, xml)
            && !devices
                .iter()
                .any(|d: &Renderer| d.control == device.control)
        {
            devices.push(device);
        }
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(devices)
}
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
pub fn soap(device: &Renderer, action: &str, arguments: &str) -> Result<String, String> {
    let body = format!(
        r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{}"><InstanceID>0</InstanceID>{arguments}</u:{action}></s:Body></s:Envelope>"#,
        escape(&device.service)
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    let mut response = agent
        .post(&device.control)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{}#{action}\"", device.service))
        .send(body.as_bytes())
        .map_err(|e| format!("{} rejected {action}: {e}", device.name))?;
    let mut xml = String::new();
    response
        .body_mut()
        .as_reader()
        .take(128 * 1024)
        .read_to_string(&mut xml)
        .map_err(|e| e.to_string())?;
    if let Ok(doc) = roxmltree::Document::parse(&xml)
        && doc.descendants().any(|n| n.tag_name().name() == "Fault")
    {
        let reason = doc
            .descendants()
            .find(|n| {
                n.tag_name().name() == "errorDescription" || n.tag_name().name() == "faultstring"
            })
            .and_then(|n| n.text())
            .unwrap_or("Unsupported action or audio format");
        return Err(format!("{} rejected {action}: {reason}", device.name));
    }
    Ok(xml)
}
pub fn play(device: &Renderer, url: &str) -> Result<(), String> {
    let metadata = format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="amp-live" parentID="0" restricted="1"><dc:title>AMP Verse live audio</dc:title><upnp:class>object.item.audioItem.audioBroadcast</upnp:class><res protocolInfo="http-get:*:audio/wav:*">{}</res></item></DIDL-Lite>"#,
        escape(url)
    );
    soap(
        device,
        "SetAVTransportURI",
        &format!(
            "<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
            escape(url),
            escape(&metadata)
        ),
    )?;
    soap(device, "Play", "<Speed>1</Speed>")?;
    Ok(())
}
pub fn transport_playing(device: &Renderer, expected_uri: &str) -> Result<bool, String> {
    let xml = soap(device, "GetTransportInfo", "")?;
    let doc = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
    let state = doc
        .descendants()
        .find(|n| n.tag_name().name() == "CurrentTransportState")
        .and_then(|n| n.text())
        .ok_or("Renderer omitted transport state")?;
    if state != "PLAYING" {
        return Ok(false);
    }
    media_uri_matches(device, expected_uri)
}

pub fn media_uri_matches(device: &Renderer, expected_uri: &str) -> Result<bool, String> {
    let xml = soap(device, "GetMediaInfo", "")?;
    let doc = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
    Ok(doc
        .descendants()
        .find(|n| n.tag_name().name() == "CurrentURI")
        .and_then(|n| n.text())
        == Some(expected_uri))
}
// A transient failed poll does not erase a recent receiver confirmation.
