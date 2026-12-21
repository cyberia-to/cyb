//! Deliver complete signed actions to their pinned native network.
use super::networks::{HttpTransport, NetHub};
use cyb_core::robot::{Registry, custody, remote};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
#[derive(Clone, Default)]
pub struct Relay {
    pub sent: Arc<AtomicU64>,
    pub pending: Arc<AtomicU64>,
    pub error: Arc<Mutex<String>>,
}
fn wanted() -> bool {
    let path =
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("cyb/relay");
    match std::fs::read_to_string(path) {
        Ok(s) => s.trim() == "on",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            eprintln!("relay configuration: {e}");
            false
        }
    }
}
impl Relay {
    pub fn start(registry: Registry, hub: NetHub) -> Self {
        let relay = Self::default();
        let worker = relay.clone();
        std::thread::Builder::new()
            .name("body-relay".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(5));
                    if !wanted() {
                        continue;
                    }
                    let result = worker.pass(&registry, &hub);
                    if let Err(e) = result {
                        worker.pending.store(1, Ordering::Relaxed);
                        if let Ok(mut error) = worker.error.lock() {
                            *error = e;
                        }
                    }
                }
            })
            .expect("spawn body-relay");
        relay
    }
    pub fn pass(&self, registry: &Registry, hub: &NetHub) -> Result<(), String> {
        let robot = registry.robot()?;
        let mut failed = 0;
        let mut errors = Vec::new();
        for attachment in robot.attachments {
            let endpoint = match hub.endpoint(&attachment.binding.network) {
                Ok(e) => e,
                Err(_) => continue,
            };
            let key = attachment
                .key_ref
                .as_ref()
                .and_then(|path| custody::load(std::path::Path::new(path)).ok());
            let page = registry.native_page(attachment.id)?;
            let mut advance = None;
            for (position, envelope) in page {
                if let Some(envelope) = envelope {
                    let prior = registry.native_receipt(envelope.action.request)?.is_some();
                    let mut transport = HttpTransport::new(endpoint.clone());
                    match registry.deliver_native(
                        envelope.action.request,
                        key.as_ref().map(|k| k.handle.as_ref()),
                        endpoint.network,
                        &mut transport,
                    ) {
                        Ok(receipt) => {
                            if !prior {
                                self.sent.fetch_add(1, Ordering::Relaxed);
                            }
                            hub.note_native(&endpoint, receipt.height, &remote::hex(&receipt.root));
                        }
                        Err(e) => {
                            failed += 1;
                            errors.push(format!(
                                "{} {}: {e}",
                                endpoint.name,
                                remote::hex(&envelope.action.request)
                            ));
                            break;
                        }
                    }
                }
                advance = Some(position);
            }
            if let Some(position) = advance {
                registry.advance_native_cursor(attachment.id, position)?;
            }
        }
        self.pending.store(failed, Ordering::Relaxed);
        if let Ok(mut error) = self.error.lock() {
            *error = errors.join("; ");
        }
        Ok(())
    }
}
