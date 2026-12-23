fn main() -> std::io::Result<()> {
    amp_standalone::run(
        "downloader",
        vec![Box::new(amp_downloader::Downloader::default())],
    )
}
