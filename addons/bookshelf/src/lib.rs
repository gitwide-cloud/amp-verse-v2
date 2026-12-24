pub fn engines() -> Vec<amp_standalone::Factory> {
    vec![|| Box::new(amp_bookshelf::Bookshelf::default())]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
