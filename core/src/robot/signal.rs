use super::*;
impl Registry {
    /// Bind and sign the complete canonical native signal before local publication.
    /// Native local acceptance is not a remote network finality assertion.
    pub fn cast_signal(
        &self,
        session: &mut crate::GraphSession,
        key: &VaultKey,
        binding: Particle,
        revision: u64,
        request: Particle,
        links: impl IntoIterator<Item = (Particle, Particle, u64)>,
    ) -> Result<Particle> {
        let robot = self.robot()?;
        let a = robot.attachment(binding).ok_or("missing attachment")?;
        if a.binding.revision != revision {
            return Err("selected binding is stale".into());
        }
        let neuron = a
            .binding
            .subject
            .native()
            .ok_or("foreign signal profile is unsupported")?;
        let NetworkRef::Native(network) = a.binding.network else {
            return Err("foreign network profile is unsupported".into());
        };
        let signal = session.prepare_signal(neuron, network, links);
        self.publish_signal(session, key, binding, revision, request, signal)
    }
    /// A robot that also casts local signals owns their sequence locally. Its
    /// payment is another full signal in that sequence, not a server-assigned
    /// Operation::Pay that could race the next locally admitted signal.
    pub fn pay_signal(
        &self,
        session: &mut crate::GraphSession,
        key: &VaultKey,
        binding: Particle,
        revision: u64,
        request: Particle,
        to: Particle,
        amount: u64,
    ) -> Result<Particle> {
        if amount == 0 {
            return Err("payment must be positive".into());
        }
        let robot = self.robot()?;
        let a = robot.attachment(binding).ok_or("missing attachment")?;
        if a.binding.revision != revision {
            return Err("selected binding is stale".into());
        }
        let neuron = a
            .binding
            .subject
            .native()
            .ok_or("unsupported payment subject")?;
        if session.native_balance(&neuron) < amount {
            return Err("insufficient synchronized native balance".into());
        }
        if neuron != to && session.native_balance(&to).checked_add(amount).is_none() {
            return Err("recipient balance overflow".into());
        }
        let NetworkRef::Native(network) = a.binding.network else {
            return Err("unsupported payment network".into());
        };
        let mut signal = session.prepare_signal(neuron, network, []);
        signal.delta_pi.push((to, amount));
        self.publish_signal(session, key, binding, revision, request, signal)
    }
    /// Publish an explicitly prepared complete signal, including its token,
    /// valence and proof. The caller cannot substitute its signing subject or
    /// destination. Admission and dispatch still enforce the live grant.
    pub fn publish_signal(
        &self,
        session: &mut crate::GraphSession,
        key: &VaultKey,
        binding: Particle,
        revision: u64,
        request: Particle,
        signal: cybergraph::Signal,
    ) -> Result<Particle> {
        let robot = self.robot()?;
        let attachment = robot.attachment(binding).ok_or("missing attachment")?;
        if attachment.binding.revision != revision
            || attachment.binding.subject.native() != Some(signal.neuron)
            || attachment.binding.network != NetworkRef::Native(signal.network)
            || signal.links.iter().any(|link| link.neuron != signal.neuron)
        {
            return Err("prepared signal differs from its captured subject/network/binding".into());
        }
        let bytes = foculus::signal_codec::encode_signal(&signal).map_err(err)?;
        let action = self.admit(request, binding, "native/signal", bytes)?;
        if action.context.binding_revision != revision {
            return Err("selected binding changed during admission".into());
        }
        let result = self.dispatch(&action, key, |_, _| session.commit_public(signal))?;
        match result {
            Ok(id) => {
                self.complete(request, Outcome::Success(id.to_vec()))
                    .map_err(|e| {
                        format!("signal committed as {id:?}; result recording failed: {e}")
                    })?;
                Ok(id)
            }
            // A storage error may follow a committed transaction. Keep the dispatch
            // unknown until exact native history resolves it; never infer no effect.
            Err(e) => Err(format!(
                "native publication outcome requires reconciliation: {e}"
            )),
        }
    }
    pub fn reconcile_signal(
        &self,
        session: &crate::GraphSession,
        request: Particle,
    ) -> Result<Option<Particle>> {
        let Some(action) = self.attempt(request)? else {
            return Ok(None);
        };
        if action.kind != "native/signal" {
            return Err("attempt is not a native signal".into());
        }
        let signal = foculus::signal_codec::decode_signal(&action.payload).map_err(err)?;
        if action.context.subject.native() != Some(signal.neuron)
            || action.context.network != NetworkRef::Native(signal.network)
        {
            return Err("signal context mismatch".into());
        }
        let Some(stored) = session
            .graph()
            .chains
            .get(&signal.neuron)
            .and_then(|chain| chain.entries.get(&signal.step))
        else {
            return Ok(None);
        };
        if foculus::signal_codec::encode_signal(stored).map_err(err)? != action.payload {
            return Err("conflicting native signal at admitted step".into());
        }
        let id = stored.hash();
        self.complete(request, Outcome::Success(id.to_vec()))?;
        Ok(Some(id))
    }
}
