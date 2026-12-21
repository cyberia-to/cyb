use cyb_core::{
    GraphSession,
    robot::{host::Host, *},
};
use neuron_engine::{Admission, Error, JobProgress, Neuron, ProgramConfig};
use neuron_node::{EffectOutcome, Graph, LocalWorker, Rune};
const HOST: u64 = 0xAC75_0000_0000_0006;
fn drive(
    agent: &Neuron<Graph, Rune, RuntimeAuthority>,
    id: [u8; 32],
    job: [u8; 32],
) -> JobProgress {
    for _ in 0..100 {
        let progress = agent.tick_invocation(id, job).unwrap();
        if !matches!(progress, JobProgress::Yielded { .. }) {
            return progress;
        }
    }
    panic!("bounded task did not reach a boundary")
}
#[test]
fn runtime_and_worker_use_the_actual_robot_binding_through_selection_revoke_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph");
    let session = GraphSession::open(&path).unwrap();
    let registry = Registry::from_database(session.database()).unwrap();
    let host = Host::new(
        dir.path().into(),
        dir.path().join("robot"),
        "desktop".into(),
    )
    .unwrap();
    host.execute(&registry, &["create", "a", &remote::hex(&[1; 32])])
        .unwrap();
    let binding = registry.robot().unwrap().selected().unwrap().clone();
    let key = custody::load(std::path::Path::new(binding.key_ref.as_ref().unwrap()))
        .unwrap()
        .handle;
    let policy = RuntimePolicy {
        epoch: 0,
        acts: [HOST].into(),
        progs: None,
    };
    assert!(
        registry
            .runtime_authority(
                binding.id,
                0,
                key.clone(),
                "unattached-device".into(),
                policy.clone()
            )
            .is_err()
    );
    let authority = registry
        .runtime_authority(binding.id, 0, key.clone(), "desktop".into(), policy.clone())
        .unwrap();
    let subject = authority.subject();
    let network = authority.network();
    let policy_id = authority.policy_id();
    let agent = Neuron::with_authority(Graph::from_database(session.database()), Rune, authority);
    agent.activate(subject, network, policy_id, 50000).unwrap();
    let value = neuron_rune::value("7").unwrap();
    let prog = agent
        .install(
            subject,
            [3; 32],
            b"host(event)".to_vec(),
            neuron_rune::value("0").unwrap(),
            ProgramConfig {
                step_limit: 10000,
                max_inflight: 2,
                allowed_acts: vec![HOST],
            },
        )
        .unwrap();
    let worker = LocalWorker::bind(
        &agent,
        subject,
        0,
        LocalWorker::descriptor(network, [4; 32], [5; 32], [6; 32], vec![HOST], 4096),
    )
    .unwrap();
    let job = agent
        .submit(
            subject,
            Admission {
                prog,
                nonce: [7; 32],
                input: value.clone(),
                context: None,
                parent: None,
                allowance: 4000,
            },
        )
        .unwrap()
        .invocation;
    assert!(matches!(
        drive(&agent, subject, job),
        JobProgress::Awaiting { .. }
    ));
    host.execute(&registry, &["create", "b", &remote::hex(&[2; 32])])
        .unwrap();
    let token = worker.prepare(&agent, subject, job).unwrap();
    let result = worker
        .execute(&agent, token, |d| {
            assert_eq!(d.neuron, subject);
            assert_eq!(d.network, network);
            EffectOutcome::Value(value.clone())
        })
        .unwrap();
    result.reconciliation.unwrap().unwrap();
    assert!(matches!(
        drive(&agent, subject, job),
        JobProgress::Finished { .. }
    ));
    let next = agent
        .submit(
            subject,
            Admission {
                prog,
                nonce: [8; 32],
                input: value,
                context: None,
                parent: None,
                allowance: 4000,
            },
        )
        .unwrap()
        .invocation;
    assert!(matches!(
        drive(&agent, subject, next),
        JobProgress::Awaiting { .. }
    ));
    let denied = worker.prepare(&agent, subject, next).unwrap();
    // A independently constructed adapter uses the same database-scoped guard.
    let other = Registry::from_database(session.database()).unwrap();
    other
        .set_state([9; 32], binding.id, 0, BindingState::Revoked)
        .unwrap();
    assert!(matches!(
        worker.execute(&agent, denied, |_| panic!("revoked physical effect")),
        Err(Error::Denied)
    ));
    drop(other);
    drop(worker);
    drop(agent);
    drop(registry);
    drop(session);
    let reopened = GraphSession::open(&path).unwrap();
    let registry = Registry::from_database(reopened.database()).unwrap();
    assert!(
        registry
            .runtime_authority(binding.id, 0, key, "desktop".into(), policy)
            .is_err()
    );
    assert_eq!(
        registry
            .robot()
            .unwrap()
            .attachment(binding.id)
            .unwrap()
            .binding
            .state,
        BindingState::Revoked
    );
}
