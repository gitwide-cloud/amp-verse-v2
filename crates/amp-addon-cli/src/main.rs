#[cfg(not(target_os = "android"))]
mod fake;
#[cfg(not(target_os = "android"))]
mod guide;
#[cfg(not(target_os = "android"))]
mod local_index;
mod starter;
use amp_addons::{archive::inspect, pack::pack};
use std::{env, path::Path, process::ExitCode};

#[cfg(not(target_os = "android"))]
fn publish(source: &Path, output: Option<&Path>) -> Result<(), String> {
    let mut node = std::process::Command::new("node");
    node.arg(if output.is_some() {
        "tools/addon-build.mjs"
    } else {
        "tools/addon-publish.mjs"
    })
    .arg(source)
    .arg(env::current_exe().map_err(|_| "Cannot locate amp-addon")?);
    if let Some(dir) = output {
        node.arg(dir);
    }
    match node.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err("Add-on release command failed".into()),
        Err(_) => Err("Run from the source root with Node 24 installed".into()),
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        #[cfg(not(target_os="android"))]
        [cmd,dir] if cmd=="publish"=>publish(Path::new(dir),None),
        #[cfg(not(target_os="android"))]
        [cmd,dir,flag,out] if cmd=="publish" && flag=="--out"=>publish(Path::new(dir),Some(Path::new(out))),
        #[cfg(not(target_os="android"))]
        [cmd,dir] if cmd=="serve-index"=>local_index::serve(Path::new(dir)),
        #[cfg(not(target_os="android"))]
        [cmd,flag] if cmd=="guide" && flag=="--access"=>guide::write(),
        #[cfg(not(target_os="android"))]
        [cmd,file,flag] if cmd=="run" && flag=="--fake-core"=>fake::run(Path::new(file),None),
        #[cfg(not(target_os="android"))]
        [cmd,file,flag,call,method,params] if cmd=="run" && flag=="--fake-core" && call=="--call"=>{
            let value=serde_json::from_str(params.to_str().ok_or("Use UTF-8 JSON")?).map_err(|_|"Check the JSON parameters")?;
            fake::run(Path::new(file),Some((method.to_str().ok_or("Use a UTF-8 method name")?,value)))
        }
        [cmd,id,flag,kinds] if cmd=="new" && flag=="--kind"=>starter::create(id.to_str().ok_or("Use a valid community ID")?,kinds.to_str().ok_or("Use a valid kind")?),
        #[cfg(not(target_os="android"))]
        [cmd,dir,flag,file,kind,id] if cmd=="pack" && flag=="--out" && kind=="--catalog-id"=>{
            amp_addons::pack::pack_catalog(Path::new(dir),Path::new(file),id.to_str().ok_or("Invalid catalog ID")?)
        }
        #[cfg(not(target_os="android"))]
        [cmd,file,kind,id] if cmd=="check" && kind=="--catalog-id"=>{
            let p=amp_addons::archive::check_catalog(Path::new(file),id.to_str().ok_or("Invalid catalog ID")?)?;
            for warning in &p.warnings {eprintln!("Warning: {warning}");}
            println!("{}",serde_json::to_string(&serde_json::json!({
                "id":p.id,"name":p.name,"version":p.version,"min_app":p.min_app,"provides":p.provides,
                "permissions":p.permissions.iter().map(|r|&r.name).collect::<Vec<_>>(),
                "entry":p.entry
            })).map_err(|_|"Invalid catalog metadata")?);
            Ok(())
        }
        [cmd, file] if cmd == "check" => {
            let manifest = inspect(Path::new(file))?;
            for warning in &manifest.warnings {
                eprintln!("Warning: {warning}");
            }
            println!(
                "Checked {} {} ({} files)",
                manifest.id,
                manifest.version,
                manifest.files.len()
            );
            Ok(())
        }
        [cmd, dir, flag, file] if cmd == "pack" && flag == "--out" => {
            pack(Path::new(dir), Path::new(file))
        }
        _ => Err(
            "Use amp-addon publish <addons/id> [--out <directory>], amp-addon serve-index <folder>, amp-addon guide --access, amp-addon new <id> --kind engine,screen.web, amp-addon check <file.ampaddon> amp-addon pack <folder> --out <file.ampaddon> or amp-addon run <file.ampaddon> --fake-core [--call <method> <json>]"
                .into(),
        ),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
