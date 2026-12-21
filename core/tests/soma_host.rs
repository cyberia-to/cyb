use cyb_core::{
    GraphSession,
    robot::{host::Host, tasks::*, *},
};
use std::path::Path;
fn context(agent: &TaskAgent, path: &Path) -> Context {
    let p = &agent.profile;
    Context {
        subject: p.subject,
        network: p.network,
        attachment: p.attachment,
        binding_revision: p.binding_revision,
        policy: p.policy,
        epoch: p.epoch,
        now: 1,
        soul: [8; 32],
        model: Model {
            provider: "fixture/1".into(),
            name: "fixture".into(),
            revision: [9; 32],
            max_tokens: 64,
            parameters: "{}".into(),
        },
        tools: vec![read_tool()],
        workspace: path.to_str().unwrap().into(),
        workspace_revision: [10; 32],
        memory: vec![],
        disclosure: vec![],
        conversation: None,
        goal: None,
        plan: None,
        rounds: 8,
    }
}
struct Fixture;
impl ModelProvider for Fixture {
    fn generate(&mut self, r: &Request) -> AdapterOutcome {
        let decision = if let Some(value) = r.history.iter().find_map(|o| match &o.output {
            Output::Tool { value } => Some(value),
            _ => None,
        }) {
            Decision::Final {
                answer: value.clone(),
            }
        } else {
            Decision::Tool {
                name: read_tool().name,
                schema: read_tool().schema,
                arguments: "{\"name\":\"fact.txt\"}".into(),
            }
        };
        AdapterOutcome::Observed(Output::Model { decision })
    }
}
#[test]
fn same_host_and_reader_recover_task_without_creating_subject_or_reusing_new_selection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph");
    std::fs::write(dir.path().join("fact.txt"), "actual file fact").unwrap();
    let (id, attachment, subject, network, worker_generation);
    {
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
        attachment = registry.robot().unwrap().selected.unwrap();
        let agent = host
            .task_agent(
                &registry,
                attachment,
                0,
                TaskOptions {
                    boot: [4; 32],
                    slots: 4,
                    instruction_budget: 1_000_000,
                },
            )
            .unwrap();
        subject = agent.profile.subject;
        network = agent.profile.network;
        assert_eq!(
            agent.profile.device,
            host::text_id(&[b"cyb/local-device/1".as_slice(), b"desktop"].concat())
        );
        id = agent
            .submit(Input {
                nonce: [5; 32],
                text: "read a fact".into(),
                context: context(&agent, dir.path()),
                allowance: 100_000,
                parent: None,
            })
            .unwrap();
        host.execute(&registry, &["create", "b", &remote::hex(&[2; 32])])
            .unwrap();
        let mut adapter = Tools { model: Fixture };
        // Leave the task between its observed model answer and the tool call.
        while agent.observations(id).unwrap().is_empty() {
            assert_eq!(agent.poll(id, &mut adapter).unwrap(), Progress::Running);
        }
        let before = agent.engine.inspect(subject).unwrap();
        worker_generation = before.state.writer_generation;
        let reader = TaskReader::new(session.database(), subject, network).unwrap();
        assert_eq!(reader.task(id).unwrap().id, id);
        assert_eq!(
            agent.engine.inspect(subject).unwrap().head,
            before.head,
            "read view placed a worker"
        );
        assert_eq!(
            registry.robot().unwrap().attachments.len(),
            2,
            "tasks acquired accounts"
        );
    }
    let session = GraphSession::open(&path).unwrap();
    let registry = Registry::from_database(session.database()).unwrap();
    let host = Host::new(
        dir.path().into(),
        dir.path().join("robot"),
        "desktop".into(),
    )
    .unwrap();
    let agent = host
        .task_agent(
            &registry,
            attachment,
            0,
            TaskOptions {
                boot: [6; 32],
                slots: 4,
                instruction_budget: 99_000_000,
            },
        )
        .unwrap();
    assert_eq!(
        agent.profile.total_steps, 1_000_000,
        "reopen increased the instruction budget"
    );
    assert!(
        agent
            .engine
            .inspect(subject)
            .unwrap()
            .state
            .writer_generation
            > worker_generation
    );
    let mut result = Progress::Running;
    let mut adapter = Tools { model: Fixture };
    for _ in 0..100 {
        result = agent.poll(id, &mut adapter).unwrap();
        if result != Progress::Running {
            break;
        }
    }
    assert_eq!(result, Progress::Completed("actual file fact".into()));
    assert_eq!(
        agent.task(id).unwrap().control.context,
        agent.observations(id).unwrap()[0].attempt.context
    );
    assert_ne!(registry.robot().unwrap().selected, Some(attachment));
    registry
        .set_state([7; 32], attachment, 0, BindingState::Revoked)
        .unwrap();
    assert!(
        host.task_agent(
            &registry,
            attachment,
            0,
            TaskOptions {
                boot: [8; 32],
                slots: 4,
                instruction_budget: 1_000_000
            }
        )
        .is_err()
    );
    assert_eq!(
        TaskReader::new(session.database(), subject, network)
            .unwrap()
            .observations(id)
            .unwrap()
            .len(),
        3
    );
}
