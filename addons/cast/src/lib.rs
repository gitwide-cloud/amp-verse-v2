pub fn engines() -> Vec<amp_standalone::Factory> {
    vec![|| Box::new(amp_cast::Cast::default())]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
