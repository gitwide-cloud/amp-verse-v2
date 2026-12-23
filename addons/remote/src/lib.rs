pub fn engines() -> Vec<Box<dyn amp_standalone::Engine>> {
    vec![
        Box::new(amp_remote::Remote::default()),
        #[cfg(not(target_os = "android"))]
        Box::new(amp_discord::Discord::default()),
    ]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
