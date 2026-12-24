pub fn engines() -> Vec<amp_standalone::Factory> {
    vec![|| Box::new(amp_lab::Filters), || {
        Box::new(amp_lab::Lab::default())
    }]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
