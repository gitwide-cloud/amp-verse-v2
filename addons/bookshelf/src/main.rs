fn main() -> std::io::Result<()> {
    amp_standalone::run("bookshelf", amp_addon_bookshelf::engines())
}
