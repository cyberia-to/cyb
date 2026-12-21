//! Bevy presents durable Soma tasks. The background host owns execution through
//! the same captured Host/Agent/provider API as the CLI, with no FIFO authorship.
mod host;
use super::{
    ComInbox, ComSay, Notice, SharedGraphSession, Speaker,
    identity::{Identity, RobotHost},
};
use bevy::prelude::*;
use cyb_core::robot::tasks::{Id, hash, hex};
use host::{Bridge, Command, Edit, Message};
use std::collections::BTreeMap;
pub struct SomaBridgePlugin;
#[derive(Resource, Default)]
pub struct SomaPending(pub Vec<PendingThought>);
#[derive(Clone)]
pub struct PendingThought {
    pub request: Id,
    pub task: Option<Id>,
    pub question: String,
    pub identity: Identity,
    pub project: bool,
}
#[derive(Resource, Default)]
pub struct SomaThread {
    conversations: BTreeMap<Id, Id>,
    ends: BTreeMap<Id, Id>,
    stream: Option<Id>,
    structured: std::collections::BTreeSet<Id>,
}
impl Plugin for SomaBridgePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SomaPending>()
            .init_resource::<SomaThread>();
        let shared = app.world().resource::<SharedGraphSession>().clone();
        app.insert_non_send_resource(Bridge::spawn(shared).expect("start Soma task host"));
        app.add_systems(Update, poll_soma);
        app.add_systems(PostStartup, |world: &mut World| {
            if let (Some(identity), Some(host)) = (
                world.get_resource::<Identity>().cloned(),
                world.get_resource::<RobotHost>().cloned(),
            ) {
                if identity.can_control() {
                    send(
                        world,
                        Command::Recover {
                            identity,
                            host: host.0,
                        },
                    );
                }
            }
            if let Ok(questions) = std::env::var("SOMA_ASK") {
                for question in questions
                    .split(";;")
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .take(32)
                {
                    ask(world, question);
                }
            }
        });
    }
}
pub fn parse_ask(line: &str) -> Option<&str> {
    let text = line.trim();
    text.strip_prefix('?')
        .or_else(|| text.strip_prefix("ask "))
        .or_else(|| text.strip_prefix("ask\t"))
        .map(str::trim)
        .filter(|q| !q.is_empty())
}
fn send(world: &mut World, command: Command) -> bool {
    match world.non_send_resource::<Bridge>().tx.try_send(command) {
        Ok(()) => true,
        Err(e) => {
            world.resource_mut::<Notice>().show(match e {
                std::sync::mpsc::TrySendError::Full(_) => "soma: local request queue is full",
                std::sync::mpsc::TrySendError::Disconnected(_) => "soma: task host is unavailable",
            });
            false
        }
    }
}
pub fn ask(world: &mut World, question: &str) {
    if let Some(identity) = super::identity::require(world) {
        ask_as(world, question, identity);
    }
}
pub fn ask_as(world: &mut World, question: &str, identity: Identity) {
    if !identity.can_control() {
        world
            .resource_mut::<Notice>()
            .show("soma: select a controlled neuron");
        return;
    }
    if question.len() > cyb_core::robot::tasks::MAX_TEXT
        || world.resource::<SomaPending>().0.len() >= 32
    {
        world
            .resource_mut::<Notice>()
            .show("soma: question or pending task limit");
        return;
    }
    let prepared = (|| -> Result<_, String> {
        let request = super::identity::nonce()?;
        let host = world
            .get_resource::<RobotHost>()
            .ok_or("missing robot host")?
            .0
            .clone();
        let model = world
            .get_resource::<super::models::MindStatus>()
            .and_then(|s| s.model.clone())
            .unwrap_or_else(soma_kernel::default_model_path);
        let workspace = std::env::current_dir()
            .map_err(|e| e.to_string())?
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let workspace = workspace
            .to_str()
            .ok_or("workspace is not UTF-8")?
            .to_owned();
        let conversation = world
            .resource::<SomaThread>()
            .conversations
            .get(&identity.attachment)
            .copied()
            .unwrap_or(request);
        Ok((request, host, model, workspace, conversation))
    })();
    let (request, host, model, workspace, conversation) = match prepared {
        Ok(p) => p,
        Err(e) => {
            world.resource_mut::<Notice>().show(e);
            return;
        }
    };
    if !send(
        world,
        Command::Ask {
            request,
            question: question.into(),
            identity: identity.clone(),
            host,
            model,
            conversation,
            workspace,
        },
    ) {
        return;
    }
    world
        .resource_mut::<SomaThread>()
        .conversations
        .insert(identity.attachment, conversation);
    world.resource_mut::<SomaPending>().0.push(PendingThought {
        request,
        task: None,
        question: question.into(),
        identity: identity.clone(),
        project: true,
    });
    world
        .resource_mut::<ComInbox>()
        .say_as(Speaker::User, question, identity);
    world
        .resource_mut::<Notice>()
        .show("soma: pinning model and admitting task...");
}
/// Task controls are explicit commander commands, not interpreted by the model.
pub fn command(world: &mut World, line: &str, identity: Option<Identity>) -> bool {
    let words: Vec<_> = line.split_whitespace().collect();
    if words.first() != Some(&"task") {
        return false;
    }
    let result = (|| -> Result<(), String> {
        let identity = identity.ok_or("task command had no native attachment when submitted")?;
        let reader = identity.task_reader()?;
        match words.as_slice() {
            ["task"] | ["task", "list"] => {
                let tasks = reader.tasks()?;
                let text = tasks
                    .iter()
                    .map(|task| {
                        format!(
                            "{} control={} {}",
                            hex(&task.id),
                            task.control.revision,
                            if task.answer.is_some() {
                                "result observed"
                            } else if task.control.cancelled {
                                "cancellation requested"
                            } else {
                                "inspect/run"
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                world.resource_mut::<ComInbox>().say_as(
                    Speaker::System,
                    if text.is_empty() {
                        "no tasks".into()
                    } else {
                        text
                    },
                    identity,
                );
                return Ok(());
            }
            ["task", "show", task] => {
                let task = cyb_core::robot::remote::parse_id(task)?;
                let text=serde_json::to_string(&serde_json::json!({"task":reader.task(task)?,"status":reader.status(task)?.name(),"observations":reader.observations(task)?})).map_err(|e|e.to_string())?;
                world
                    .resource_mut::<ComInbox>()
                    .say_as(Speaker::System, text, identity);
                return Ok(());
            }
            _ => {}
        }
        let host = world
            .get_resource::<RobotHost>()
            .ok_or("missing robot host")?
            .0
            .clone();
        let request = super::identity::nonce()?;
        match words.as_slice(){
            ["task","run",task]=>{
                let task=cyb_core::robot::remote::parse_id(task)?;reader.task(task)?;
                send(world,Command::Run{request,task,identity,host});
            },
            ["task","cancel",task,revision]=>{
                send(world,Command::Control{request,task:cyb_core::robot::remote::parse_id(task)?,revision:revision.parse().map_err(|_|"invalid control revision")?,change:Edit::Cancel,identity,host});
            },
            ["task","steer",task,revision,text @ ..] if !text.is_empty()=>{
                send(world,Command::Control{request,task:cyb_core::robot::remote::parse_id(task)?,revision:revision.parse().map_err(|_|"invalid control revision")?,change:Edit::Steer(text.join(" ")),identity,host});
            },
            ["task","model",task,revision,path]=>{
                send(world,Command::Control{request,task:cyb_core::robot::remote::parse_id(task)?,revision:revision.parse().map_err(|_|"invalid control revision")?,change:Edit::Model((*path).into()),identity,host});
            },
            _=>return Err("task list | show ID | run ID | cancel ID REV | steer ID REV TEXT | model ID REV PATH".into()),
        };
        Ok(())
    })();
    if let Err(reason) = result {
        world
            .resource_mut::<Notice>()
            .show(format!("soma: {reason}"));
    }
    true
}
fn poll_soma(world: &mut World) {
    for _ in 0..64 {
        let Some(message) = world.non_send_resource::<Bridge>().poll() else {
            break;
        };
        match message {
            Message::Admitted {
                request,
                task,
                question,
                identity,
                project,
            } => {
                let mut pending = world.resource_mut::<SomaPending>();
                if let Some(p) = pending
                    .0
                    .iter_mut()
                    .find(|p| p.request == request || p.task == Some(task))
                {
                    if p.identity.attachment != identity.attachment
                        || p.identity.neuron != identity.neuron
                        || p.identity.network != identity.network
                        || p.task.is_some_and(|id| id != task)
                    {
                        drop(pending);
                        world
                            .resource_mut::<Notice>()
                            .show("soma: admission does not match captured caller");
                        continue;
                    }
                    p.task = Some(task);
                    p.project = project;
                } else {
                    pending.0.push(PendingThought {
                        request,
                        task: Some(task),
                        question,
                        identity,
                        project,
                    });
                }
                world
                    .resource_mut::<Notice>()
                    .show(format!("soma: task {}", &hex(&task)[..12]));
            }
            Message::Started(task) => {
                world.resource_mut::<SomaThread>().structured.remove(&task);
                world.resource_mut::<Notice>().show("soma: thinking...");
            }
            Message::Metrics(task, model, tokens, rate) => {
                let _ = (task, tokens);
                if let Some(mut status) = world.get_resource_mut::<super::models::MindStatus>() {
                    if status
                        .model
                        .as_ref()
                        .and_then(|p| p.canonicalize().ok())
                        .as_deref()
                        == Some(std::path::Path::new(&model))
                    {
                        status.last_tok_per_s = Some(rate);
                    }
                }
            }
            Message::Delta(task, text) => {
                if world.resource::<SomaThread>().structured.contains(&task) {
                    continue;
                }
                if world.resource::<SomaThread>().stream.is_none()
                    && world
                        .resource::<SomaPending>()
                        .0
                        .iter()
                        .any(|p| p.task == Some(task))
                {
                    if text.trim_start().starts_with('{') {
                        world.resource_mut::<SomaThread>().structured.insert(task);
                        continue;
                    }
                    if text.trim().is_empty() {
                        continue;
                    }
                    world.resource_mut::<SomaThread>().stream = Some(task);
                    world.resource_mut::<ComInbox>().0.push(ComSay::StreamStart);
                }
                if world.resource::<SomaThread>().stream == Some(task) {
                    world
                        .resource_mut::<ComInbox>()
                        .0
                        .push(ComSay::StreamDelta(text));
                }
            }
            Message::Completed { task, answer } => complete(world, task, answer),
            Message::Unknown {
                task,
                operation,
                attempt,
            } => {
                world
                    .resource_mut::<Notice>()
                    .show("soma: outcome unknown; task retained");
                world.resource_mut::<ComInbox>().say(
                    Speaker::System,
                    format!(
                        "task {} awaits original operation {} attempt {}; no repeat",
                        hex(&task),
                        hex(&operation),
                        hex(&attempt)
                    ),
                );
            }
            Message::Failed {
                request,
                task,
                reason,
            } => {
                let pos =
                    world.resource::<SomaPending>().0.iter().position(|p| {
                        request == Some(p.request) || task.is_some() && p.task == task
                    });
                let who =
                    pos.map(|index| world.resource_mut::<SomaPending>().0.remove(index).identity);
                if task.is_some() && world.resource::<SomaThread>().stream == task {
                    world.resource_mut::<SomaThread>().stream = None;
                    if let Some(who) = who {
                        world
                            .resource_mut::<ComInbox>()
                            .finish_stream_as(format!("soma: {reason}"), who);
                    } else {
                        world
                            .resource_mut::<ComInbox>()
                            .finish_stream(format!("soma: {reason}"));
                    }
                } else if let Some(who) = who {
                    world.resource_mut::<ComInbox>().say_as(
                        Speaker::System,
                        format!("soma: {reason}"),
                        who,
                    );
                } else {
                    world
                        .resource_mut::<ComInbox>()
                        .say(Speaker::System, format!("soma: {reason}"));
                }
                world
                    .resource_mut::<Notice>()
                    .show("soma: task needs attention");
            }
            Message::Control {
                request,
                task,
                revision,
            } => {
                let _ = request;
                world
                    .resource_mut::<Notice>()
                    .show(format!("task {} control {revision}", &hex(&task)[..12]));
            }
        }
    }
}
fn complete(world: &mut World, task: Id, answer: String) {
    let Some(index) = world
        .resource::<SomaPending>()
        .0
        .iter()
        .position(|p| p.task == Some(task))
    else {
        world
            .resource_mut::<Notice>()
            .show("soma: result has no captured presentation caller");
        return;
    };
    let pending = world.resource_mut::<SomaPending>().0.remove(index);
    if world.resource::<SomaThread>().stream == Some(task) {
        world.resource_mut::<SomaThread>().stream = None;
        world
            .resource_mut::<ComInbox>()
            .finish_stream_as(answer.clone(), pending.identity.clone());
    } else {
        world.resource_mut::<ComInbox>().say_as(
            Speaker::System,
            answer.clone(),
            pending.identity.clone(),
        );
    }
    world
        .resource_mut::<Notice>()
        .show("soma: task completed and saved");
    if !pending.project {
        return;
    }
    let concepts = soma_kernel::concepts_of(&pending.question, &answer);
    let q = hash(pending.question.as_bytes());
    let a = hash(answer.as_bytes());
    let from = world
        .resource::<SomaThread>()
        .ends
        .get(&pending.identity.attachment)
        .copied()
        .unwrap_or_else(soma_kernel::soma_anchor);
    let mut links = vec![(from, q), (q, a)];
    for concept in &concepts {
        links.push((a, hash(concept.as_bytes())));
    }
    let shared = world.resource::<SharedGraphSession>().clone();
    let texts = ["soma", pending.question.as_str(), answer.as_str()]
        .into_iter()
        .chain(concepts.iter().map(String::as_str));
    match super::content::cast(&shared, &pending.identity, texts, |graph| {
        graph.cast(pending.identity.neuron, links)
    }) {
        Ok(_) => {
            world
                .resource_mut::<SomaThread>()
                .ends
                .insert(pending.identity.attachment, a);
            shared.bump();
        }
        Err(reason) => {
            world.resource_mut::<ComInbox>().say_as(
                Speaker::System,
                format!(
                    "task {} is saved; exchange links need attention: {reason}",
                    hex(&task)
                ),
                pending.identity,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::identity::{RobotRegistry, refresh};
    use super::*;
    use cyb_core::robot::{Registry, host::Host, remote};
    fn setup() -> (
        tempfile::TempDir,
        World,
        Identity,
        Identity,
        std::sync::mpsc::SyncSender<Message>,
        std::sync::mpsc::Receiver<Command>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let mut world = World::new();
        let session = cyb_core::GraphSession::ephemeral();
        let registry = Registry::from_database(session.database()).unwrap();
        let host = Host::new(dir.path().into(), dir.path().join("cyb"), "desktop".into()).unwrap();
        let shared = SharedGraphSession {
            session: std::sync::Arc::new(std::sync::Mutex::new(session)),
            version: Default::default(),
        };
        world.insert_resource(shared);
        world.init_resource::<Notice>();
        world.init_resource::<ComInbox>();
        world.init_resource::<SomaPending>();
        world.init_resource::<SomaThread>();
        world.init_resource::<super::super::models::MindStatus>();
        world.insert_resource(RobotRegistry(registry.clone()));
        world.insert_resource(RobotHost(host.clone()));
        host.execute(&registry, &["create", "first", &remote::hex(&[1; 32])])
            .unwrap();
        refresh(&mut world).unwrap();
        let first = world.resource::<Identity>().clone();
        host.execute(&registry, &["create", "second", &remote::hex(&[2; 32])])
            .unwrap();
        refresh(&mut world).unwrap();
        let second = world.resource::<Identity>().clone();
        let (bridge, events, commands) = Bridge::fixture();
        world.insert_non_send_resource(bridge);
        (dir, world, first, second, events, commands)
    }
    #[test]
    fn out_of_order_results_keep_task_authorship_instead_of_fifo_or_current_selection() {
        let (_dir, mut world, first, second, events, _commands) = setup();
        world.resource_mut::<SomaPending>().0 = vec![
            PendingThought {
                request: [10; 32],
                task: Some([11; 32]),
                question: "first".into(),
                identity: first.clone(),
                project: false,
            },
            PendingThought {
                request: [20; 32],
                task: Some([21; 32]),
                question: "second".into(),
                identity: second.clone(),
                project: false,
            },
        ];
        events
            .send(Message::Completed {
                task: [21; 32],
                answer: "second answer".into(),
            })
            .unwrap();
        events
            .send(Message::Completed {
                task: [11; 32],
                answer: "first answer".into(),
            })
            .unwrap();
        poll_soma(&mut world);
        let lines = world
            .resource::<ComInbox>()
            .0
            .iter()
            .filter_map(|say| match say {
                ComSay::LineAt(_, text, who) => {
                    Some((text.clone(), who.neuron, who.network.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            vec![
                ("second answer".into(), second.neuron, second.network),
                ("first answer".into(), first.neuron, first.network)
            ]
        );
        assert!(world.resource::<SomaPending>().0.is_empty());
    }
    #[test]
    fn queued_request_pins_identity_model_and_rejects_mismatched_admission() {
        let (_dir, mut world, first, second, events, commands) = setup();
        world
            .resource_mut::<super::super::models::MindStatus>()
            .model = Some("/models/first.model".into());
        ask_as(&mut world, "a captured question", first.clone());
        world
            .resource_mut::<super::super::models::MindStatus>()
            .model = Some("/models/second.model".into());
        let request = match commands.try_recv().unwrap() {
            Command::Ask {
                request,
                identity,
                model,
                ..
            } => {
                assert_eq!(identity.neuron, first.neuron);
                assert_eq!(model, std::path::PathBuf::from("/models/first.model"));
                request
            }
            _ => panic!("not an ask"),
        };
        events
            .send(Message::Admitted {
                request,
                task: [9; 32],
                question: "a captured question".into(),
                identity: second,
                project: false,
            })
            .unwrap();
        poll_soma(&mut world);
        assert_eq!(world.resource::<SomaPending>().0[0].task, None);
        assert_eq!(
            world.resource::<SomaPending>().0[0].identity.neuron,
            first.neuron
        );
        assert!(command(
            &mut world,
            &format!("task run {}", hex(&[9; 32])),
            None
        ));
        assert!(commands.try_recv().is_err());
    }
    #[test]
    fn structured_tool_streams_and_unknown_child_streams_do_not_become_user_answers() {
        let (_dir, mut world, first, _second, events, _commands) = setup();
        world.resource_mut::<SomaPending>().0.push(PendingThought {
            request: [10; 32],
            task: Some([11; 32]),
            question: "first".into(),
            identity: first.clone(),
            project: false,
        });
        events.send(Message::Started([99; 32])).unwrap();
        events
            .send(Message::Delta([99; 32], "child data".into()))
            .unwrap();
        events.send(Message::Started([11; 32])).unwrap();
        events
            .send(Message::Delta([11; 32], "{\"kind\":\"tool\"}".into()))
            .unwrap();
        poll_soma(&mut world);
        assert!(world.resource::<ComInbox>().0.is_empty());
        events.send(Message::Started([11; 32])).unwrap();
        events
            .send(Message::Delta([11; 32], "final answer".into()))
            .unwrap();
        events
            .send(Message::Completed {
                task: [11; 32],
                answer: "final answer".into(),
            })
            .unwrap();
        poll_soma(&mut world);
        assert!(world.resource::<ComInbox>().0.iter().any(|say|matches!(say,ComSay::StreamEndAt(text,who)if text=="final answer"&&who.neuron==first.neuron)));
    }
}
