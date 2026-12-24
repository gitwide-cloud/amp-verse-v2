//! One-shot installer handoff. All fields arrive through a bounded UTF-16LE
//! pipe. No installer input belongs in diagnostics, files or process arguments.
use super::{Core, Host};
use amp_api::{Origin, Outcome, Request};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    path::Path,
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Complete setup in AMP Verse.")
}

struct Choices {
    folders: Vec<String>,
    home: String,
    password: String,
    network: bool,
}

fn decode(input: impl Read, server: bool) -> io::Result<Choices> {
    let mut data = Vec::new();
    input.take(65537).read_to_end(&mut data)?;
    if data.len() > 65536 || !data.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let words = data
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect::<Vec<_>>();
    let body = String::from_utf16(&words).map_err(|_| invalid())?;
    if body.contains(['\r', '\0']) {
        return Err(invalid());
    }
    let mut fields = body.split('\n');
    let folders = fields
        .next()
        .ok_or_else(invalid)?
        .split('|')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let home = fields.next().ok_or_else(invalid)?.to_string();
    let network = match fields.next() {
        Some("1") => true,
        Some("0") => false,
        _ => return Err(invalid()),
    };
    let password = fields.next().ok_or_else(invalid)?.to_owned();
    if fields.next().is_some()
        || folders.iter().any(|p| !Path::new(p).is_absolute())
        || !Path::new(&home).is_absolute()
        || ((server || network || !password.is_empty())
            && !(6..=4096).contains(&password.chars().count()))
    {
        return Err(invalid());
    }
    Ok(Choices {
        folders,
        home,
        network,
        password,
    })
}

async fn ask(core: &Core, engine: &str, method: &str, params: Value) -> io::Result<Value> {
    let request = Request {
        id: 1,
        engine: engine.parse().map_err(|_| invalid())?,
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match core.request(request, Origin::LocalUi).await.outcome {
        Outcome::Ok(value) => Ok(value),
        Outcome::Error(_) => Err(invalid()),
    }
}
async fn apply(core: &Core, host: Host, choices: Choices) -> io::Result<()> {
    if ask(core, "core", "setup_status", json!({})).await?["done"] == true {
        return Err(invalid());
    }
    let server = matches!(host, Host::Server);
    if server && ask(core, "server", "remote_status", json!({})).await?["admin_set"] == true {
        return Err(invalid());
    }
    let mut setup = ask(core, "core", "settings.get", json!({"engine":"core"})).await?;
    setup["setup_done"] = json!(false);
    ask(
        core,
        "core",
        "settings.set",
        json!({"engine":"core","value":setup}),
    )
    .await?;
    for path in choices.folders {
        ask(
            core,
            "library",
            "add_folder",
            json!({"path":path,"scan":false}),
        )
        .await?;
    }
    ask(core, "library", "set_home", json!({"path":choices.home})).await?;
    if !choices.password.is_empty() {
        ask(
            core,
            "remote",
            "enable_control",
            json!({"password":choices.password}),
        )
        .await?;
        if server {
            ask(
                core,
                "server",
                "admin_claim",
                json!({"password":choices.password}),
            )
            .await?;
        }
    }
    if server {
        ask(core, "server", "set_lan", json!({"on":choices.network})).await?;
    } else {
        // Desktop is a client. Do not opt it into Companion command polling.
        let mut settings = ask(core, "core", "settings.get", json!({"engine":"desktop"})).await?;
        settings["lan"] = json!(choices.network);
        ask(
            core,
            "core",
            "settings.set",
            json!({"engine":"desktop","value":settings}),
        )
        .await?;
    }
    ask(core, "core", "set_setup_done", json!({})).await?;
    Ok(())
}

pub async fn from_reader(core: &Core, host: Host, input: impl Read) -> io::Result<()> {
    apply(core, host, decode(input, matches!(host, Host::Server))?).await
}

pub async fn run(host: Host) -> io::Result<()> {
    let choices = decode(io::stdin().lock(), matches!(host, Host::Server))?;
    let core = super::start(host).await?;
    let result = apply(&core, host, choices).await;
    core.stop().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encode(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    #[test]
    fn bounded_unicode_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().display();
        let input = format!("{p}|{p}\n{p}\n1\n{}", "🎧".repeat(6));
        let choices = decode(encode(&input).as_slice(), true).unwrap();
        assert_eq!(choices.folders.len(), 2);
        assert!(choices.network);
        assert!(decode(encode(&format!("{p}\n{p}\n0\n")).as_slice(), true).is_err());
        assert!(decode(encode(&format!("{input}\nextra")).as_slice(), true).is_err());
        assert!(decode(vec![0; 65538].as_slice(), true).is_err());
    }
}
