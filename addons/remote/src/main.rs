fn main() -> std::io::Result<()> {
    amp_standalone::run(
        "remote",
        vec![
            Box::new(amp_remote::Remote::default()),
            Box::new(amp_discord::Discord::default()),
        ],
    )
}
