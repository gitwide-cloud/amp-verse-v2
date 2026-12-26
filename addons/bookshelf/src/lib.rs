pub fn engines() -> Vec<amp_standalone::Factory> {
    #[cfg(target_os = "android")]
    amp_bookshelf::set_book_tree(amp_standalone::android::book_tree);
    vec![|| Box::new(amp_bookshelf::Bookshelf::default())]
}
#[cfg(target_os = "android")]
amp_standalone::android_service!(engines);
