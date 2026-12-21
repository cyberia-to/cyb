use cyb_core::{GraphSession, robot::*};
use neuron_node::KeyVault;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
fn key(n: u8) -> VaultKey {
    VaultKey::new(
        format!("test-key-{n}"),
        Arc::new(KeyVault::new(
            mudra::SigningKey::from_bytes((&[n; 32]).into()).unwrap(),
        )),
    )
    .unwrap()
}
fn id(key: &VaultKey, net: u8) -> [u8; 32] {
    binding_id(
        &SubjectRef::Native(key.subject()),
        &NetworkRef::Native([net; 32]),
    )
    .unwrap()
}
fn attach(registry: &Registry, key: &VaultKey, net: u8, nonce: u8) {
    registry
        .attach(
            [nonce; 32],
            NetworkRef::Native([net; 32]),
            [99; 32],
            key,
            vec!["desktop".into(), "phone".into()],
            None,
        )
        .unwrap();
}
#[test]
fn attachments_selection_and_history_survive_restart_without_a_robot_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bbg");
    let a = key(7);
    let b = key(8);
    let foreign = SubjectRef::Foreign {
        domain: "cosmos".into(),
        address: b"bostrom1unchanged".to_vec(),
    };
    let network = NetworkRef::Foreign {
        domain: "cosmos".into(),
        network: b"bostrom".to_vec(),
    };
    let watch = binding_id(&foreign, &network).unwrap();
    {
        let mut session = GraphSession::open(&path).unwrap();
        let registry = Registry::from_database(session.database()).unwrap();
        attach(&registry, &a, 1, 1);
        attach(&registry, &b, 2, 2);
        attach(&registry, &a, 2, 3);
        registry
            .observe([4; 32], foreign.clone(), network.clone(), vec![], None)
            .unwrap();
        registry.rename([5; 32], "named robot").unwrap();
        registry.select([6; 32], Some(id(&a, 1))).unwrap();
        let pending = registry
            .admit([7; 32], id(&a, 1), "link", b"exact payload".to_vec())
            .unwrap();
        registry.select([8; 32], Some(id(&b, 2))).unwrap();
        assert_eq!(pending.context.subject, SubjectRef::Native(a.subject()));
        assert_eq!(pending.context.network, NetworkRef::Native([1; 32]));
        assert!(
            registry
                .dispatch(&pending, &b, |_, _| panic!("wrong custody dispatched"))
                .is_err()
        );
        let mut changed = pending.clone();
        changed.payload.push(0);
        assert!(
            registry
                .dispatch(&changed, &a, |_, _| panic!("changed payload dispatched"))
                .is_err()
        );
        let actual = registry
            .dispatch(&pending, &a, |action, vault| {
                (action.clone(), vault.subject())
            })
            .unwrap();
        assert_eq!(actual, (pending.clone(), a.subject()));
        registry
            .complete(
                pending.request,
                Outcome::Success(b"endpoint receipt".to_vec()),
            )
            .unwrap();
        registry.select([9; 32], Some(watch)).unwrap();
        assert!(registry.admit([10; 32], watch, "pay", vec![]).is_err());
        session.link(a.subject(), [2; 32], [3; 32]).unwrap();
        registry
            .set_state([11; 32], id(&a, 1), 0, BindingState::Detached)
            .unwrap();
        assert_eq!(session.len(), 1);
    }
    let session = GraphSession::open(&path).unwrap();
    let registry = Registry::from_database(session.database()).unwrap();
    let robot = registry.robot().unwrap();
    assert_eq!(robot.name, "named robot");
    assert_eq!(robot.attachments.len(), 4);
    assert_eq!(robot.selected().unwrap().binding.subject, foreign);
    assert_eq!(robot.selected().unwrap().binding.network, network);
    assert_eq!(
        robot.attachment(id(&a, 1)).unwrap().binding.state,
        BindingState::Detached
    );
    assert_eq!(
        robot.attachment(id(&a, 2)).unwrap().devices,
        vec!["desktop", "phone"]
    );
    assert_eq!(session.graph().chains[&a.subject()].entries.len(), 1);
    assert!(registry.attempt([7; 32]).unwrap().is_some());
    assert_eq!(
        registry.outcome([7; 32]).unwrap(),
        Some(Outcome::Success(b"endpoint receipt".to_vec()))
    );
    assert!(
        registry
            .complete([7; 32], Outcome::Failure("changed".into()))
            .is_err()
    );
    // Historical admission retry neither changes its context nor grants fresh execution.
    let pending = registry
        .admit([7; 32], id(&a, 1), "link", b"exact payload".to_vec())
        .unwrap();
    assert!(
        registry
            .dispatch(&pending, &a, |_, _| panic!("retired attempt reran"))
            .is_err()
    );
}
#[test]
fn current_grants_serialize_revocation_and_only_one_racer_dispatches() {
    let session = GraphSession::ephemeral();
    let registry = Registry::from_database(session.database()).unwrap();
    let a = Arc::new(key(7));
    attach(&registry, &a, 1, 1);
    let pending = registry.admit([2; 32], id(&a, 1), "tool", vec![4]).unwrap();
    registry
        .set_state([3; 32], id(&a, 1), 0, BindingState::Suspended)
        .unwrap();
    assert!(
        registry
            .dispatch(&pending, &a, |_, _| panic!("revoked action"))
            .is_err()
    );
    registry
        .set_state([4; 32], id(&a, 1), 1, BindingState::Attached)
        .unwrap();
    assert!(
        registry
            .dispatch(&pending, &a, |_, _| panic!("old revision"))
            .is_err()
    );
    let pending = registry.admit([5; 32], id(&a, 1), "tool", vec![4]).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let (r, k, c, b, p) = (
                registry.clone(),
                a.clone(),
                calls.clone(),
                barrier.clone(),
                pending.clone(),
            );
            std::thread::spawn(move || {
                b.wait();
                r.dispatch(&p, &k, |_, _| c.fetch_add(1, Ordering::SeqCst))
                    .is_ok()
            })
        })
        .collect();
    barrier.wait();
    assert_eq!(
        threads
            .into_iter()
            .map(|t| usize::from(t.join().unwrap()))
            .sum::<usize>(),
        1
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(registry.outcome(pending.request).unwrap().is_none());
    registry
        .set_state([6; 32], id(&a, 1), 2, BindingState::Revoked)
        .unwrap();
    registry
        .complete(pending.request, Outcome::Success(vec![8]))
        .unwrap();
}
#[test]
fn crash_after_claim_reopens_unknown_and_cannot_reexecute() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bbg");
    let a = key(7);
    let pending;
    {
        let session = GraphSession::open(&path).unwrap();
        let registry = Registry::from_database(session.database()).unwrap();
        attach(&registry, &a, 1, 1);
        pending = registry.admit([2; 32], id(&a, 1), "tool", vec![1]).unwrap();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                registry.dispatch(&pending, &a, |_, _| {
                    panic!("lost host after dispatch claim")
                })
            }))
            .is_err()
        );
    }
    let session = GraphSession::open(&path).unwrap();
    let registry = Registry::from_database(session.database()).unwrap();
    assert_eq!(
        registry.attempt(pending.request).unwrap(),
        Some(pending.clone())
    );
    assert!(registry.outcome(pending.request).unwrap().is_none());
    assert!(
        registry
            .dispatch(&pending, &a, |_, _| panic!("duplicate dispatch"))
            .is_err()
    );
    registry
        .complete(
            pending.request,
            Outcome::Failure("external reconciliation: no effect".into()),
        )
        .unwrap();
}

#[test]
fn canonical_signal_is_bound_to_selected_network_and_reconciles_from_native_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bbg");
    let a = key(7);
    let signal;
    {
        let mut session = GraphSession::open(&path).unwrap();
        let registry = Registry::from_database(session.database()).unwrap();
        attach(&registry, &a, 1, 1);
        signal = registry
            .cast_signal(
                &mut session,
                &a,
                id(&a, 1),
                0,
                [2; 32],
                [([4; 32], [5; 32], 3), ([4; 32], [6; 32], 5)],
            )
            .unwrap();
        let action = registry.attempt([2; 32]).unwrap().unwrap();
        assert_eq!(action.context.network, NetworkRef::Native([1; 32]));
        assert_eq!(action.context.subject, SubjectRef::Native(a.subject()));
        assert_eq!(
            registry.reconcile_signal(&session, [2; 32]).unwrap(),
            Some(signal)
        );
        assert_eq!(session.len(), 1);
        // Request retries cannot silently become a second signal with a new step.
        assert!(
            registry
                .cast_signal(
                    &mut session,
                    &a,
                    id(&a, 1),
                    0,
                    [2; 32],
                    [([4; 32], [5; 32], 3)]
                )
                .is_err()
        );
        assert_eq!(session.len(), 1);
    }
    let session = GraphSession::open(&path).unwrap();
    let registry = Registry::from_database(session.database()).unwrap();
    assert_eq!(
        registry.reconcile_signal(&session, [2; 32]).unwrap(),
        Some(signal)
    );
    let native = session.graph().chains[&a.subject()]
        .entries
        .values()
        .next()
        .unwrap();
    assert_eq!(native.links.len(), 2);
    assert_eq!(native.network, [1; 32]);
}

#[test]
fn legacy_name_import_is_once_only_and_foreign_or_forged_control_fails() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("name");
    std::fs::write(&path, b"old robot\n").unwrap();
    let session = GraphSession::ephemeral();
    let registry = Registry::from_database(session.database()).unwrap();
    registry.import_name(&path).unwrap();
    assert!(path.is_dir());
    assert_eq!(std::fs::read(path.join("source")).unwrap(), b"old robot\n");
    registry.rename([1; 32], "new robot").unwrap();
    registry.import_name(&path).unwrap();
    assert_eq!(registry.robot().unwrap().name, "new robot");
    let other = GraphSession::ephemeral();
    assert!(
        Registry::from_database(other.database())
            .unwrap()
            .import_name(&path)
            .is_err()
    );
    struct Forged;
    impl neuron_node::SigningVault for Forged {
        fn subject(&self) -> [u8; 32] {
            [9; 32]
        }
        fn sign_statement(
            &self,
            _: [u8; 32],
            _: [u8; 32],
        ) -> std::result::Result<Vec<u8>, neuron_engine::Error> {
            Ok(vec![0; 102])
        }
    }
    let forged = VaultKey::new("forged".into(), Arc::new(Forged)).unwrap();
    assert!(
        registry
            .attach(
                [2; 32],
                NetworkRef::Native([1; 32]),
                [2; 32],
                &forged,
                vec![],
                None
            )
            .is_err()
    );
    assert!(
        registry
            .attach(
                [3; 32],
                NetworkRef::Foreign {
                    domain: "cosmos".into(),
                    network: b"bostrom".to_vec()
                },
                [2; 32],
                &key(7),
                vec![],
                None
            )
            .is_err()
    );
    assert!(registry.robot().unwrap().attachments.is_empty());
}

#[test]
fn independently_constructed_adapters_share_the_current_grant_handoff_lock() {
    use std::sync::mpsc;
    let session=cyb_core::GraphSession::ephemeral();
    let first=Registry::from_database(session.database()).unwrap();
    let other=Registry::from_database(session.database()).unwrap();
    let key=Arc::new(key(7));attach(&first,&key,1,1);
    let binding=id(&key,1);
    let action=first.admit([2;32],binding,"host",b"bounded call".to_vec()).unwrap();
    let (started_tx,started_rx)=mpsc::channel();let (release_tx,release_rx)=mpsc::channel();
    let running=std::thread::spawn(move||first.dispatch(&action,&key,|_,_|{started_tx.send(()).unwrap();release_rx.recv().unwrap();}).unwrap());
    started_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    let (mutating_tx,mutating_rx)=mpsc::channel();let (done_tx,done_rx)=mpsc::channel();
    let revocation=std::thread::spawn(move||{mutating_tx.send(()).unwrap();let r=other.set_state([3;32],binding,0,BindingState::Revoked);done_tx.send(r).unwrap();});
    mutating_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(matches!(done_rx.recv_timeout(std::time::Duration::from_millis(150)),Err(mpsc::RecvTimeoutError::Timeout)));
    release_tx.send(()).unwrap();running.join().unwrap();
    done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();revocation.join().unwrap();
    let reopened=Registry::from_database(session.database()).unwrap();
    assert_eq!(reopened.robot().unwrap().attachment(binding).unwrap().binding.state,BindingState::Revoked);
}
