//! Common body-independent construction; presentation owns no task runtime.
use super::*;
pub type TaskAgent = soma_agent::Agent<RuntimeAuthority>;
pub struct TaskOptions {
    pub boot: Particle,
    pub slots: usize,
    pub instruction_budget: u64,
}
impl host::Host {
    pub fn task_agent(
        &self,
        registry: &Registry,
        attachment: Particle,
        revision: u64,
        options: TaskOptions,
    ) -> Result<TaskAgent> {
        let robot = registry.robot()?;
        let binding = robot
            .attachment(attachment)
            .ok_or("missing task attachment")?;
        if binding.binding.revision != revision {
            return Err("captured task revision changed".into());
        }
        let locator = binding
            .key_ref
            .as_deref()
            .ok_or("task attachment has no custody")?;
        let key = custody::load(std::path::Path::new(locator))?.handle;
        let subject = key.subject();
        let existing = neuron_engine::Neuron::new(
            neuron_node::Graph::from_database(registry.database()),
            neuron_node::Rune,
        )
        .inspect(subject);
        let epoch = match existing {
            Ok(view) => view.state.epoch,
            Err(neuron_engine::Error::Missing) => 0,
            Err(e) => return Err(format!("{e:?}")),
        };
        let authority = registry.runtime_authority(
            attachment,
            revision,
            key,
            self.device.clone(),
            RuntimePolicy {
                epoch,
                acts: [soma_agent::HOST].into(),
                progs: None,
            },
        )?;
        let profile = soma_agent::Profile {
            subject,
            network: authority.network(),
            policy: authority.policy_id(),
            epoch,
            attachment,
            binding_revision: revision,
            device: authority.device_id(),
            worker: hash(b"cyb/soma-local-worker/1"),
            boot: options.boot,
            slots: options.slots,
            total_steps: options.instruction_budget,
        };
        soma_agent::Agent::open(registry.database(), authority, profile)
    }
}
