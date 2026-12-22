slint::include_modules!();
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app).expect("slint init");
    MainWindow::new().expect("window").run().expect("run");
}
