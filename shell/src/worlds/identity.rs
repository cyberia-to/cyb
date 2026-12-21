//! Selected native attachment, separate from the named robot and durable custody.
mod commands;
use super::SharedGraphSession;
use bevy::prelude::*;
pub use commands::command;
use cyb_core::robot::{self, BindingState, NetworkRef, Registry, SubjectRef, VaultKey};
use std::sync::Arc;

#[derive(Resource, Clone)]
pub struct RobotRegistry(pub Registry);
#[derive(Resource,Clone)]
pub struct RobotHost(pub robot::host::Host);

/// A captured selection for future work. Cloning preserves its revision/network;
/// live rights are still checked before execution. Watch-only has no key handle.
#[derive(Resource, Clone)]
pub struct Identity {
    pub neuron: [u8; 32],
    pub address: String,
    pub pubkey: Option<[u8; 33]>,
    pub attachment: [u8; 32],
    pub revision: u64,
    pub network: NetworkRef,
    registry: Registry,
    directory: std::path::PathBuf,
    key: Option<Arc<VaultKey>>,
}
impl Identity {
    pub(crate) fn task_reader(&self) -> Result<robot::tasks::TaskReader,String> {
        let NetworkRef::Native(network)=self.network else{return Err("native task network required".into());};
        robot::tasks::TaskReader::new(self.registry.database(),self.neuron,network)
    }
    pub(crate) fn task_agent(&self,host:&robot::host::Host)->Result<robot::TaskAgent,String>{
        host.task_agent(&self.registry,self.attachment,self.revision,robot::TaskOptions{
            boot:robot::host::nonce()?,slots:4,instruction_budget:10_000_000,
        })
    }
    pub fn short(&self) -> String {
        if self.address.len() <= 14 {
            return self.address.clone();
        }
        format!(
            "{}...{}",
            &self.address[..8],
            &self.address[self.address.len() - 4..]
        )
    }
    pub fn hex(&self) -> String {
        hex(&self.neuron)
    }
    pub fn pubkey_hex(&self) -> String {
        self.pubkey.map(|p| hex(&p)).unwrap_or_default()
    }
    pub fn can_control(&self) -> bool {
        self.key.is_some()
    }
    /// Pin a trusted local host request to this captured binding. Admission is
    /// durable; the current grant is checked again at physical worker launch.
    pub(crate) fn admit_host(&self, kind: &str, payload: Vec<u8>) -> Result<robot::PendingAction,String> {
        if self.key.is_none() { return Err("selected attachment has no control custody".into()); }
        let action = self.registry.admit(nonce()?, self.attachment, kind, payload)?;
        if action.context.binding_revision != self.revision {
            return Err("captured binding revision is stale".into());
        }
        Ok(action)
    }
    pub(crate) fn launch_host<T>(&self, action: &robot::PendingAction, start: impl FnOnce() -> T) -> Result<T,String> {
        let key = self.key.as_ref().ok_or("selected attachment has no control custody")?;
        if action.attachment != self.attachment || action.context.binding_revision != self.revision {
            return Err("host request differs from captured attachment".into());
        }
        self.registry.dispatch(action, key, |_,_| start())
    }
    pub(crate) fn complete_host(&self, request: [u8;32], result: Vec<u8>) -> Result<(),String> {
        self.registry.complete(request,robot::Outcome::Success(result)).map(|_|())
    }
    pub(crate) fn with_private<T>(&self,operation:&str,run:impl FnOnce(&cyb_core::private_vault::PrivateVault)->Result<T,String>)->Result<T,String> {
        let key=self.key.as_ref().ok_or("selected attachment has no control custody")?;
        let request=nonce()?;
        self.registry.private_access(request,self.attachment,self.revision,key,operation,|vault| {
            // Missing target after retirement is a hard error for the old owner.
            let legacy_home=&self.directory;
            if legacy_home.join("vault.enc").try_exists().map_err(|e|e.to_string())? {
                let legacy=robot::custody::load(&legacy_home.join("mnemonic"))
                    .map_err(|_|"legacy vault ownership is unresolved; retain and recover its mnemonic")?;
                if legacy.handle.subject()==self.neuron {vault.import_legacy(&legacy_home.join("vault.enc"))?;}
            }
            run(vault)
        })
    }
    pub(crate) fn private_entries(&self,operation:&str)->Result<Vec<cyb_core::private_vault::Entry>,String> {
        self.with_private_entries(operation,Ok)
    }
    pub(crate) fn with_private_entries<T>(&self,operation:&str,run:impl FnOnce(Vec<cyb_core::private_vault::Entry>)->Result<T,String>)->Result<T,String> {
        let key=self.key.as_ref().ok_or("selected attachment has no control custody")?;
        self.with_private(operation,|vault| {
            let mut entries=vault.load()?.entries;
            let seed=robot::custody::mnemonic(std::path::Path::new(key.locator()),self.neuron)?;
            entries.insert(0,cyb_core::private_vault::Entry{name:"identity".into(),kind:"seed".into(),value:seed.to_string(),created:0});
            run(entries)
        })
    }
    pub fn prepare_pay(
        &self,
        shared: &SharedGraphSession,
        to: [u8; 32],
        amount: u64,
    ) -> Result<[u8; 32], String> {
        let key = self
            .key
            .as_ref()
            .ok_or("selected attachment has no custody")?;
        let request = nonce()?;
        let mut session = shared
            .session
            .lock()
            .map_err(|_| "graph session poisoned")?;
        self.registry.pay_signal(
            &mut session,
            key,
            self.attachment,
            self.revision,
            request,
            to,
            amount,
        )?;
        shared.bump();
        Ok(request)
    }
    pub fn deliver_native(
        &self,
        request: [u8; 32],
        network: [u8; 32],
        transport: &mut impl cyb_core::robot::remote::Transport,
    ) -> Result<cyb_core::robot::remote::Accepted, String> {
        self.registry
            .deliver_native(request, self.key.as_deref(), network, transport)
    }
    pub fn cast_weighted(
        &self,
        session: &mut cyb_core::GraphSession,
        neuron: [u8; 32],
        links: impl IntoIterator<Item = ([u8; 32], [u8; 32], u64)>,
    ) -> Result<[u8; 32], cyb_core::graph_session::SessionError> {
        let act = || -> Result<_, String> {
            if neuron != self.neuron {
                return Err("author differs from captured selection".into());
            }
            let key = self
                .key
                .as_ref()
                .ok_or("selected attachment is watch-only or its key is unavailable")?;
            self.registry.cast_signal(
                session,
                key,
                self.attachment,
                self.revision,
                nonce()?,
                links,
            )
        };
        act().map_err(cyb_core::graph_session::SessionError::Malformed)
    }
}
/// The content adapter exposes only the selected, authorized signal path.
pub struct SelectedSession<'a> {
    pub session: &'a mut cyb_core::GraphSession,
    pub identity: &'a Identity,
}
impl SelectedSession<'_> {
    pub fn cast(
        &mut self,
        neuron: [u8; 32],
        links: impl IntoIterator<Item = ([u8; 32], [u8; 32])>,
    ) -> Result<[u8; 32], cyb_core::graph_session::SessionError> {
        self.cast_weighted(neuron, links.into_iter().map(|(a, b)| (a, b, 1)))
    }
    pub fn cast_weighted(
        &mut self,
        neuron: [u8; 32],
        links: impl IntoIterator<Item = ([u8; 32], [u8; 32], u64)>,
    ) -> Result<[u8; 32], cyb_core::graph_session::SessionError> {
        self.identity.cast_weighted(self.session, neuron, links)
    }
}
pub fn nonce() -> Result<[u8; 32], String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn home() -> Result<std::path::PathBuf, String> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or("HOME is missing".into())
}
fn device() -> String {
    std::env::var("CYB_DEVICE").unwrap_or_else(|_| "local-device".into())
}
fn policy() -> [u8; 32] {
    *hemera::hash(b"cyb/local-ui-grant/1").as_bytes()
}

pub fn install(app: &mut App, shared: &SharedGraphSession) -> Result<(), String> {
    let db = shared
        .session
        .lock()
        .map_err(|_| "graph session poisoned")?
        .database();
    let registry = Registry::from_database(db)?;
    let home = home()?;
    let host = robot::host::Host::new(home.clone(), home.join("cyb"), device())?;
    let report = host.initialize(&registry)?;
    app.insert_resource(RobotHost(host));
    app.insert_resource(RobotRegistry(registry));
    refresh(app.world_mut())?;
    if !report.warnings.is_empty() {
        app.world_mut()
            .resource_mut::<super::Notice>()
            .show(report.warnings.join("; "));
    }
    Ok(())
}

pub fn refresh(world: &mut World) -> Result<(), String> {
    if let Some(money) = world.get_resource::<super::sigma::chain::ChainMoney>() {
        money.select(None);
    }
    let registry = world.resource::<RobotRegistry>().0.clone();
    let robot = registry.robot()?;
    let selected = robot.selected().cloned();
    super::vault::invalidate(world);
    world.remove_resource::<Identity>();
    let Some(a) = selected else {
        world
            .resource_mut::<super::Notice>()
            .show("select a neuron; `neuron` lists attachments");
        return Ok(());
    };
    let Some(neuron) = a.binding.subject.native() else {
        return Ok(());
    };
    let mut public = a
        .proof
        .as_ref()
        .and_then(|p| p.get(5..38))
        .and_then(|p| p.try_into().ok());
    let key = if a.binding.state == BindingState::Attached {
        a.key_ref.as_ref().and_then(
            |path| match robot::custody::load(std::path::Path::new(path)) {
                Ok(key) if key.handle.subject() == neuron => {
                    public = Some(key.public);
                    Some(key.handle)
                }
                Ok(_) => {
                    world
                        .resource_mut::<super::Notice>()
                        .show("key does not match selected neuron");
                    None
                }
                Err(e) => {
                    world
                        .resource_mut::<super::Notice>()
                        .show(format!("key unavailable: {e}"));
                    None
                }
            },
        )
    } else {
        None
    };
    let address = public
        .and_then(|p| mudra::cosmos::address(&p, "pussy").ok())
        .unwrap_or_else(|| hex(&neuron));
    let directory=world.get_resource::<RobotHost>().map(|host|host.0.directory.clone())
        .or_else(||a.key_ref.as_ref().and_then(|path|std::path::Path::new(path).parent().map(std::path::Path::to_path_buf)))
        .unwrap_or_else(||std::path::PathBuf::from("."));
    let identity = Identity {
        neuron,
        address,
        pubkey: public,
        attachment: a.id,
        revision: a.binding.revision,
        network: a.binding.network,
        registry,
        directory,
        key,
    };
    if let Some(money) = world.get_resource::<super::sigma::chain::ChainMoney>() {
        money.select(Some(&identity));
    }
    world.insert_resource(identity);
    Ok(())
}

/// Command consumers can report absence without inventing a zero-key identity.
pub fn require(world: &mut World) -> Option<Identity> {
    if let Some(who) = world.get_resource::<Identity>() {
        return Some(who.clone());
    }
    world
        .resource_mut::<super::Notice>()
        .show("select a native neuron for this action");
    None
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("neuron", &self.hex())
            .field("network", &self.network)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_selection_is_optional_and_queued_authorship_cannot_follow_the_ui() {
        let dir = tempfile::tempdir().unwrap();
        let key_a = dir.path().join("a");
        let key_b = dir.path().join("b");
        robot::custody::create(&key_a).unwrap();
        robot::custody::create(&key_b).unwrap();
        let session = cyb_core::GraphSession::ephemeral();
        let registry = Registry::from_database(session.database()).unwrap();
        let mut world = World::new();
        world.insert_resource(super::super::Notice::default());
        world.insert_resource(super::super::ComInbox::default());
        world.insert_resource(SharedGraphSession {
            session: Arc::new(std::sync::Mutex::new(session)),
            version: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        });
        world.insert_resource(RobotRegistry(registry.clone()));
        refresh(&mut world).unwrap();
        assert!(!world.contains_resource::<Identity>());
        assert!(command(
            &mut world,
            &format!("neuron attach {} {}", key_a.display(), hex(&[1; 32]))
        ));
        let pending = world.resource::<Identity>().clone();
        assert!(command(
            &mut world,
            &format!("neuron attach {} {}", key_b.display(), hex(&[2; 32]))
        ));
        assert_ne!(world.resource::<Identity>().neuron, pending.neuron);
        let shared = world.resource::<SharedGraphSession>().clone();
        let hash =
            super::super::content::cast(&shared, &pending, ["question", "answer"], |graph| {
                graph.cast(
                    pending.neuron,
                    [(
                        super::super::content::particle_of("question"),
                        super::super::content::particle_of("answer"),
                    )],
                )
            })
            .unwrap();
        let graph = shared.session.lock().unwrap();
        let signal = graph.graph().chains[&pending.neuron]
            .entries
            .values()
            .next()
            .unwrap();
        assert_eq!(signal.hash(), hash);
        assert_eq!(signal.network, [1; 32]);
        assert!(
            graph
                .text_archive()
                .load()
                .unwrap()
                .values()
                .any(|v| v.text == "answer")
        );
        drop(graph);
        assert!(command(
            &mut world,
            &format!("neuron revoke {}", hex(&pending.attachment))
        ));
        assert!(
            pending
                .cast_weighted(
                    &mut shared.session.lock().unwrap(),
                    pending.neuron,
                    [([4; 32], [5; 32], 1)]
                )
                .is_err()
        );
        assert!(command(
            &mut world,
            "neuron watch-foreign cosmos bostrom1unaltered bostrom"
        ));
        assert!(!world.contains_resource::<Identity>());
        assert_eq!(
            registry
                .robot()
                .unwrap()
                .selected()
                .unwrap()
                .binding
                .subject,
            SubjectRef::Foreign {
                domain: "cosmos".into(),
                address: b"bostrom1unaltered".to_vec()
            }
        );
    }
}
