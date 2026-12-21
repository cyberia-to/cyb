use cyb_core::{MoneyWallet, robot::remote};
use std::{path::Path, process::Command};
fn run(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cy"))
        .args(args)
        .env("HOME", home)
        .output()
        .unwrap()
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn private_cli_import_spend_reopen_and_revoked_access_use_original_custody() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    ok(home, &["neuron", "create", "notes", &remote::hex(&[1; 32])]);
    let robot: serde_json::Value = serde_json::from_str(&ok(home, &["neuron", "--json"])).unwrap();
    let binding = &robot["attachments"][0];
    let subject: [u8; 32] =
        serde_json::from_value(binding["binding"]["subject"]["Native"].clone()).unwrap();
    let attachment: [u8; 32] = serde_json::from_value(binding["id"].clone()).unwrap();
    {
        let mut session = cyb_core::GraphSession::open(home.join("cyb/graph.log")).unwrap();
        MoneyWallet::new(subject)
            .with_network([1; 32])
            .fund_for_test(&mut session, [3; 32], 100)
            .unwrap();
    }
    let mut old = MoneyWallet::new(subject);
    let note = old.mint_private_note([3; 32], 40, [55; 32], 1);
    let path = home.join("owned.json");
    std::fs::write(&path, serde_json::to_vec(&vec![note.clone()]).unwrap()).unwrap();
    ok(home, &["notes", "import", path.to_str().unwrap()]);
    assert!(
        !run(home, &["notes", "spend", "bad", "bad", "1"])
            .status
            .success()
    );
    let before: serde_json::Value = serde_json::from_str(&ok(home, &["notes", "status"])).unwrap();
    assert_eq!(before["available"].as_array().unwrap().len(), 1);
    let receipt: serde_json::Value = serde_json::from_str(&ok(
        home,
        &[
            "notes",
            "spend",
            &remote::hex(&note.commitment),
            &remote::hex(&[4; 32]),
            "15",
        ],
    ))
    .unwrap();
    assert_eq!(receipt["status"], "locally committed");
    let after: serde_json::Value = serde_json::from_str(&ok(home, &["notes", "status"])).unwrap();
    assert_eq!(after["available"].as_array().unwrap().len(), 1);
    assert_ne!(before["available"], after["available"]);
    assert!(
        !run(
            home,
            &[
                "notes",
                "spend",
                &remote::hex(&note.commitment),
                &remote::hex(&[4; 32]),
                "15"
            ]
        )
        .status
        .success()
    );
    ok(
        home,
        &["notes", "reconcile", receipt["request"].as_str().unwrap()],
    );
    let session = cyb_core::GraphSession::open(home.join("cyb/graph.log")).unwrap();
    assert_eq!(session.graph().chains[&subject].entries.len(), 1);
    drop(session);
    ok(home, &["neuron", "revoke", &remote::hex(&attachment)]);
    assert!(
        !run(
            home,
            &["notes", "--attachment", &remote::hex(&attachment), "status"]
        )
        .status
        .success()
    );
    assert_eq!(std::fs::read_dir(home.join("cyb/keys")).unwrap().count(), 1);
    assert!(!home.join("cyb/mnemonic").exists());
}
