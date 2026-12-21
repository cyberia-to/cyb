use super::*;
pub use neuron_model::action::ActionRequest as PendingAction;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Outcome {
    Success(Vec<u8>),
    Failure(String),
}
pub(super) fn statement(action: &PendingAction) -> Result<Particle> {
    Ok(hash(
        &neuron_model::action::statement_bytes(action).map_err(err)?,
    ))
}
pub(super) fn request_key(domain: &str, request: Particle) -> Result<Particle> {
    Ok(hash(&serde_json::to_vec(&(domain, request)).map_err(err)?))
}
fn grant(a: &Attachment) -> Result<Particle> {
    Ok(hash(
        &serde_json::to_vec(&(
            "cyb/robot-grant/1",
            a.id,
            a.binding.revision,
            a.binding.policy,
            a.binding.evidence,
        ))
        .map_err(err)?,
    ))
}
pub(super) fn context(a: &Attachment) -> Result<ActionContext> {
    if a.binding.state != BindingState::Attached || a.binding.access != Access::Control {
        return Err("binding does not grant control".into());
    }
    Ok(ActionContext {
        subject: a.binding.subject.clone(),
        network: a.binding.network.clone(),
        binding_revision: a.binding.revision,
        prog: None,
        invocation: None,
        policy: a.binding.policy,
        grant: grant(a)?,
    })
}
impl Registry {
    /// A private host operation records its kind only. Plaintext names/values
    /// stay in the closure and are never passed to Registry serialization.
    pub fn private_access<T>(
        &self,
        request: Particle,
        attachment: Particle,
        revision: u64,
        key: &VaultKey,
        operation: &str,
        run: impl FnOnce(&crate::private_vault::PrivateVault) -> Result<T>,
    ) -> Result<T> {
        if !matches!(
            operation,
            "view" | "copy" | "reveal" | "add" | "remove" | "wallet-read" | "wallet-write" | "seed"
        ) {
            return Err("unsupported private operation".into());
        }
        let action = self.admit(
            request,
            attachment,
            "vault/access",
            operation.as_bytes().to_vec(),
        )?;
        if action.context.binding_revision != revision {
            return Err("private binding revision changed".into());
        }
        let result = self.dispatch(&action, key, |_, _| {
            let vault = crate::private_vault::PrivateVault::open(
                self.database(),
                key.subject(),
                std::path::Path::new(key.locator()),
            )?;
            run(&vault)
        })?;
        if result.is_ok() {
            self.complete(
                request,
                Outcome::Success(b"private operation observed".to_vec()),
            )?;
        }
        result
    }
    /// Bounded chronological admission page; non-action rows still advance the
    /// cursor. No returned record authorizes replay of an attempted action.
    pub fn actions(&self, after: Option<u64>) -> Result<(Option<u64>, Vec<PendingAction>)> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let rows = graph.history(&namespace(), after, 64).map_err(err)?;
        let next = rows.last().map(|h| h.index).or(after);
        let mut actions = Vec::new();
        for head in rows {
            if let Command::Admit(action) = read(&graph, head)?.command {
                actions.push(action);
            }
        }
        Ok((next, actions))
    }
    pub fn admitted(&self, request: Particle) -> Result<Option<PendingAction>> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let Some(head) = graph.resolve(&namespace(), &request).map_err(err)? else {
            return Ok(None);
        };
        match read(&graph, head)?.command {
            Command::Admit(action) => Ok(Some(action)),
            _ => Err("request is not an admission".into()),
        }
    }
    pub fn admit(
        &self,
        request: Particle,
        id: Particle,
        kind: &str,
        payload: Vec<u8>,
    ) -> Result<PendingAction> {
        label(kind)?;
        if payload.len() > 8 * 1024 * 1024 {
            return Err("action payload limit".into());
        }
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        // Receipt retry preserves the original immutable selection, even after revocation.
        if let Some(head) = graph.resolve(&namespace(), &request).map_err(err)? {
            return match read(&graph, head)?.command {
                Command::Admit(action)
                    if action.attachment == id
                        && action.kind == kind
                        && action.payload == payload =>
                {
                    Ok(action)
                }
                _ => Err("admission request conflict".into()),
            };
        }
        let (head, robot) = current(&graph)?;
        let a = robot.attachment(id).ok_or("missing attachment")?;
        let action = PendingAction {
            request,
            attachment: id,
            context: context(a)?,
            kind: kind.into(),
            payload,
        };
        action.validate().map_err(err)?;
        publish(
            &graph,
            head,
            robot,
            request,
            Command::Admit(action.clone()),
            false,
        )?;
        Ok(action)
    }
    /// Fresh durable claim then synchronous callback under the current-grant lock.
    /// A panic/lost response is unknown, never permission to reconstruct a dispatch.
    pub fn dispatch<T>(
        &self,
        action: &PendingAction,
        key: &VaultKey,
        run: impl FnOnce(&PendingAction, &dyn SigningVault) -> T,
    ) -> Result<T> {
        label(&action.kind)?;
        if action.payload.len() > 8 * 1024 * 1024 {
            return Err("action payload limit".into());
        }
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let admission = graph
            .resolve(&namespace(), &action.request)
            .map_err(err)?
            .ok_or("missing admission")?;
        if read(&graph, admission)?.command != Command::Admit(action.clone()) {
            return Err("admitted action changed".into());
        }
        let (head, robot) = current(&graph)?;
        let a = robot
            .attachment(action.attachment)
            .ok_or("missing attachment")?;
        if action.context != context(a)?
            || a.key_ref.as_deref() != Some(key.locator())
            || a.binding.subject.native() != Some(key.subject())
        {
            return Err("current binding grant denied".into());
        }
        let statement = statement(action)?;
        let evidence = key
            .vault
            .sign_statement(key.subject(), statement)
            .map_err(err)?;
        if !neuron_node::authority::verify_evidence(key.subject(), statement, &evidence) {
            return Err("invalid action signature".into());
        }
        publish(
            &graph,
            head,
            robot,
            request_key("cyb/robot-dispatch/1", action.request)?,
            Command::Dispatch {
                action: action.clone(),
                evidence,
            },
            true,
        )?;
        Ok(run(action, key.vault.as_ref()))
    }
    /// Inspect a durable claim after lost return/restart. This never grants another call.
    pub fn attempt(&self, request: Particle) -> Result<Option<PendingAction>> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let request = request_key("cyb/robot-dispatch/1", request)?;
        let Some(head) = graph.resolve(&namespace(), &request).map_err(err)? else {
            return Ok(None);
        };
        match read(&graph, head)?.command {
            Command::Dispatch { action, .. } => Ok(Some(action)),
            _ => Err("request names a configuration change".into()),
        }
    }
    /// Accept a host-observed terminal result once. Revocation cannot erase an effect
    /// that already happened. An unresolved attempt remains explicitly unknown.
    pub fn complete(&self, attempt: Particle, outcome: Outcome) -> Result<Head> {
        let size = match &outcome {
            Outcome::Success(bytes) => bytes.len(),
            Outcome::Failure(text) => text.len(),
        };
        if size > 1024 * 1024 {
            return Err("action result limit".into());
        }
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let claim = graph
            .resolve(&namespace(), &request_key("cyb/robot-dispatch/1", attempt)?)
            .map_err(err)?
            .ok_or("missing dispatch attempt")?;
        if !matches!(read(&graph, claim)?.command, Command::Dispatch { action: a, .. } if a.request == attempt)
        {
            return Err("wrong dispatch attempt".into());
        }
        let request = request_key("cyb/robot-outcome/1", attempt)?;
        let command = Command::Outcome { attempt, outcome };
        if let Some(head) = graph.resolve(&namespace(), &request).map_err(err)? {
            return if read(&graph, head)?.command == command {
                Ok(head)
            } else {
                Err("outcome conflict".into())
            };
        }
        let (head, robot) = current(&graph)?;
        publish(&graph, head, robot, request, command, false)
    }
    pub fn outcome(&self, attempt: Particle) -> Result<Option<Outcome>> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let Some(head) = graph
            .resolve(&namespace(), &request_key("cyb/robot-outcome/1", attempt)?)
            .map_err(err)?
        else {
            return Ok(None);
        };
        match read(&graph, head)?.command {
            Command::Outcome {
                attempt: recorded,
                outcome,
            } if recorded == attempt => Ok(Some(outcome)),
            _ => Err("invalid outcome record".into()),
        }
    }
}
