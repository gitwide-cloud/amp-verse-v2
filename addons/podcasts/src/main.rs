fn main() -> std::io::Result<()> {
    amp_standalone::run("podcasts", amp_addon_podcasts::engines())
}
