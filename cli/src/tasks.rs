//! Headless entry to the same captured task host used by the Bevy body.
use cyb_core::robot::{host::Host, tasks::*, *};
use soma_kernel::agent::{self, Event, Parameters, Provider};
use std::{
    io::Read,
    path::Path,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, String>;
fn id(text: &str) -> Result<[u8; 32]> {
    remote::parse_id(text)
}
fn json(value: &impl serde::Serialize) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string(value).map_err(|e| e.to_string())?
    );
    Ok(())
}
fn input<T: serde::de::DeserializeOwned>(path: &str) -> Result<T> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(MAX_RECORD as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_RECORD {
        return Err("task input file limit".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
pub fn command(args: &[String]) -> Result<()> {
    let (_session, registry, host) = super::registry::open()?;
    in_session(&registry, &host, args)
}
pub fn in_session(registry: &Registry, host: &Host, args: &[String]) -> Result<()> {
    let mut words = args.iter().map(String::as_str).collect::<Vec<_>>();
    if words.is_empty() || words == ["help"] {
        println!(
            "task [--attachment ID] list | show TASK | schedules | prepared | ask TEXT | submit INPUT.json | run TASK | cancel TASK REV | steer TASK REV TEXT | model TASK REV PATH | context TASK REV FILE | schedule FILE | due TIMESTAMP | enable SCHEDULE OCCURRENCE true|false | recover"
        );
        return Ok(());
    }
    let attachment = if words.first() == Some(&"--attachment") {
        if words.len() < 3 {
            return Err("--attachment requires ID and command".into());
        }
        let value = host::lookup(registry, words[1])?;
        words.drain(..2);
        value
    } else {
        registry
            .robot()?
            .selected
            .ok_or("select an attachment with cy neuron use ID")?
    };
    let robot = registry.robot()?;
    let binding = robot
        .attachment(attachment)
        .ok_or("missing task attachment")?;
    let subject = binding.binding.subject.native().ok_or(
        "foreign task execution profile is unsupported; public neuron remains inspectable",
    )?;
    let NetworkRef::Native(network) = binding.binding.network else {
        return Err("native task network required".into());
    };
    let reader = TaskReader::new(registry.database(), subject, network)?;
    match words.as_slice() {
        ["list"] => return json(&reader.tasks()?),
        ["show", task] => {
            let task = id(task)?;
            return json(
                &serde_json::json!({"task":reader.task(task)?,"status":reader.status(task)?.name(),"observations":reader.observations(task)?}),
            );
        }
        ["schedules"] => return json(&reader.schedules()?),
        ["prepared"] => return json(&reader.prepared()?),
        _ => {}
    }
    // Resolve routine syntax before any placement/activation side effect.
    let valid = match words.as_slice() {
        ["ask", ..] if words.len() > 1 => true,
        ["submit" | "run" | "schedule" | "due", _] => true,
        ["cancel", _, _] => true,
        ["steer", _, _, ..] if words.len() > 3 => true,
        ["model" | "context" | "enable", _, _, _] => true,
        ["recover"] => true,
        _ => false,
    };
    if !valid {
        return Err("invalid task command; see cy task help".into());
    }
    match words.as_slice() {
        ["run", task] => {
            reader.task(id(task)?)?;
        }
        ["cancel", task, revision] | ["model", task, revision, _] => {
            let task = reader.task(id(task)?)?;
            let revision: u64 = revision.parse().map_err(|_| "invalid control revision")?;
            if task.control.revision != revision {
                return Err("stale control revision".into());
            }
        }
        ["steer", task, revision, ..] => {
            let task = reader.task(id(task)?)?;
            let revision: u64 = revision.parse().map_err(|_| "invalid control revision")?;
            if task.control.revision != revision {
                return Err("stale control revision".into());
            }
        }
        ["submit", path] => {
            let _: Input = input(path)?;
        }
        ["context", task, revision, path] => {
            let task = reader.task(id(task)?)?;
            let revision: u64 = revision.parse().map_err(|_| "invalid control revision")?;
            if task.control.revision != revision {
                return Err("stale control revision".into());
            }
            let _: Context = input(path)?;
        }
        ["schedule", path] => {
            let _: Schedule = input(path)?;
        }
        ["due", value] => {
            let _: u64 = value.parse().map_err(|_| "invalid due timestamp")?;
        }
        ["enable", schedule, occurrence, enabled] => {
            id(schedule)?;
            let _: u32 = occurrence.parse().map_err(|_| "invalid occurrence")?;
            let _: bool = enabled.parse().map_err(|_| "use true or false")?;
        }
        _ => {}
    }
    let tasks = host.task_agent(
        registry,
        attachment,
        binding.binding.revision,
        TaskOptions {
            boot: host::nonce()?,
            slots: 4,
            instruction_budget: 10_000_000,
        },
    )?;
    match words.as_slice() {
        ["ask", question @ ..] => {
            let p = &tasks.profile;
            let workspace = std::env::current_dir()
                .map_err(|e| e.to_string())?
                .canonicalize()
                .map_err(|e| e.to_string())?;
            let workspace = workspace
                .to_str()
                .ok_or("workspace path is not UTF-8")?
                .to_owned();
            let cfg = soma_kernel::SomaConfig::default();
            let model = agent::pin(
                &cfg.model,
                cfg.max_tokens as u32,
                Parameters {
                    temperature: cfg.temperature,
                    ..Default::default()
                },
            )?;
            let context = Context {
                subject,
                network,
                attachment,
                binding_revision: p.binding_revision,
                policy: p.policy,
                epoch: p.epoch,
                now: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| e.to_string())?
                    .as_secs(),
                soul: hash(b"cyb/soma-default-soul/1"),
                model,
                tools: vec![read_tool(), hash_tool()],
                workspace_revision: hash(workspace.as_bytes()),
                workspace,
                memory: vec![],
                disclosure: vec![],
                conversation: None,
                goal: None,
                plan: None,
                rounds: 32,
            };
            let task = tasks.submit(Input {
                nonce: host::nonce()?,
                text: question.join(" "),
                context,
                allowance: 100_000,
                parent: None,
            })?;
            eprintln!("task {}", hex(&task));
            run(&tasks, task)
        }
        ["submit", path] => {
            let task = tasks.submit(input(path)?)?;
            println!("{}", hex(&task));
            Ok(())
        }
        ["run", task] => run(&tasks, id(task)?),
        ["cancel", task, revision] => json(&tasks.control(
            id(task)?,
            revision.parse().map_err(|_| "invalid control revision")?,
            Change::Cancel,
        )?),
        ["steer", task, revision, text @ ..] => json(&tasks.control(
            id(task)?,
            revision.parse().map_err(|_| "invalid control revision")?,
            Change::Steer(text.join(" ")),
        )?),
        ["model", task, revision, path] => {
            let task = id(task)?;
            let mut context = tasks.context(tasks.task(task)?.control.context)?;
            let parameters = serde_json::from_str(&context.model.parameters)
                .map_err(|_| "current provider parameters are incompatible")?;
            context.model = agent::pin(Path::new(path), context.model.max_tokens, parameters)?;
            json(&tasks.control(
                task,
                revision.parse().map_err(|_| "invalid control revision")?,
                Change::Context(context),
            )?)
        }
        ["context", task, revision, path] => json(&tasks.control(
            id(task)?,
            revision.parse().map_err(|_| "invalid control revision")?,
            Change::Context(input(path)?),
        )?),
        ["schedule", path] => {
            println!("{}", hex(&tasks.schedule(input(path)?)?));
            Ok(())
        }
        ["due", now] => json(&tasks.due(now.parse().map_err(|_| "invalid due timestamp")?)?),
        ["enable", schedule, occurrence, enabled] => tasks.enable_schedule(
            id(schedule)?,
            occurrence.parse().map_err(|_| "invalid occurrence")?,
            enabled.parse().map_err(|_| "use true or false")?,
        ),
        ["recover"] => json(&tasks.recover_admissions()?),
        _ => unreachable!(),
    }
}
fn run(tasks: &TaskAgent, root: [u8; 32]) -> Result<()> {
    let mut provider = Tools {
        model: Provider::spawn()?,
    };
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        let (progress, events) = agent::drive(tasks, &mut provider, root)?;
        for event in events {
            if let Event::Unknown(c) = event {
                eprintln!(
                    "model outcome unknown for task {} operation {} attempt {}",
                    hex(&c.task),
                    hex(&c.operation),
                    hex(&c.attempt)
                );
            }
        }
        match progress {
            Progress::Completed(answer) => {
                println!("{answer}");
                return Ok(());
            }
            Progress::Cancelled => return Err("task cancelled".into()),
            Progress::Failed(reason) => return Err(reason),
            Progress::Unknown { operation, attempt } if !provider.model.has_pending() => {
                return Err(format!(
                    "unresolved operation {} attempt {}; no automatic retry",
                    hex(&operation),
                    hex(&attempt)
                ));
            }
            Progress::Waiting if !provider.model.has_pending() => {
                let task = tasks.task(root)?;
                if task.children.is_empty() {
                    return Err("task awaits an external event or reconciliation".into());
                }
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            return Err("host run deadline; durable task retained".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
