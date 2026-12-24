fn main() -> std::io::Result<()> {
    amp_standalone::run("downloader", amp_addon_downloader::engines())
}
