#[test]
fn version_is_available_without_opening_the_overlay() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_overexile"))
        .arg("--version")
        .output()
        .expect("start OverExile version command");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        concat!("OverExile ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn updater_version_is_available_without_installing_an_update() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_overexile-updater"))
        .arg("--version")
        .output()
        .expect("start OverExile updater version command");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        concat!("OverExile updater ", env!("CARGO_PKG_VERSION"))
    );
}
