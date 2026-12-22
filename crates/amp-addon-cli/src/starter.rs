use amp_api::EngineId;
use serde_json::json;
use std::{fs, path::Path};

const ENGINE: &str = r#"use serde_json::{Value,json};
use std::io::{self,BufRead,Write};

fn main()->Result<(), Box<dyn std::error::Error>> {
    let manifest:Value=serde_json::from_slice(&std::fs::read("addon.json")?)?;
    let mut out=io::stdout().lock();
    for line in io::stdin().lock().lines(){
        let req:Value=serde_json::from_str(&line?)?;
        if req["kind"]!="request"{continue;}
        let id=&req["id"];
        let reply=match req["method"].as_str(){
            Some("hello")=>json!({"kind":"reply","id":id,"ok":{"manifest":manifest}}),
            Some("ping")=>json!({"kind":"reply","id":id,"ok":{"alive":true}}),
            Some("stop")=>json!({"kind":"reply","id":id,"ok":null}),
            _=>json!({"kind":"reply","id":id,"error":{"code":"not_implemented","message":"Unknown method."}}),
        };
        writeln!(out,"{reply}")?;
        out.flush()?;
        if req["method"]=="stop"{break;}
    }
    Ok(())
}
"#;

pub fn create(id: &str, kinds: &str) -> Result<(), String> {
    let engine = EngineId::new(id).map_err(|_| "Use a community.publisher.name ID")?;
    if !engine.is_community() {
        return Err("Use a community.publisher.name ID".into());
    }
    let web = match kinds {
        "engine" => false,
        "engine,screen.web" | "screen.web,engine" => true,
        _ => return Err("Choose engine or engine,screen.web".into()),
    };
    let (platform, exe) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => ("windows-x64", "starter.exe"),
        ("linux", "x86_64") => ("linux-x64", "starter"),
        ("linux", "aarch64") => ("linux-arm64", "starter"),
        _ => return Err("Generate a project on Windows x64 or Linux x64/ARM64".into()),
    };
    let root = Path::new(id);
    fs::create_dir(root).map_err(|_| "Choose an unused, writable project folder")?;
    let package = root.join("package");
    let entry = format!("bin/{platform}/{exe}");
    let mut manifest = json!({"api":1,"id":id,"name":id,"title":id,"version":"0.1.0","publisher":{"name":id.split('.').nth(1)},"description":"Example engine","provides":kinds.split(',').collect::<Vec<_>>(),"entry":{(platform):entry},"uses":{},"permissions":[],"exports":[{"name":"ping","params":{"type":"object"},"reply":{"type":"object","properties":{"alive":{"type":"boolean"}}},"callers":[]}],"min_app":"2.0.0-alpha.14"});
    if web {
        manifest["web"] = json!("web/index.html");
    }
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        fs::create_dir_all(package.join("bin").join(platform))?;
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname=\"starter\"\nversion=\"0.1.0\"\nedition=\"2024\"\n[dependencies]\nserde_json=\"1\"\n[workspace]\n",
        )?;
        fs::write(root.join("src/main.rs"), ENGINE)?;
        if web {
            fs::create_dir(package.join("web"))?;
            fs::write(
                package.join("web/index.html"),
                "<!doctype html><meta charset=utf-8><title>Example</title><h1>Example add-on</h1>",
            )?;
        }
        fs::write(
            package.join("addon.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
        let mut image = png::Encoder::new(fs::File::create(package.join("icon.png"))?, 256, 256);
        image.set_color(png::ColorType::Grayscale);
        image
            .write_header()?
            .write_image_data(&vec![96; 256 * 256])?;
        fs::write(
            package.join("README.md"),
            "This starter answers ping. It requests no permissions. Replace this text before distribution.",
        )?;
        fs::write(
            root.join("README.md"),
            format!(
                "# {id}\n\nRun `cargo build --release` from this project folder. Copy `target/release/{exe}` to `package/{entry}`. Check the publisher, license notices, icon and README before distribution.\n\n```\namp-addon pack package --out {id}.ampaddon\namp-addon check {id}.ampaddon\namp-addon run {id}.ampaddon --fake-core --call ping {{}}\n```\n"
            ),
        )?;
        Ok(())
    };
    write().map_err(|_| "Could not write the starter project".to_owned())
}
