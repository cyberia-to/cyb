use std::process::Command;
#[test]
fn help_and_explicit_creation_do_not_replace_missing_or_invalid_keys() {
    let temp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cy"))
            .args(args)
            .env("HOME", temp.path())
            .output()
            .unwrap()
    };
    assert!(run(&["--help"]).status.success());
    let path = temp.path().join("cyb/mnemonic");
    assert!(!path.exists());
    assert!(!run(&["id"]).status.success());
    assert!(!path.exists());
    assert!(run(&["identity", "create"]).status.success());
    let bytes = std::fs::read(&path).unwrap();
    assert!(!run(&["identity", "create"]).status.success());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(run(&["id"]).status.success());
    std::fs::write(&path, b"invalid").unwrap();
    // Retained public identity remains inspectable; invalid custody grants no write.
    assert!(run(&["id"]).status.success());
    assert!(!run(&["link", "a", "b"]).status.success());
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid");
}
