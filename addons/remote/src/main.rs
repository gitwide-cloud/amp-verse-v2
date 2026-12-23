fn main() -> std::io::Result<()> {
    amp_standalone::run("remote", amp_addon_remote::engines())
}
