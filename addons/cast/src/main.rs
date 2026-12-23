fn main() -> std::io::Result<()> {
    amp_standalone::run("cast", vec![Box::new(amp_cast::Cast::default())])
}
