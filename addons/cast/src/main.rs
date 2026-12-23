fn main() -> std::io::Result<()> {
    amp_standalone::run("cast", amp_addon_cast::engines())
}
