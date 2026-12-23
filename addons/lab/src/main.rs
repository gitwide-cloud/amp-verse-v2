fn main() -> std::io::Result<()> {
    amp_standalone::run(
        "lab",
        vec![
            Box::new(amp_lab::Filters),
            Box::new(amp_lab::Lab::default()),
        ],
    )
}
