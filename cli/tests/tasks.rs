use cyb_core::{
    GraphSession,
    robot::{Registry, remote, tasks::*},
};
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
fn process_commands_keep_task_receipts_read_only_views_controls_and_revoked_history() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    ok(home, &["neuron", "create", "tasks", &remote::hex(&[1; 32])]);
    let (attachment, subject, network, task_input) = {
        let session = GraphSession::open(home.join("cyb/graph.log")).unwrap();
        let registry = Registry::from_database(session.database()).unwrap();
        let robot = registry.robot().unwrap();
        let a = robot.selected().unwrap();
        let subject = a.binding.subject.native().unwrap();
        let context = Context {
            subject,
            network: [1; 32],
            attachment: a.id,
            binding_revision: a.binding.revision,
            policy: a.binding.policy,
            epoch: 0,
            now: 1,
            soul: [2; 32],
            model: Model {
                provider: "unsupported-fixture/1".into(),
                name: "fixture".into(),
                revision: [3; 32],
                max_tokens: 4,
                parameters: "{}".into(),
            },
            tools: vec![],
            workspace: home.to_str().unwrap().into(),
            workspace_revision: [4; 32],
            memory: vec![],
            disclosure: vec![],
            conversation: None,
            goal: None,
            plan: None,
            rounds: 4,
        };
        (
            a.id,
            subject,
            [1; 32],
            Input {
                nonce: [5; 32],
                text: "fixture admission".into(),
                context,
                allowance: 10_000,
                parent: None,
            },
        )
    };
    let file = home.join("task.json");
    std::fs::write(&file, serde_json::to_vec(&task_input).unwrap()).unwrap();
    let path = file.to_str().unwrap();
    let id = ok(home, &["task", "submit", path]);
    let id = id.trim();
    assert_eq!(ok(home, &["task", "submit", path]).trim(), id);
    let before = std::fs::metadata(home.join("cyb/keys/tasks.mnemonic"))
        .unwrap()
        .len();
    assert!(!run(home, &["task", "run", "not-an-id"]).status.success());
    let tasks: serde_json::Value = serde_json::from_str(&ok(home, &["task", "list"])).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    let shown: serde_json::Value = serde_json::from_str(&ok(home, &["task", "show", id])).unwrap();
    assert!(shown["observations"].as_array().unwrap().is_empty());
    ok(home, &["task", "steer", id, "0", "fixture correction"]);
    assert!(!run(home, &["task", "cancel", id, "0"]).status.success());
    let mut context = task_input.context.clone();
    context.model.revision = [22; 32];
    let context_file = home.join("context.json");
    std::fs::write(&context_file, serde_json::to_vec(&context).unwrap()).unwrap();
    ok(
        home,
        &["task", "context", id, "1", context_file.to_str().unwrap()],
    );
    ok(home, &["task", "cancel", id, "2"]);
    let result = run(home, &["task", "run", id]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("cancelled"));
    {
        let session = GraphSession::open(home.join("cyb/graph.log")).unwrap();
        let reader = TaskReader::new(session.database(), subject, network).unwrap();
        assert_eq!(
            reader.status(remote::parse_id(id).unwrap()).unwrap().name(),
            "cancelled"
        );
        assert_eq!(reader.tasks().unwrap().len(), 1);
    }
    ok(home, &["neuron", "revoke", &remote::hex(&attachment)]);
    let selected = remote::hex(&attachment);
    ok(home, &["task", "--attachment", &selected, "list"]);
    ok(home, &["task", "--attachment", &selected, "show", id]);
    assert!(
        !run(home, &["task", "--attachment", &selected, "run", id])
            .status
            .success()
    );
    assert_eq!(
        std::fs::metadata(home.join("cyb/keys/tasks.mnemonic"))
            .unwrap()
            .len(),
        before
    );
    assert!(!home.join("cyb/mnemonic").exists());
}
