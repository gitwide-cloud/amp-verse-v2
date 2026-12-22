use amp_addons::package::{MAX_PACKAGE, relative};
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use std::path::{Path as FsPath, PathBuf};
use tokio::{fs, io::AsyncReadExt, net::TcpListener};
use tokio_util::io::ReaderStream;

fn content_type(name: &str) -> Option<&'static str> {
    match name {
        "index.json" => Some("application/json"),
        "index.json.minisig" => Some("text/plain"),
        n if n.ends_with(".ampaddon") && !n.contains('/') && relative(n) => {
            Some("application/octet-stream")
        }
        _ => None,
    }
}

async fn file(
    State(root): State<PathBuf>,
    Path(name): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let missing = StatusCode::NOT_FOUND;
    let mime = content_type(&name).ok_or(missing)?;
    let path = root.join(name);
    let meta = fs::symlink_metadata(&path).await.map_err(|_| missing)?;
    if !meta.is_file() || meta.len() > MAX_PACKAGE {
        return Err(missing);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(missing);
        }
    }
    let input = fs::File::open(path).await.map_err(|_| missing)?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Body::from_stream(ReaderStream::new(input.take(meta.len()))),
    ))
}

#[tokio::main(flavor = "current_thread")]
pub async fn serve(folder: &FsPath) -> Result<(), String> {
    let root = folder
        .canonicalize()
        .map_err(|_| "Choose a local catalog folder")?;
    file(State(root.clone()), Path("index.json".into()))
        .await
        .map_err(|_| "Include a regular index.json file")?;
    let app = Router::new().route("/{name}", get(file)).with_state(root);
    let listener = TcpListener::bind(("127.0.0.1", 18791))
        .await
        .map_err(|_| "Cannot bind local index port 18791")?;
    eprintln!("Local test catalog at http://127.0.0.1:18791/index.json");
    axum::serve(listener, app)
        .await
        .map_err(|_| "Local catalog stopped".into())
}

#[tokio::test]
async fn serves_only_regular_catalog_files() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "index.json",
        "index.json.minisig",
        "demo.ampaddon",
        "notes.txt",
    ] {
        std::fs::write(dir.path().join(name), b"fixture").unwrap();
    }
    let request = |name: &str| file(State(dir.path().to_owned()), Path(name.to_string()));
    for name in ["index.json", "index.json.minisig", "demo.ampaddon"] {
        let body = request(name).await.unwrap().into_response().into_body();
        assert_eq!(
            &axum::body::to_bytes(body, 8).await.unwrap()[..],
            b"fixture"
        );
    }
    for name in [
        "notes.txt",
        "../demo.ampaddon",
        r"..\demo.ampaddon",
        "NUL.ampaddon",
        "missing.ampaddon",
    ] {
        assert!(matches!(request(name).await, Err(StatusCode::NOT_FOUND)));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("notes.txt", dir.path().join("link.ampaddon")).unwrap();
        assert!(matches!(
            request("link.ampaddon").await,
            Err(StatusCode::NOT_FOUND)
        ));
    }
}
