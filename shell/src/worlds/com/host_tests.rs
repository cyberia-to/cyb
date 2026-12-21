use super::*;
use crate::worlds::{
    SharedGraphSession,
    identity::{self, Identity, RobotRegistry},
};
use cyb_core::{
    GraphSession,
    robot::{Outcome, Registry, host::Host},
};
fn setup() -> (tempfile::TempDir, World, Registry, Host) {
    let dir = tempfile::tempdir().unwrap();
    let session = GraphSession::ephemeral();
    let registry = Registry::from_database(session.database()).unwrap();
    let host = Host::new(
        dir.path().into(),
        dir.path().join("robot"),
        "test-device".into(),
    )
    .unwrap();
    host.execute(&registry, &["create", "a", &identity::hex(&[1; 32])])
        .unwrap();
    let mut world = World::new();
    world.insert_resource(Notice::default());
    world.insert_resource(ComInbox::default());
    world.insert_resource(RobotRegistry(registry.clone()));
    world.insert_resource(SharedGraphSession {
        session: Arc::new(std::sync::Mutex::new(session)),
        version: Arc::new(std::sync::atomic::AtomicU64::new(0)),
    });
    identity::refresh(&mut world).unwrap();
    (dir, world, registry, host)
}
fn terminal() -> TerminalNonSendState {
    TerminalNonSendState {
        nu_engine: Some(NuShellEngine {
            engine_state: add_shell_command_context(create_default_context()),
            stack: Stack::new(),
        }),
        eval_rx: None,
        engine_rx: None,
        eval_in_progress: false,
        ctrlc_flag: Arc::new(AtomicBool::new(false)),
        wheel_cursor: Default::default(),
        root_entity: Entity::PLACEHOLDER,
        scrollback_entity: Entity::PLACEHOLDER,
        scroll_area_entity: Entity::PLACEHOLDER,
        scroll_offset: 0.0,
        stick_to_bottom: true,
        last_cmd: String::new(),
        host_run: None,
        stream_row: None,
    }
}
#[test]
fn actual_shell_worker_keeps_capture_and_receipt_after_selection_and_revocation() {
    let (_dir, mut world, registry, host) = setup();
    let first = world.resource::<Identity>().clone();
    let action = first.admit_host("shell/eval", b"1 + 2".to_vec()).unwrap();
    host.execute(&registry, &["create", "b", &identity::hex(&[2; 32])])
        .unwrap();
    identity::refresh(&mut world).unwrap();
    assert_ne!(world.resource::<Identity>().neuron, first.neuron);
    let mut state = terminal();
    assert!(
        dispatch_eval(
            &mut state,
            "different command".into(),
            first.clone(),
            action.clone()
        )
        .is_err()
    );
    assert!(state.nu_engine.is_some());
    dispatch_eval(&mut state, "1 + 2".into(), first.clone(), action.clone()).unwrap();
    // The durable claim cannot authorize a second launch.
    let mut calls = 0;
    assert!(first.launch_host(&action, || calls += 1).is_err());
    assert_eq!(calls, 0);
    let blocked = first.admit_host("shell/eval", b"danger".to_vec()).unwrap();
    host.execute(&registry, &["revoke", &identity::hex(&first.attachment)])
        .unwrap();
    let mut other = terminal();
    assert!(dispatch_eval(&mut other, "danger".into(), first.clone(), blocked).is_err());
    assert!(other.nu_engine.is_some());
    assert!(!other.eval_in_progress);
    let mut saw_three = false;
    let error = loop {
        match state
            .eval_rx
            .as_ref()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        {
            StreamMsg::Chunk(chunk) => {
                saw_three |= chunk.payload.as_ref() == b"3";
                state.host_run.as_mut().unwrap().observe(&chunk);
            }
            StreamMsg::Done { error } => break error,
        }
    };
    assert!(saw_three);
    assert!(error.is_none());
    state.host_run.take().unwrap().finish(error).unwrap();
    let saved = registry.attempt(action.request).unwrap().unwrap();
    assert_eq!(saved.context, action.context);
    let Outcome::Success(bytes) = registry.outcome(action.request).unwrap().unwrap() else {
        panic!("missing observation")
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schema"], "cyb/shell-result/1");
    assert_eq!(value["truncated"], false);
    let reopened = Registry::from_database(
        world
            .resource::<SharedGraphSession>()
            .session
            .lock()
            .unwrap()
            .database(),
    )
    .unwrap();
    assert_eq!(
        reopened.outcome(action.request).unwrap(),
        registry.outcome(action.request).unwrap()
    );
}
#[test]
fn submitted_without_identity_cannot_borrow_a_later_selection() {
    let (_dir, mut world, _registry, _host) = setup();
    world.insert_resource(crate::worlds::PendingShellCmd(Some(
        crate::worlds::SubmittedCommand {
            line: "cast a b".into(),
            identity: None,
        },
    )));
    run_pending_command(&mut world);
    assert!(
        world
            .resource::<SharedGraphSession>()
            .session
            .lock()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn shell_transcript_omission_is_explicit_and_keeps_complete_frames() {
    let (_dir, world, _registry, _host) = setup();
    let identity = world.resource::<Identity>().clone();
    let mut run = HostRun {
        identity,
        request: [1; 32],
        tape: Vec::new(),
        total_bytes: 0,
        truncated: false,
    };
    let first = Chunk::text("first");
    run.observe(&first);
    run.observe(&Chunk::text(&"x".repeat(256 * 1024)));
    run.observe(&Chunk::text("tail"));
    assert!(run.truncated);
    assert_eq!(run.tape, first.encode());
    assert!(run.total_bytes > 256 * 1024);
}
