mod starter;
use amp_addons::{archive::inspect, pack::pack};
use std::{env, path::Path, process::ExitCode};

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd,id,flag,kinds] if cmd=="new" && flag=="--kind"=>starter::create(id.to_str().ok_or("Use a valid community ID")?,kinds.to_str().ok_or("Use a valid kind")?),
        [cmd, file] if cmd == "check" => {
            let manifest = inspect(Path::new(file))?;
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
            "Use amp-addon new <id> --kind engine,screen.web, amp-addon check <file.ampaddon> or amp-addon pack <folder> --out <file.ampaddon>"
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
