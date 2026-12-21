//! Common GUI/headless configuration adapter. No automatic key creation.
use super::*;
use remote::{hex, parse_id as parse_hash};
use std::path::{Path, PathBuf};
/// Content addressing for host observations, using the unchanged stack hash.
pub fn text_id(bytes: &[u8]) -> Particle {
    hash(bytes)
}
#[derive(Clone)]
pub struct Host {
    pub home: PathBuf,
    pub directory: PathBuf,
    pub device: String,
    pub policy: Particle,
}
#[derive(Default)]
pub struct InitReport {
    pub warnings: Vec<String>,
}
pub fn nonce() -> Result<Particle> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(err)?;
    Ok(bytes)
}
pub fn lookup(registry: &Registry, text: &str) -> Result<Particle> {
    let robot = registry.robot()?;
    if text == "selected" {
        return robot.selected.ok_or("no selected attachment".into());
    }
    if text.len() < 8 || text.len() > 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("use an unambiguous attachment hex prefix of 8..64 characters".into());
    }
    let prefix = text.to_ascii_lowercase();
    let matches: Vec<_> = robot
        .attachments
        .iter()
        .filter(|a| hex(&a.id).starts_with(&prefix))
        .collect();
    match matches.as_slice() {
        [a] => Ok(a.id),
        _ => Err("missing or ambiguous attachment prefix".into()),
    }
}
impl Host {
    pub fn new(home: PathBuf, directory: PathBuf, device: String) -> Result<Self> {
        label(&device)?;
        Ok(Self {
            home,
            directory,
            device,
            policy: hash(b"cyb/local-ui-grant/1"),
        })
    }
    fn path(&self, text: &str) -> PathBuf {
        match text.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => text.into(),
        }
    }
    pub fn initialize(&self, registry: &Registry) -> Result<InitReport> {
        registry.import_name(&self.directory.join("name"))?;
        registry.import_relay_marks(&self.directory.join("relayed"))?;
        registry.import_sync_marks(&self.directory.join("synced"))?;
        let mut report = InitReport::default();
        let path = self.directory.join("mnemonic");
        if path.try_exists().map_err(err)? {
            match custody::load(&path) {
                Ok(key) => {
                    let subject = SubjectRef::Native(key.handle.subject());
                    let network = NetworkRef::Native(private_network(key.handle.subject()));
                    let id = binding_id(&subject, &network)?;
                    let before = registry.robot()?;
                    if before.attachment(id).is_none() {
                        let request =
                            hash(&[b"cyb/legacy-identity-import/1".as_slice(), &id].concat());
                        registry.attach(
                            request,
                            network,
                            self.policy,
                            &key.handle,
                            vec![self.device.clone()],
                            None,
                        )?;
                        if before.attachments.is_empty() {
                            registry.select(
                                hash(&[b"cyb/legacy-identity-select/1".as_slice(), &id].concat()),
                                Some(id),
                            )?;
                        }
                    }
                    // Legacy vault ownership follows the original mnemonic,
                    // independently of the currently selected network binding.
                    let migrated = crate::private_vault::PrivateVault::open(
                        registry.database(),
                        key.handle.subject(),
                        Path::new(key.handle.locator()),
                    )
                    .and_then(|vault| vault.import_legacy(&self.directory.join("vault.enc")));
                    if let Err(e) = migrated {
                        report
                            .warnings
                            .push(format!("legacy private vault retained: {e}"));
                    }
                }
                Err(e) => report
                    .warnings
                    .push(format!("legacy custody retained, import unavailable: {e}")),
            }
        }
        Ok(report)
    }
    /// Headless private access uses the same selected binding and legacy owner
    /// rules as the GUI. The callback receives no signing key or plaintext seed.
    pub fn private<T>(
        &self,
        registry: &Registry,
        operation: &str,
        run: impl FnOnce(&crate::private_vault::PrivateVault) -> Result<T>,
    ) -> Result<T> {
        let robot = registry.robot()?;
        let a = robot
            .selected()
            .ok_or("select a controlled native attachment")?;
        let key = custody::load(Path::new(
            a.key_ref
                .as_ref()
                .ok_or("selected attachment has no custody")?,
        ))?;
        registry.private_access(
            nonce()?,
            a.id,
            a.binding.revision,
            &key.handle,
            operation,
            |vault| {
                if self.directory.join("vault.enc").try_exists().map_err(err)? {
                    let legacy = custody::load(&self.directory.join("mnemonic"))
                        .map_err(|_| "legacy vault ownership is unresolved")?;
                    if legacy.handle.subject() == key.handle.subject() {
                        vault.import_legacy(&self.directory.join("vault.enc"))?;
                    }
                }
                run(vault)
            },
        )
    }
    pub fn execute(&self, registry: &Registry, words: &[&str]) -> Result<String> {
        let usage = "neuron [list | create NAME [NETWORK_HEX] | attach KEY_FILE [NETWORK_HEX] | watch SUBJECT_HEX NETWORK_HEX | watch-foreign DOMAIN ADDRESS NETWORK | use ID | suspend/resume/revoke/detach ID | devices ID DEVICE,... | name NAME | actions [AFTER] | result REQUEST_HEX | private-status]";
        match words {
            ["private-status"] => self.private(registry,"view",|vault|{
                let snapshot=vault.load()?;
                serde_json::to_string(&serde_json::json!({"entries":snapshot.entries.len(),"revision":snapshot.head.map(|h|h.index),"encrypted_head":snapshot.head.map(|h|hex(&h.commit))})).map_err(err)
            }),
            ["actions", tail @ ..] if tail.len() <= 1 => {
                let after=tail.first().map(|s|s.parse::<u64>().map_err(err)).transpose()?;
                let (next,actions)=registry.actions(after)?;
                let rows:Vec<_>=actions.iter().map(|a|serde_json::json!({"request":hex(&a.request),"kind":a.kind,"context":a.context})).collect();
                serde_json::to_string_pretty(&serde_json::json!({"after":after,"next":next,"actions":rows})).map_err(err)
            }
            ["result", request] => {
                let request=parse_hash(request)?;
                let action=registry.admitted(request)?.ok_or("unknown request")?;
                let attempted=registry.attempt(request)?.is_some();
                let outcome=registry.outcome(request)?;
                let state=if outcome.is_some(){"completed"}else if attempted{"unknown"}else{"admitted"};
                serde_json::to_string_pretty(&serde_json::json!({"request":hex(&request),"action":action,"state":state,"outcome":outcome})).map_err(err)
            }
            ["name", name] => {
                registry.rename(nonce()?, name)?;
                Ok(format!("robot name: {name}"))
            }
            [] | ["list"] => {
                let robot = registry.robot()?;
                let mut lines = vec![format!(
                    "{} — {} attachments",
                    robot.name,
                    robot.attachments.len()
                )];
                for a in robot.attachments {
                    lines.push(format!(
                        "{} {} {:?} {:?} {:?} network={:?} devices={}",
                        if robot.selected == Some(a.id) {
                            "*"
                        } else {
                            " "
                        },
                        hex(&a.id),
                        a.binding.access,
                        a.binding.state,
                        a.binding.subject,
                        a.binding.network,
                        a.devices.join(",")
                    ));
                }
                lines.push(usage.into());
                Ok(lines.join("\n"))
            }
            [verb, value, rest @ ..]
                if (*verb == "create" || *verb == "attach") && rest.len() <= 1 =>
            {
                let network_id = rest.first().map(|n| parse_hash(n)).transpose()?;
                let key = if *verb == "create" {
                    if value.is_empty()
                        || value.len() > 64
                        || !value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                    {
                        return Err("key name uses ASCII letters, digits, - or _ (1..64)".into());
                    }
                    super::custody::create(
                        &self
                            .directory
                            .join("keys")
                            .join(format!("{value}.mnemonic")),
                    )?
                } else {
                    super::custody::load(&self.path(value))?
                };
                let network = NetworkRef::Native(
                    network_id.unwrap_or_else(|| super::private_network(key.handle.subject())),
                );
                let id = super::binding_id(&SubjectRef::Native(key.handle.subject()), &network)?;
                let old = registry.robot()?.attachment(id).map(|a| a.binding.revision);
                registry.attach(
                    nonce()?,
                    network,
                    self.policy,
                    &key.handle,
                    vec![self.device.clone()],
                    old,
                )?;
                registry.select(nonce()?, Some(id))?;
                Ok(format!(
                    "selected attachment {} for neuron {}",
                    hex(&id),
                    hex(&key.handle.subject())
                ))
            }
            ["watch", subject, network] => {
                let (subject, network) = (
                    SubjectRef::Native(parse_hash(subject)?),
                    NetworkRef::Native(parse_hash(network)?),
                );
                let id = super::binding_id(&subject, &network)?;
                let old = registry.robot()?.attachment(id).map(|a| a.binding.revision);
                registry.observe(nonce()?, subject, network, vec![self.device.clone()], old)?;
                registry.select(nonce()?, Some(id))?;
                Ok(format!("watching {}", hex(&id)))
            }
            ["watch-foreign", domain, address, network] => {
                let subject = SubjectRef::Foreign {
                    domain: (*domain).into(),
                    address: address.as_bytes().to_vec(),
                };
                let network = NetworkRef::Foreign {
                    domain: (*domain).into(),
                    network: network.as_bytes().to_vec(),
                };
                let id = super::binding_id(&subject, &network)?;
                let old = registry.robot()?.attachment(id).map(|a| a.binding.revision);
                registry.observe(nonce()?, subject, network, vec![self.device.clone()], old)?;
                registry.select(nonce()?, Some(id))?;
                Ok(format!("watching foreign attachment {}", hex(&id)))
            }
            ["use", id] => {
                let id = lookup(registry, id)?;
                registry.select(nonce()?, Some(id))?;
                Ok(format!("selected {}", hex(&id)))
            }
            [verb, id] if ["suspend", "resume", "revoke", "detach"].contains(verb) => {
                let id = lookup(registry, id)?;
                let robot = registry.robot()?;
                let a = robot.attachment(id).ok_or("missing attachment")?;
                let state = match *verb {
                    "suspend" => BindingState::Suspended,
                    "resume" => BindingState::Attached,
                    "revoke" => BindingState::Revoked,
                    _ => BindingState::Detached,
                };
                registry.set_state(nonce()?, id, a.binding.revision, state)?;
                Ok(format!("{} {state:?}", hex(&id)))
            }
            ["devices", id, labels] => {
                let id = lookup(registry, id)?;
                let robot = registry.robot()?;
                let a = robot.attachment(id).ok_or("missing attachment")?;
                let mut devices: Vec<_> = labels.split(',').map(str::to_owned).collect();
                devices.sort();
                devices.dedup();
                if a.binding.access == Access::Observe {
                    registry.observe(
                        nonce()?,
                        a.binding.subject.clone(),
                        a.binding.network.clone(),
                        devices,
                        Some(a.binding.revision),
                    )?;
                    return Ok(format!("updated observed devices for {}", hex(&id)));
                }
                let key = super::custody::load(Path::new(
                    a.key_ref
                        .as_deref()
                        .ok_or("controlled attachment required")?,
                ))?;
                registry.attach(
                    nonce()?,
                    a.binding.network.clone(),
                    a.binding.policy,
                    &key.handle,
                    devices,
                    Some(a.binding.revision),
                )?;
                Ok(format!("updated devices for {}", hex(&id)))
            }
            _ => Err(usage.into()),
        }
    }
}
