//! Background body adapter. All durable execution is the shared Soma/neuron API.
use super::{Identity, SharedGraphSession};
use cyb_core::robot::{TaskAgent, host::Host, tasks::*};
use soma_kernel::agent::{self, Event, Parameters, Provider};
use std::result::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    time::{Duration, Instant},
};
pub enum Command {
    Ask {
        request: Id,
        question: String,
        identity: Identity,
        host: Host,
        model: std::path::PathBuf,
        conversation: Id,
        workspace: String,
    },
    Run {
        request: Id,
        task: Id,
        identity: Identity,
        host: Host,
    },
    Recover {
        identity: Identity,
        host: Host,
    },
    Control {
        request: Id,
        task: Id,
        revision: u64,
        change: Edit,
        identity: Identity,
        host: Host,
    },
}
pub enum Edit {
    Cancel,
    Steer(String),
    Model(std::path::PathBuf),
}
#[derive(Clone)]
pub enum Message {
    Admitted {
        request: Id,
        task: Id,
        question: String,
        identity: Identity,
        project: bool,
    },
    Started(Id),
    Delta(Id, String),
    Metrics(Id, String, usize, f32),
    Completed {
        task: Id,
        answer: String,
    },
    Unknown {
        task: Id,
        operation: Id,
        attempt: Id,
    },
    Failed {
        request: Option<Id>,
        task: Option<Id>,
        reason: String,
    },
    Control {
        request: Id,
        task: Id,
        revision: u64,
    },
}
pub struct Bridge {
    pub tx: SyncSender<Command>,
    rx: Receiver<Message>,
}
impl Bridge {
    pub fn spawn(shared: SharedGraphSession) -> Result<Self, String> {
        let (tx, commands) = sync_channel(32);
        let (events, rx) = sync_channel(64);
        std::thread::Builder::new()
            .name("soma-task-body".into())
            .spawn(move || run(shared, commands, events))
            .map_err(|e| e.to_string())?;
        Ok(Self { tx, rx })
    }
    pub fn poll(&self) -> Option<Message> {
        self.rx.try_recv().ok()
    }
    #[cfg(test)]
    pub(super) fn fixture() -> (Self, SyncSender<Message>, Receiver<Command>) {
        let (tx, commands) = sync_channel(32);
        let (events, rx) = sync_channel(64);
        (Self { tx, rx }, events, commands)
    }
}
struct Owner {
    identity: Identity,
    agent: TaskAgent,
    due_error: Option<String>,
}
struct Live {
    owner: Id,
    root: Id,
}
fn owner<'a>(
    owners: &'a mut BTreeMap<Id, Owner>,
    identity: &Identity,
    host: &Host,
) -> Result<&'a TaskAgent, String> {
    if owners.get(&identity.attachment).is_none_or(|o| {
        o.identity.revision != identity.revision
            || o.agent.profile.device
                != hash(&[b"cyb/local-device/1".as_slice(), host.device.as_bytes()].concat())
    }) {
        if !owners.contains_key(&identity.attachment) && owners.len() >= 64 {
            return Err("body active task attachment limit".into());
        }
        let agent = identity.task_agent(host)?;
        owners.insert(
            identity.attachment,
            Owner {
                identity: identity.clone(),
                agent,
                due_error: None,
            },
        );
    }
    Ok(&owners
        .get(&identity.attachment)
        .ok_or("missing task owner")?
        .agent)
}
fn run(shared: SharedGraphSession, commands: Receiver<Command>, events: SyncSender<Message>) {
    let mut provider = match Provider::spawn() {
        Ok(p) => Tools { model: p },
        Err(reason) => {
            let _ = events.send(Message::Failed {
                request: None,
                task: None,
                reason,
            });
            return;
        }
    };
    let mut owners: BTreeMap<Id, Owner> = BTreeMap::new();
    let mut live: BTreeMap<Id, Live> = BTreeMap::new();
    let mut cursor = 0usize;
    let mut unknown = BTreeSet::new();
    let mut disconnected = false;
    let mut due_at = Instant::now();
    loop {
        for _ in 0..16 {
            let command = match commands.try_recv() {
                Ok(c) => c,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            };
            let request = match &command {
                Command::Ask { request, .. }
                | Command::Run { request, .. }
                | Command::Control { request, .. } => Some(*request),
                Command::Recover { .. } => None,
            };
            let result = (|| -> Result<(), String> {
                match command {
                    Command::Ask {
                        request,
                        question,
                        identity,
                        host,
                        model,
                        conversation,
                        workspace,
                    } => {
                        let model = agent::pin(&model, 512, Parameters::default())?;
                        let (memory, disclosure) = recall(&shared, &identity, &question)?;
                        let tasks = owner(&mut owners, &identity, &host)?;
                        let p = &tasks.profile;
                        let context = Context {
                            subject: p.subject,
                            network: p.network,
                            attachment: p.attachment,
                            binding_revision: p.binding_revision,
                            policy: p.policy,
                            epoch: p.epoch,
                            now: now(),
                            soul: hash(b"cyb/soma-default-soul/1"),
                            model,
                            tools: vec![read_tool(), hash_tool()],
                            workspace_revision: hash(workspace.as_bytes()),
                            workspace,
                            memory,
                            disclosure,
                            conversation: Some(conversation),
                            goal: None,
                            plan: None,
                            rounds: 32,
                        };
                        let task = tasks.submit(Input {
                            nonce: request,
                            text: question.clone(),
                            context,
                            allowance: 100_000,
                            parent: None,
                        })?;
                        live.insert(
                            task,
                            Live {
                                owner: identity.attachment,
                                root: task,
                            },
                        );
                        events
                            .send(Message::Admitted {
                                request,
                                task,
                                question,
                                identity,
                                project: true,
                            })
                            .map_err(|_| "body receiver closed")?;
                    }
                    Command::Run {
                        request,
                        task,
                        identity,
                        host,
                    } => {
                        let input = identity.task_reader()?.input(task)?;
                        let tasks = owner(&mut owners, &identity, &host)?;
                        tasks.task(task)?;
                        let project = !tasks
                            .engine
                            .inspect(tasks.profile.subject)
                            .map_err(|e| format!("{e:?}"))?
                            .state
                            .invocations
                            .get(&task)
                            .ok_or("missing runtime task")?
                            .status
                            .terminal();
                        live.insert(
                            task,
                            Live {
                                owner: identity.attachment,
                                root: task,
                            },
                        );
                        unknown.retain(|(id, _, _)| *id != task);
                        events
                            .send(Message::Admitted {
                                request,
                                task,
                                question: input.text,
                                identity,
                                project,
                            })
                            .map_err(|_| "body receiver closed")?;
                    }
                    Command::Recover { identity, host } => {
                        let reader = identity.task_reader()?;
                        if reader.tasks()?.is_empty()
                            && reader.schedules()?.is_empty()
                            && reader.prepared()?.is_empty()
                        {
                            return Ok(());
                        }
                        let tasks = owner(&mut owners, &identity, &host)?;
                        tasks.recover_admissions()?;
                        let view = tasks
                            .engine
                            .inspect(tasks.profile.subject)
                            .map_err(|e| format!("{e:?}"))?;
                        for task in tasks.tasks()? {
                            let Some(job) = view.state.invocations.get(&task.id) else {
                                continue;
                            };
                            if job.parent.is_some() || job.status.terminal() {
                                continue;
                            }
                            live.insert(
                                task.id,
                                Live {
                                    owner: identity.attachment,
                                    root: task.id,
                                },
                            );
                            events
                                .send(Message::Admitted {
                                    request: task.admission,
                                    task: task.id,
                                    question: reader.input(task.id)?.text,
                                    identity: identity.clone(),
                                    project: true,
                                })
                                .map_err(|_| "body receiver closed")?;
                        }
                    }
                    Command::Control {
                        request,
                        task,
                        revision,
                        change,
                        identity,
                        host,
                    } => {
                        let tasks = owner(&mut owners, &identity, &host)?;
                        let change = match change {
                            Edit::Cancel => Change::Cancel,
                            Edit::Steer(s) => Change::Steer(s),
                            Edit::Model(path) => {
                                let mut context =
                                    tasks.context(tasks.task(task)?.control.context)?;
                                let parameters = serde_json::from_str(&context.model.parameters)
                                    .map_err(|_| "incompatible current model parameters")?;
                                context.model =
                                    agent::pin(&path, context.model.max_tokens, parameters)?;
                                Change::Context(context)
                            }
                        };
                        let control = tasks.control(task, revision, change)?;
                        events
                            .send(Message::Control {
                                request,
                                task,
                                revision: control.revision,
                            })
                            .map_err(|_| "body receiver closed")?;
                    }
                };
                Ok(())
            })();
            if let Err(reason) = result {
                if events
                    .send(Message::Failed {
                        request,
                        task: None,
                        reason,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
        if disconnected {
            return;
        }
        for _ in 0..64 {
            let Some(event) = provider.model.poll() else {
                break;
            };
            let c = match &event {
                Event::Started(c)
                | Event::Delta(c, _)
                | Event::Observed(c, _)
                | Event::Unknown(c)
                | Event::Metrics(c, _, _, _) => c,
            };
            // Children share the owner's subject; they are located from the
            // durable catalog, never from whichever UI identity is selected now.
            let found = owners
                .iter()
                .find(|(_, o)| o.agent.task(c.task).is_ok())
                .map(|(id, _)| *id);
            let Some(id) = found else {
                let _ = events.send(Message::Failed {
                    request: None,
                    task: Some(c.task),
                    reason: "provider event has no captured task owner".into(),
                });
                continue;
            };
            let tasks = &owners[&id].agent;
            match event {
                Event::Metrics(c, model, tokens, rate) => {
                    let _ = events.send(Message::Metrics(c.task, model, tokens, rate));
                }
                Event::Started(c) => {
                    let _ = events.send(Message::Started(c.task));
                }
                Event::Delta(c, text) => {
                    let _ = events.send(Message::Delta(c.task, text));
                }
                Event::Observed(c, output) => {
                    if let Err(reason) = tasks.observe(c.task, c.operation, c.attempt, output) {
                        let _ = events.send(Message::Failed {
                            request: None,
                            task: Some(c.task),
                            reason,
                        });
                    }
                }
                Event::Unknown(c) => {
                    let _ = events.send(Message::Unknown {
                        task: c.task,
                        operation: c.operation,
                        attempt: c.attempt,
                    });
                }
            }
        }
        if Instant::now() >= due_at {
            due_at = Instant::now() + Duration::from_secs(1);
            for (id, o) in &mut owners {
                match o.agent.due(now()) {
                    Ok(Some(task)) => {
                        o.due_error = None;
                        if let Ok(input) = o.identity.task_reader().and_then(|r| r.input(task)) {
                            live.insert(
                                task,
                                Live {
                                    owner: *id,
                                    root: task,
                                },
                            );
                            let _ = events.send(Message::Admitted {
                                request: input.nonce,
                                task,
                                question: input.text,
                                identity: o.identity.clone(),
                                project: true,
                            });
                        }
                    }
                    Ok(None) => {
                        o.due_error = None;
                    }
                    Err(reason) => {
                        if o.due_error.as_ref() != Some(&reason) {
                            o.due_error = Some(reason.clone());
                            let _ = events.send(Message::Failed {
                                request: None,
                                task: None,
                                reason,
                            });
                        }
                    }
                }
            }
        }
        if !live.is_empty() {
            let index = cursor % live.len();
            cursor = cursor.wrapping_add(1);
            let root = *live.keys().nth(index).unwrap();
            let work = &live[&root];
            let tasks = &owners[&work.owner].agent;
            match tasks.poll_tree(work.root, &mut provider) {
                Ok(Progress::Completed(answer)) => {
                    let _ = events.send(Message::Completed { task: root, answer });
                    live.remove(&root);
                }
                Ok(Progress::Cancelled) => {
                    let _ = events.send(Message::Failed {
                        request: None,
                        task: Some(root),
                        reason: "task cancelled".into(),
                    });
                    live.remove(&root);
                }
                Ok(Progress::Failed(reason)) | Err(reason) => {
                    let _ = events.send(Message::Failed {
                        request: None,
                        task: Some(root),
                        reason,
                    });
                    live.remove(&root);
                }
                Ok(Progress::Unknown { operation, attempt }) => {
                    if !provider.model.pending(root, operation, attempt)
                        && unknown.insert((root, operation, attempt))
                    {
                        let _ = events.send(Message::Unknown {
                            task: root,
                            operation,
                            attempt,
                        });
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
/// Scope and content are captured from the original submitted identity. Text
/// observations carry their original BBG observation heads into the manifest.
fn recall(
    shared: &SharedGraphSession,
    identity: &Identity,
    question: &str,
) -> Result<(Vec<Memory>, Vec<String>), String> {
    let session = shared
        .session
        .lock()
        .map_err(|_| "graph session poisoned")?;
    let texts = session.text_archive().load().map_err(|e| e.to_string())?;
    let concepts: BTreeSet<_> = soma_kernel::concepts_of(question, "")
        .iter()
        .map(|s| soma_kernel::particle_of(s))
        .collect();
    let cyb_core::robot::NetworkRef::Native(network) = identity.network else {
        return Err("native recall network required".into());
    };
    let legacy = super::super::local_neuron();
    let mut hits = Vec::new();
    let mut order = 0;
    for subject in [identity.neuron, legacy] {
        let Some(chain) = session.graph().chains.get(&subject) else {
            continue;
        };
        for signal in chain.entries.values() {
            if subject != legacy && signal.network != network {
                continue;
            }
            if signal.links.len() < 2 || signal.links[1].from != signal.links[0].to {
                continue;
            }
            let answer = signal.links[1].to;
            let Some(meta) = texts.get(&answer) else {
                continue;
            };
            if meta.text.len() > 4096 {
                continue;
            }
            let score = signal.links[2..]
                .iter()
                .filter(|link| concepts.contains(&link.to))
                .count();
            if score == 0 {
                continue;
            }
            order += 1;
            let scope = if subject == legacy {
                format!("legacy/local-neuron/{}", hex(&subject))
            } else {
                format!("graph/native/{}/{}", hex(&subject), hex(&network))
            };
            hits.push((
                score,
                order,
                Memory {
                    scope,
                    head: meta.observation,
                    content: answer,
                },
            ));
        }
    }
    drop(session);
    // A completed task remains recallable even if a later public exchange-link
    // projection was interrupted or denied. The original observation is data.
    let reader = identity.task_reader()?;
    for task in reader.tasks()? {
        if task.control.cancelled
            || reader
                .status(task.id)
                .map_or(true, |status| status.name() != "completed")
        {
            continue;
        }
        let Some(answer) = &task.answer else {
            continue;
        };
        let score = soma_kernel::concepts_of(answer, "")
            .iter()
            .map(|s| soma_kernel::particle_of(s))
            .filter(|id| concepts.contains(id))
            .count();
        if score == 0 || answer.len() > 4096 {
            continue;
        }
        let Some(observation) = task.observations.last() else {
            continue;
        };
        order += 1;
        hits.push((
            score,
            order,
            Memory {
                scope: format!("soma/task/{}/{}", hex(&identity.neuron), hex(&network)),
                head: *observation,
                content: *observation,
            },
        ));
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    hits.truncate(3);
    let memory: Vec<_> = hits.into_iter().map(|(_, _, m)| m).collect();
    let disclosure = memory
        .iter()
        .map(|m| m.scope.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok((memory, disclosure))
}
