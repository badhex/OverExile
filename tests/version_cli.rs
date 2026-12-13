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

#[cfg(windows)]
#[test]
fn windows_launcher_starts_without_allocating_a_console() {
    use std::io::{Read, Seek, SeekFrom};

    let mut exe = std::fs::File::open(env!("CARGO_BIN_EXE_overexile")).unwrap();
    exe.seek(SeekFrom::Start(0x3c)).unwrap();
    let mut pe_offset = [0; 4];
    exe.read_exact(&mut pe_offset).unwrap();
    // The subsystem field is 68 bytes into the PE optional header.
    exe.seek(SeekFrom::Start(
        u64::from(u32::from_le_bytes(pe_offset)) + 24 + 68,
    ))
    .unwrap();
    let mut subsystem = [0; 2];
    exe.read_exact(&mut subsystem).unwrap();
    assert_eq!(
        u16::from_le_bytes(subsystem),
        2,
        "expected Windows GUI subsystem"
    );
}
