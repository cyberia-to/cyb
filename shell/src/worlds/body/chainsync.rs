//! Full native endpoint observations, with durable network-scoped source positions.
use super::networks::{HttpTransport, NetHub};
use crate::worlds::SharedGraphSession;
use cyb_core::{
    native_mirror::Mirror,
    robot::{NetworkRef, remote::PROFILE},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
#[derive(Clone, Default)]
pub struct ChainSync {
    pub absorbed: Arc<AtomicU64>,
    pub error: Arc<Mutex<String>>,
}
impl ChainSync {
    pub fn start(shared: SharedGraphSession, hub: NetHub) -> Self {
        let sync = Self::default();
        let worker = sync.clone();
        std::thread::Builder::new()
            .name("body-chainsync".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(7));
                    if let Err(e) = worker.pass(&shared, &hub) {
                        if let Ok(mut error) = worker.error.lock() {
                            *error = e;
                        }
                    }
                }
            })
            .expect("spawn body-chainsync");
        sync
    }
    pub fn pass(&self, shared: &SharedGraphSession, hub: &NetHub) -> Result<(), String> {
        let mut errors = Vec::new();
        let mut visited = std::collections::BTreeSet::new();
        for state in hub.snapshot() {
            let Some(network) = state.network else {
                continue;
            };
            if state.profile.as_deref() != Some(PROFILE) || !visited.insert(network) {
                continue;
            }
            let run = || -> Result<(), String> {
                let endpoint = hub.endpoint(&NetworkRef::Native(network))?;
                let mirror = Mirror::new(network);
                let after = { let session=shared.session.lock().map_err(|_|"graph session poisoned")?; mirror.cursor(&session)? };
                let page = HttpTransport::new(endpoint.clone()).history(after)?;
                if hub.endpoint(&NetworkRef::Native(network))? != endpoint {
                    return Err("network route changed while history was in flight".into());
                }
                let result = {
                    let mut session = shared
                        .session
                        .lock()
                        .map_err(|_| "graph session poisoned")?;
                    mirror.ingest(&mut session, &page)
                };
                // A failed page may have a durable prefix; all graph readers recheck.
                shared.bump();
                let progress = result?;
                self.absorbed
                    .fetch_add(progress.signals as u64, Ordering::Relaxed);
                Ok(())
            };
            if let Err(e) = run() {
                errors.push(format!("{}: {e}", state.name));
            }
        }
        if let Ok(mut error) = self.error.lock() {
            *error = errors.join("; ");
        }
        Ok(())
    }
}
