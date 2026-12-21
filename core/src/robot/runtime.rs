//! The existing attachment supplies engine authority. No synthetic child actor.
use super::*;
use neuron_engine::{Action, Authority, Error};
use std::collections::BTreeSet;
#[derive(Clone)]
pub struct RuntimePolicy {
    pub epoch: u64,
    pub acts: BTreeSet<u64>,
    pub progs: Option<BTreeSet<Particle>>,
}
#[derive(Clone)]
pub struct RuntimeAuthority {
    registry: Registry,
    attachment: Attachment,
    key: Arc<VaultKey>,
    device: String,
    policy: RuntimePolicy,
}
impl Registry {
    /// Trusted host policy only. Never construct this from model/tool output.
    pub fn runtime_authority(
        &self,
        id: Particle,
        revision: u64,
        key: Arc<VaultKey>,
        device: String,
        policy: RuntimePolicy,
    ) -> Result<RuntimeAuthority> {
        label(&device)?;
        if policy.acts.len() > 256 || policy.progs.as_ref().is_some_and(|p| p.len() > 256) {
            return Err("runtime scope limit".into());
        }
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let attachment = current(&graph)?
            .1
            .attachment(id)
            .cloned()
            .ok_or("missing runtime attachment")?;
        let authority = RuntimeAuthority {
            registry: self.clone(),
            attachment,
            key,
            device,
            policy,
        };
        if authority.attachment.binding.revision != revision {
            return Err("captured runtime revision changed".into());
        }
        authority
            .check_binding(&graph)
            .map_err(|_| "runtime binding denied")?;
        Ok(authority)
    }
}
impl RuntimeAuthority {
    pub fn attachment(&self) -> &Attachment {
        &self.attachment
    }
    pub fn device_id(&self) -> Particle {
        hash(&[b"cyb/local-device/1".as_slice(), self.device.as_bytes()].concat())
    }
    pub fn subject(&self) -> Particle {
        self.key.subject()
    }
    pub fn network(&self) -> Particle {
        match self.attachment.binding.network {
            NetworkRef::Native(n) => n,
            _ => unreachable!("validated native authority"),
        }
    }
    pub fn policy_id(&self) -> Particle {
        self.attachment.binding.policy
    }
    fn check_binding(&self, graph: &ApplicationGraph) -> std::result::Result<(), Error> {
        let robot = current(graph).map_err(|_| Error::Denied)?.1;
        let a = robot.attachment(self.attachment.id).ok_or(Error::Denied)?;
        if a != &self.attachment
            || a.binding.state != BindingState::Attached
            || a.binding.access != Access::Control
            || a.binding.subject.native() != Some(self.key.subject())
            || !matches!(a.binding.network, NetworkRef::Native(_))
            || a.key_ref.as_deref() != Some(self.key.locator())
            || !a.devices.contains(&self.device)
        {
            return Err(Error::Denied);
        }
        Ok(())
    }
    fn check(
        &self,
        graph: &ApplicationGraph,
        action: &Action<'_>,
    ) -> std::result::Result<(), Error> {
        self.check_binding(graph)?;
        if action.neuron != self.subject()
            || action.network != self.network()
            || action.policy != self.policy_id()
            || action.epoch != self.policy.epoch
            || action
                .act
                .is_some_and(|act| !self.policy.acts.contains(&act))
            || action
                .allowed_acts
                .iter()
                .any(|act| !self.policy.acts.contains(act))
            || self
                .policy
                .progs
                .as_ref()
                .is_some_and(|progs| action.prog.is_none_or(|prog| !progs.contains(&prog)))
        {
            return Err(Error::Denied);
        }
        Ok(())
    }
}
impl Authority for RuntimeAuthority {
    fn authorize(&self, action: &Action<'_>) -> std::result::Result<Vec<u8>, Error> {
        let graph = self.registry.inner.lock().map_err(|_| Error::Denied)?;
        self.check(&graph, action)?;
        self.key
            .vault
            .sign_statement(self.subject(), action.statement)
    }
    fn with_current(
        &self,
        action: &Action<'_>,
        commit: &mut dyn FnMut() -> std::result::Result<(), Error>,
    ) -> std::result::Result<(), Error> {
        let graph = self.registry.inner.lock().map_err(|_| Error::Denied)?;
        self.check(&graph, action)?;
        commit()
    }
}
