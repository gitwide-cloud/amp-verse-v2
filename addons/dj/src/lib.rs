pub fn engines() -> Vec<amp_standalone::Factory> {
    vec![|| Box::new(amp_dj::Dj::default()), || {
        Box::new(amp_dj_ai::DjAi::default())
    }]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
