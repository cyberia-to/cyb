//! Local encrypted subject data. Callers gate access with the current binding;
//! possession of a URI, action receipt or public subject is never custody.
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit},
};
use cybergraph::{
    application::{ApplicationGraph, Database, Head, Proposal},
    content::{Codec, Content},
    legacy_file::LegacyFile,
};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};
type Result<T> = std::result::Result<T, String>;
const MAGIC: &[u8] = b"CYBVLT1\n";
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;
#[derive(Clone, PartialEq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub kind: String,
    pub value: String,
    pub created: u64,
}
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrivateEntry([redacted])")
    }
}
pub struct Snapshot {
    pub head: Option<Head>,
    pub entries: Vec<Entry>,
}
pub struct PrivateVault {
    graph: ApplicationGraph,
    namespace: [u8; 32],
    key: Zeroizing<[u8; 32]>,
    subject: [u8; 32],
    database: Database,
}
fn hash(bytes: &[u8]) -> [u8; 32] {
    crate::robot::host::text_id(bytes)
}
fn err(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
impl PrivateVault {
    /// Local mnemonic profile only. Grant enforcement belongs to the host's
    /// Registry dispatch immediately around this operation, not to this codec.
    pub fn open(database: Database, subject: [u8; 32], locator: &Path) -> Result<Self> {
        let key = crate::robot::custody::vault_material(locator, subject)?;
        Ok(Self {
            graph: ApplicationGraph::from_database(database.clone()),
            namespace: hash(&[b"cyb/private-vault/1".as_slice(), &subject].concat()),
            key,
            subject,
            database,
        })
    }
    /// Separate encrypted head for native wallet notes. Plaintext ownership is
    /// additionally validated by the wallet codec; this grants no authority.
    pub(crate) fn wallet(&self, subject: [u8; 32], network: [u8; 32]) -> Result<Self> {
        if subject != self.subject {
            return Err("private wallet subject mismatch".into());
        }
        Ok(Self {
            graph: ApplicationGraph::from_database(self.database.clone()),
            namespace: hash(&[b"cyb/private-wallet/1".as_slice(), &subject, &network].concat()),
            key: self.key.clone(),
            subject,
            database: self.database.clone(),
        })
    }
    pub(crate) fn database(&self) -> Database {
        self.database.clone()
    }
    fn bytes(&self, head: Head) -> Result<Vec<u8>> {
        let content = self
            .graph
            .get(&head.commit)
            .map_err(err)?
            .ok_or("missing vault ciphertext")?;
        if content.codec() != Codec::Blob || content.bytes().len() > MAX_BYTES {
            return Err("invalid vault ciphertext record".into());
        }
        Ok(content.bytes().to_vec())
    }
    pub fn load(&self) -> Result<Snapshot> {
        let head = self.graph.head(&self.namespace).map_err(err)?;
        let entries = match head {
            Some(head) => decode(&self.key, &self.bytes(head)?)?,
            None => Vec::new(),
        };
        Ok(Snapshot { head, entries })
    }
    /// Return the original receipt for an exact retry, even if newer revisions
    /// exist. Reusing that older snapshot for a new mutation still fails CAS.
    pub fn save(&self, request: [u8; 32], snapshot: &Snapshot) -> Result<Head> {
        validate(&snapshot.entries)?;
        if let Some(head) = self.graph.resolve(&self.namespace, &request).map_err(err)? {
            if decode(&self.key, &self.bytes(head)?)? == snapshot.entries {
                return Ok(head);
            }
            return Err("private vault request conflict".into());
        }
        self.publish(
            snapshot.head,
            request,
            encode(&self.key, &snapshot.entries)?,
        )
    }
    fn publish(&self, expected: Option<Head>, request: [u8; 32], bytes: Vec<u8>) -> Result<Head> {
        let content = Content::new(Codec::Blob, bytes).map_err(err)?;
        let head = Head {
            index: match expected {
                None => 0,
                Some(h) => h.index.checked_add(1).ok_or("vault revision exhausted")?,
            },
            commit: content.id(),
        };
        self.graph
            .commit(
                &Proposal {
                    namespace: self.namespace,
                    request,
                    expected,
                    head,
                    content: vec![content],
                    required: expected.into_iter().map(|h| h.commit).collect(),
                    claims: vec![],
                },
                |_| Ok(()),
            )
            .map_err(err)
    }
    /// The caller supplies the legacy owner's key. Wrong ownership, damaged
    /// ciphertext and an unrelated existing target fail before retiring source.
    pub fn import_legacy(&self, path: &Path) -> Result<Option<Head>> {
        let Some(mut source) =
            LegacyFile::load(path, "cyb/private-vault-v1/1", MAX_BYTES).map_err(err)?
        else {
            return Ok(None);
        };
        decode(&self.key, source.bytes())?;
        let request = hash(
            &[
                b"cyb/private-vault-import/1".as_slice(),
                &hash(source.bytes()),
            ]
            .concat(),
        );
        let prior = self.graph.resolve(&self.namespace, &request).map_err(err)?;
        let head = if let Some(head) = prior {
            if self.bytes(head)? != source.bytes() {
                return Err("vault import receipt differs from source".into());
            }
            head
        } else {
            if source.is_retired() {
                return Err("retired vault requires its original target database".into());
            }
            self.publish(None, request, source.bytes().to_vec())?
        };
        source.retire().map_err(err)?;
        Ok(Some(head))
    }
}
fn validate(entries: &[Entry]) -> Result<()> {
    if entries.len() > MAX_ENTRIES {
        return Err("vault entry limit".into());
    }
    let mut names = std::collections::BTreeSet::new();
    let mut bytes = 0usize;
    for entry in entries {
        if entry.name.is_empty()
            || entry.name.len() > 128
            || entry.kind.is_empty()
            || entry.kind.len() > 128
            || entry.value.len() > 64 * 1024
            || entry.name.chars().any(char::is_control)
            || entry.kind.chars().any(char::is_control)
            || !names.insert(entry.name.as_str())
        {
            return Err("invalid, duplicate or oversized vault entry".into());
        }
        bytes = bytes
            .checked_add(entry.name.len() + entry.kind.len() + entry.value.len())
            .ok_or("vault size overflow")?;
        if bytes > MAX_BYTES {
            return Err("vault size limit".into());
        }
    }
    Ok(())
}
struct Plain(Zeroizing<Vec<u8>>);
impl Write for Plain {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_BYTES - 64 {
            return Err(std::io::Error::other("vault plaintext limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode(key: &[u8; 32], entries: &[Entry]) -> Result<Vec<u8>> {
    validate(entries)?;
    let mut plain = Plain(Zeroizing::new(Vec::new()));
    serde_json::to_writer(&mut plain, entries)
        .map_err(|_| "vault plaintext exceeds encoding limits")?;
    let mut nonce = [0; 24];
    getrandom::getrandom(&mut nonce).map_err(|_| "vault entropy unavailable")?;
    let ciphertext = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&nonce), plain.0.as_slice())
        .map_err(|_| "vault encryption failed")?;
    Ok([MAGIC, &nonce, &ciphertext].concat())
}
fn decode(key: &[u8; 32], bytes: &[u8]) -> Result<Vec<Entry>> {
    if bytes.len() > MAX_BYTES {
        return Err("vault ciphertext limit".into());
    }
    let rest = bytes.strip_prefix(MAGIC).ok_or("not a CYBVLT1 vault")?;
    if rest.len() < 24 + 16 {
        return Err("truncated vault ciphertext".into());
    }
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new(key.into())
            .decrypt(XNonce::from_slice(&rest[..24]), &rest[24..])
            .map_err(|_| "vault wrong key or damaged ciphertext")?,
    );
    let entries: Vec<Entry> =
        serde_json::from_slice(&plain).map_err(|_| "vault plaintext malformed")?;
    validate(&entries)?;
    Ok(entries)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GraphSession, robot::custody};
    fn entry() -> Entry {
        Entry {
            name: "secret".into(),
            kind: "password".into(),
            value: "private-canary".into(),
            created: 1,
        }
    }
    #[test]
    fn historical_mnemonic_derivation_and_v1_cipher_bytes_still_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mnemonic");
        std::fs::write(&path,b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about").unwrap();
        let subject = custody::load(&path).unwrap().handle.subject();
        let session = GraphSession::ephemeral();
        let vault = PrivateVault::open(session.database(), subject, &path).unwrap();
        assert_eq!(
            crate::robot::remote::hex(&vault.key),
            "ace064a3fcfc917b47b2fe31095fd43fd4bdcb8930f0987cd0f7a0f3319cdd02"
        );
        // Original writer's ordered JSON and fixed fixture nonce, independent
        // from the new encode path. This preserves the published CYBVLT1 codec.
        let plain = br#"[{"created":1,"kind":"password","name":"gh","value":"hunter2"}]"#;
        let nonce = [9u8; 24];
        let cipher = XChaCha20Poly1305::new((&*vault.key).into());
        let ciphertext = cipher
            .encrypt(XNonce::from_slice(&nonce), plain.as_slice())
            .unwrap();
        let bytes = [MAGIC, &nonce, &ciphertext].concat();
        assert_eq!(decode(&vault.key, &bytes).unwrap()[0].value, "hunter2");
        assert!(decode(&[2; 32], &bytes).is_err());
        let legacy = dir.path().join("vault.enc");
        std::fs::write(&legacy, &bytes).unwrap();
        vault.import_legacy(&legacy).unwrap();
        assert_eq!(std::fs::read(legacy.join("source")).unwrap(), bytes);
    }
    #[test]
    fn legacy_ciphertext_is_retained_and_cas_conflicts_cannot_erase_private_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mnemonic");
        let key = custody::create(&path).unwrap();
        let subject = key.handle.subject();
        let session = GraphSession::ephemeral();
        let vault = PrivateVault::open(session.database(), subject, &path).unwrap();
        let legacy = dir.path().join("vault.enc");
        let bytes = encode(&vault.key, &[entry()]).unwrap();
        std::fs::write(&legacy, &bytes).unwrap();
        let first = vault.import_legacy(&legacy).unwrap().unwrap();
        assert!(legacy.is_dir());
        assert_eq!(std::fs::read(legacy.join("source")).unwrap(), bytes);
        assert_eq!(vault.bytes(first).unwrap(), bytes);
        assert_eq!(vault.import_legacy(&legacy).unwrap(), Some(first));
        let mut changed = vault.load().unwrap();
        changed.entries[0].value = "changed".into();
        let updated = vault.save([1; 32], &changed).unwrap();
        assert_ne!(updated, first);
        assert_eq!(vault.save([1; 32], &changed).unwrap(), updated);
        changed.entries[0].value = "stale overwrite".into();
        assert!(vault.save([2; 32], &changed).is_err());
        assert!(vault.save([1; 32], &changed).is_err());
        let reopened = PrivateVault::open(session.database(), subject, &path).unwrap();
        assert_eq!(reopened.load().unwrap().entries[0].value, "changed");
        assert_eq!(reopened.import_legacy(&legacy).unwrap(), Some(first));
        assert!(session.is_empty());
        assert!(
            !vault
                .bytes(updated)
                .unwrap()
                .windows(7)
                .any(|b| b == b"changed")
        );
        let empty =
            PrivateVault::open(GraphSession::ephemeral().database(), subject, &path).unwrap();
        assert!(empty.import_legacy(&legacy).is_err());
    }
    #[test]
    fn subject_key_and_content_bounds_are_checked_without_empty_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        let key = custody::create(&path).unwrap();
        let subject = key.handle.subject();
        let session = GraphSession::ephemeral();
        assert!(PrivateVault::open(session.database(), [0; 32], &path).is_err());
        let vault = PrivateVault::open(session.database(), subject, &path).unwrap();
        let mut snapshot = vault.load().unwrap();
        snapshot.entries = vec![entry(), entry()];
        assert!(vault.save([1; 32], &snapshot).is_err());
        snapshot.entries = vec![entry()];
        snapshot.entries[0].value = "x".repeat(64 * 1024 + 1);
        assert!(vault.save([1; 32], &snapshot).is_err());
        let legacy = dir.path().join("vault.enc");
        std::fs::write(&legacy, b"damaged").unwrap();
        assert!(vault.import_legacy(&legacy).is_err());
        assert_eq!(std::fs::read(&legacy).unwrap(), b"damaged");
        assert!(vault.load().unwrap().head.is_none());
    }
}
