use super::*;
const SCHEMA: &str = "cyb/robot-registry/1";
const MAX_RECORD: usize = 8 * 1024 * 1024;
pub(super) fn err(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
pub(super) fn hash(bytes: &[u8]) -> Particle {
    *cyber_hemera::hash(bytes).as_bytes()
}
pub(super) fn namespace() -> Particle {
    hash(b"cyb/robot-registry/1")
}
pub(super) fn label(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
        return Err("invalid robot name/device/kind".into());
    }
    Ok(())
}
pub(super) fn next_revision(prior: Option<u64>) -> Result<u64> {
    prior.map_or(Ok(0), |n| {
        n.checked_add(1).ok_or("binding revision exhausted".into())
    })
}
pub fn binding_id(subject: &SubjectRef, network: &NetworkRef) -> Result<Particle> {
    subject.validate().map_err(err)?;
    network.validate().map_err(err)?;
    Ok(hash(
        &serde_json::to_vec(&("cyb/robot-binding-key/1", subject, network)).map_err(err)?,
    ))
}
pub(super) fn control_statement(a: &Attachment) -> Result<Particle> {
    Ok(hash(
        &serde_json::to_vec(&(
            "cyb/robot-control/1",
            &a.binding.subject,
            &a.binding.network,
            a.binding.policy,
            &a.key_ref,
            &a.devices,
        ))
        .map_err(err)?,
    ))
}
pub(super) fn validate_attachment(a: &Attachment) -> Result<()> {
    a.binding.validate().map_err(err)?;
    if a.id != binding_id(&a.binding.subject, &a.binding.network)?
        || a.devices.len() > 256
        || a.devices.windows(2).any(|w| w[0] >= w[1])
    {
        return Err("invalid attachment key/devices".into());
    }
    for device in &a.devices {
        label(device)?;
    }
    match a.binding.access {
        Access::Observe
            if a.key_ref.is_none() && a.proof.is_none() && a.binding.evidence.is_none() =>
        {
            Ok(())
        }
        Access::Control => {
            if !matches!(a.binding.network, NetworkRef::Native(_)) {
                return Err("unsupported signing network".into());
            }
            let subject = a
                .binding
                .subject
                .native()
                .ok_or("unsupported signing subject")?;
            let locator = a.key_ref.as_ref().ok_or("missing key locator")?;
            if locator.is_empty() || locator.len() > 2048 || locator.chars().any(char::is_control) {
                return Err("invalid key locator".into());
            }
            let proof = a.proof.as_ref().ok_or("missing control proof")?;
            if a.binding.evidence != Some(hash(proof))
                || !neuron_node::authority::verify_evidence(subject, control_statement(a)?, proof)
            {
                return Err("invalid control proof".into());
            }
            Ok(())
        }
        _ => Err("unsupported attachment access profile".into()),
    }
}
fn validate(robot: &Robot) -> Result<()> {
    label(&robot.name)?;
    if robot.attachments.len() > neuron_model::identity::MAX_ATTACHMENTS
        || robot.attachments.windows(2).any(|w| w[0].id >= w[1].id)
    {
        return Err("invalid attachment map".into());
    }
    for a in &robot.attachments {
        validate_attachment(a)?;
    }
    if let Some(id) = robot.selected {
        if robot
            .attachment(id)
            .ok_or("selected attachment missing")?
            .binding
            .state
            != BindingState::Attached
        {
            return Err("selected attachment inactive".into());
        }
    }
    Ok(())
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Command {
    Rename(String),
    Select(Option<Particle>),
    Attach {
        expected: Option<u64>,
        attachment: Attachment,
    },
    State {
        id: Particle,
        expected: u64,
        state: BindingState,
    },
    Admit(super::PendingAction),
    Dispatch {
        action: super::PendingAction,
        evidence: Vec<u8>,
    },
    Outcome {
        attempt: Particle,
        outcome: super::Outcome,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    schema: String,
    previous: Option<HeadRef>,
    request: Particle,
    revision: u64,
    pub command: Command,
    robot: Robot,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeadRef {
    index: u64,
    commit: Particle,
}
pub(super) fn read(graph: &ApplicationGraph, head: Head) -> Result<Record> {
    let content = graph
        .get(&head.commit)
        .map_err(err)?
        .ok_or("missing robot record")?;
    if content.codec() != Codec::Blob || content.bytes().len() > MAX_RECORD {
        return Err("invalid robot codec/size".into());
    }
    let record: Record = serde_json::from_slice(content.bytes()).map_err(err)?;
    if record.schema != SCHEMA
        || record.revision != head.index
        || serde_json::to_vec(&record).map_err(err)? != content.bytes()
        || record.previous.as_ref().map(|h| h.index.checked_add(1))
            != if head.index == 0 {
                None
            } else {
                Some(Some(head.index))
            }
    {
        return Err("invalid robot record".into());
    }
    validate(&record.robot)?;
    if let Command::Admit(action) | Command::Dispatch { action, .. } = &record.command {
        action.validate().map_err(err)?;
    }
    if let Command::Dispatch { action, evidence } = &record.command {
        let subject = action
            .context
            .subject
            .native()
            .ok_or("unsupported dispatch subject")?;
        if !neuron_node::authority::verify_evidence(
            subject,
            super::dispatch::statement(action)?,
            evidence,
        ) {
            return Err("invalid action evidence".into());
        }
    }
    if let Some(prior) = &record.previous {
        graph
            .get(&prior.commit)
            .map_err(err)?
            .ok_or("missing prior robot record")?;
    }
    for attachment in &record.robot.attachments {
        if let Some(proof) = &attachment.proof {
            let content = graph
                .get(&hash(proof))
                .map_err(err)?
                .ok_or("missing control evidence")?;
            if content.codec() != Codec::Blob || content.bytes() != proof {
                return Err("corrupt control evidence".into());
            }
        }
    }
    Ok(record)
}
pub(super) fn current(graph: &ApplicationGraph) -> Result<(Option<Head>, Robot)> {
    let head = graph.head(&namespace()).map_err(err)?;
    Ok((
        head,
        match head {
            Some(head) => read(graph, head)?.robot,
            None => Robot::default(),
        },
    ))
}
pub(super) fn publish(
    graph: &ApplicationGraph,
    expected: Option<Head>,
    robot: Robot,
    request: Particle,
    command: Command,
    fresh: bool,
) -> Result<Head> {
    validate(&robot)?;
    let revision = next_revision(expected.map(|h| h.index))?;
    let record = Record {
        schema: SCHEMA.into(),
        previous: expected.map(|h| HeadRef {
            index: h.index,
            commit: h.commit,
        }),
        request,
        revision,
        command,
        robot,
    };
    let bytes = serde_json::to_vec(&record).map_err(err)?;
    if bytes.len() > MAX_RECORD {
        return Err("robot record limit".into());
    }
    let content = Content::new(Codec::Blob, bytes).map_err(err)?;
    let head = Head {
        index: revision,
        commit: content.id(),
    };
    let mut contents = std::collections::BTreeMap::new();
    contents.insert(content.id(), content);
    let mut required: Vec<_> = expected.into_iter().map(|h| h.commit).collect();
    for a in &record.robot.attachments {
        if let Some(proof) = &a.proof {
            let c = Content::new(Codec::Blob, proof.clone()).map_err(err)?;
            required.push(c.id());
            contents.insert(c.id(), c);
        }
    }
    let proposal = Proposal {
        namespace: namespace(),
        request,
        expected,
        head,
        content: contents.into_values().collect(),
        required,
        claims: vec![],
    };
    if fresh {
        graph.commit_fresh(&proposal, |_| Ok(())).map_err(err)
    } else {
        graph.commit(&proposal, |_| Ok(())).map_err(err)
    }
}
