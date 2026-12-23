pub fn engines() -> Vec<Box<dyn amp_standalone::Engine>> {
    vec![Box::new(amp_cast::Cast::default())]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
