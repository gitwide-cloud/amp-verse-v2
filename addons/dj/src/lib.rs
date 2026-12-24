pub fn engines() -> Vec<amp_standalone::Factory> {
    vec![
        || {
            #[cfg(target_os = "android")]
            let dj = amp_dj::Dj::with_filters("lab", amp_lab_dsp::deck_filters);
            #[cfg(not(target_os = "android"))]
            let dj = amp_dj::Dj::default();
            Box::new(dj)
        },
        || Box::new(amp_dj_ai::DjAi::default()),
    ]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
