fn main() -> std::io::Result<()> {
    amp_standalone::run(
        "dj",
        vec![
            Box::new(amp_dj::Dj::default()),
            Box::new(amp_dj_ai::DjAi::default()),
        ],
    )
}
