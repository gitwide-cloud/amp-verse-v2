pub fn engines() -> Vec<Box<dyn amp_standalone::Engine>> {
    vec![
        Box::new(amp_lab::Filters),
        Box::new(amp_lab::Lab::default()),
    ]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
