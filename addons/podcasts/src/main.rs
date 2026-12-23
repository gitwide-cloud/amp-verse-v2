fn main() -> std::io::Result<()> {
    amp_standalone::run(
        "podcasts",
        vec![Box::new(amp_podcasts::Podcasts::default())],
    )
}
