//! Named robot configuration and live attachment grants. No robot signing root.
mod codec;
pub mod custody;
pub mod host;
mod dispatch;
pub mod remote;
mod signal;
mod runtime;
mod agent;
pub use agent::{TaskAgent, TaskOptions};
pub use soma_agent as tasks;
pub use runtime::{RuntimeAuthority,RuntimePolicy};
use codec::*;
use cybergraph::{
    Particle,
    application::{ApplicationGraph, Database, Head, Proposal},
    content::{Codec, Content},
};
pub use neuron_model::identity::{
    Access, ActionContext, Binding, BindingState, NetworkRef, SubjectRef,
};
use neuron_node::SigningVault;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub id: Particle,
    pub binding: Binding,
    pub key_ref: Option<String>,
    pub devices: Vec<String>,
    pub proof: Option<Vec<u8>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Robot {
    pub name: String,
    pub selected: Option<Particle>,
    pub attachments: Vec<Attachment>,
}
impl Default for Robot {
    fn default() -> Self {
        Self {
            name: "robot".into(),
            selected: None,
            attachments: vec![],
        }
    }
}
impl Robot {
    pub fn attachment(&self, id: Particle) -> Option<&Attachment> {
        self.attachments.iter().find(|a| a.id == id)
    }
    pub fn selected(&self) -> Option<&Attachment> {
        self.attachment(self.selected?)
    }
}

struct CoordinatedGraph {
    graph:ApplicationGraph,
    guard:Arc<Mutex<()>>,
}
struct CoordinatedGuard<'a> {
    graph:&'a ApplicationGraph,
    _guard:std::sync::MutexGuard<'a,()>,
}
impl std::ops::Deref for CoordinatedGuard<'_> {
    type Target=ApplicationGraph;
    fn deref(&self)->&Self::Target{self.graph}
}
impl CoordinatedGraph {
    fn lock(&self)->std::result::Result<CoordinatedGuard<'_>,()> {
        let guard=self.guard.lock().map_err(|_|())?;
        Ok(CoordinatedGuard{graph:&self.graph,_guard:guard})
    }
}

/// Clone this handle within one host; programs never receive its Database or keys.
#[derive(Clone)]
pub struct Registry {
    inner: Arc<CoordinatedGraph>,
    database: Database,
}
impl Registry {
    pub fn from_database(database: Database) -> Result<Self> {
        let registry = Self {
            inner: Arc::new(CoordinatedGraph {
                graph:ApplicationGraph::from_database(database.clone()),
                guard:database.coordination_lock(namespace()).map_err(err)?,
            }),
            database,
        };
        registry.robot()?;
        Ok(registry)
    }
    pub fn database(&self) -> Database { self.database.clone() }
    pub fn robot(&self) -> Result<Robot> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        Ok(current(&graph)?.1)
    }
    pub fn rename(&self, request: Particle, name: &str) -> Result<Head> {
        label(name)?;
        self.mutate(request, Command::Rename(name.into()))
    }
    pub fn select(&self, request: Particle, attachment: Option<Particle>) -> Result<Head> {
        self.mutate(request, Command::Select(attachment))
    }
    pub fn observe(
        &self,
        request: Particle,
        subject: SubjectRef,
        network: NetworkRef,
        devices: Vec<String>,
        expected: Option<u64>,
    ) -> Result<Head> {
        let id = binding_id(&subject, &network)?;
        self.mutate(
            request,
            Command::Attach {
                expected,
                attachment: Attachment {
                    id,
                    binding: Binding {
                        subject,
                        network,
                        revision: next_revision(expected)?,
                        access: Access::Observe,
                        state: BindingState::Attached,
                        policy: [0; 32],
                        evidence: None,
                    },
                    key_ref: None,
                    devices,
                    proof: None,
                },
            },
        )
    }
    pub fn attach(
        &self,
        request: Particle,
        network: NetworkRef,
        policy: Particle,
        key: &VaultKey,
        devices: Vec<String>,
        expected: Option<u64>,
    ) -> Result<Head> {
        // Only the implemented native signature profile establishes control.
        if !matches!(network, NetworkRef::Native(_)) {
            return Err("unsupported control network profile".into());
        }
        let subject = SubjectRef::Native(key.vault.subject());
        let mut attachment = Attachment {
            id: binding_id(&subject, &network)?,
            binding: Binding {
                subject,
                network,
                revision: next_revision(expected)?,
                access: Access::Control,
                state: BindingState::Attached,
                policy,
                evidence: None,
            },
            key_ref: Some(key.locator.clone()),
            devices,
            proof: None,
        };
        let proof = key
            .vault
            .sign_statement(key.vault.subject(), control_statement(&attachment)?)
            .map_err(|e| e.to_string())?;
        attachment.binding.evidence = Some(hash(&proof));
        attachment.proof = Some(proof);
        self.mutate(
            request,
            Command::Attach {
                expected,
                attachment,
            },
        )
    }
    pub fn set_state(
        &self,
        request: Particle,
        id: Particle,
        expected: u64,
        state: BindingState,
    ) -> Result<Head> {
        self.mutate(
            request,
            Command::State {
                id,
                expected,
                state,
            },
        )
    }
    fn mutate(&self, request: Particle, command: Command) -> Result<Head> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        if let Some(head) = graph.resolve(&namespace(), &request).map_err(err)? {
            let record = read(&graph, head)?;
            return if record.command == command {
                Ok(head)
            } else {
                Err("robot request conflict".into())
            };
        }
        let (head, mut robot) = current(&graph)?;
        match &command {
            Command::Rename(name) => {
                label(name)?;
                robot.name.clone_from(name);
            }
            Command::Select(id) => {
                if let Some(id) = id {
                    let a = robot.attachment(*id).ok_or("missing attachment")?;
                    if a.binding.state != BindingState::Attached {
                        return Err("attachment is inactive".into());
                    }
                }
                robot.selected = *id;
            }
            Command::Attach {
                expected,
                attachment,
            } => {
                validate_attachment(attachment)?;
                let prior = robot.attachment(attachment.id);
                if prior.map(|a| a.binding.revision) != *expected
                    || attachment.binding.revision != next_revision(*expected)?
                {
                    return Err("attachment revision conflict".into());
                }
                robot.attachments.retain(|a| a.id != attachment.id);
                robot.attachments.push(attachment.clone());
                robot.attachments.sort_by_key(|a| a.id);
            }
            Command::State {
                id,
                expected,
                state,
            } => {
                let a = robot
                    .attachments
                    .iter_mut()
                    .find(|a| a.id == *id)
                    .ok_or("missing attachment")?;
                if a.binding.revision != *expected {
                    return Err("attachment revision conflict".into());
                }
                if matches!(
                    a.binding.state,
                    BindingState::Detached | BindingState::Revoked
                ) && *state == BindingState::Attached
                {
                    return Err("reattachment requires fresh control evidence".into());
                }
                a.binding.revision = next_revision(Some(*expected))?;
                a.binding.state = *state;
                if *state != BindingState::Attached && robot.selected == Some(*id) {
                    robot.selected = None;
                }
            }
            Command::Admit(_) | Command::Dispatch { .. } | Command::Outcome { .. } => {
                return Err("action records require the action API".into());
            }
        }
        publish(&graph, head, robot, request, command, false)
    }
}

/// A host locator plus opaque custody, never a serializable authority token.
pub struct VaultKey {
    locator: String,
    vault: Arc<dyn SigningVault>,
}
impl VaultKey {
    pub fn new(locator: String, vault: Arc<dyn SigningVault>) -> Result<Self> {
        if locator.is_empty() || locator.len() > 2048 || locator.chars().any(char::is_control) {
            return Err("invalid vault locator".into());
        }
        Ok(Self { locator, vault })
    }
    pub fn subject(&self) -> Particle {
        self.vault.subject()
    }
    pub fn locator(&self) -> &str {
        &self.locator
    }
}
pub use codec::binding_id;
pub use dispatch::{Outcome, PendingAction};

/// The existing cybergraph private-network derivation; no new identity algorithm.
pub fn private_network(neuron: Particle) -> Particle {
    cybergraph::api::private_network(&neuron)
}

impl Registry {
    /// Import the old host name once, retaining bytes and retiring its writer path.
    pub fn import_name(&self, path: &std::path::Path) -> Result<()> {
        let source = cybergraph::legacy_file::LegacyFile::load(path, "cyb/robot-name/1", 4096)
            .map_err(err)?;
        let Some(mut source) = source else {
            return if path.exists() {
                Err("unrecognized legacy name directory".into())
            } else {
                Ok(())
            };
        };
        let name = std::str::from_utf8(source.bytes()).map_err(err)?.trim();
        label(name)?;
        let request = hash(
            &serde_json::to_vec(&("cyb/robot-name-import/1", hash(source.bytes()))).map_err(err)?,
        );
        if source.is_retired() {
            let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
            if graph
                .resolve(&namespace(), &request)
                .map_err(err)?
                .is_none()
            {
                return Err("retired robot name requires its original target database".into());
            }
        }
        self.rename(request, name)?;
        source.retire().map_err(err)
    }
}
