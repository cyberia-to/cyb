//! Explicit native mnemonic custody. Existing keys are never replaced on error.
use super::{Result, VaultKey};
use neuron_node::KeyVault;
use std::{
    io::{Read, Write},
    path::Path,
    sync::Arc,
};
#[derive(Clone)]
pub struct NativeKey {
    pub handle: Arc<VaultKey>,
    pub public: [u8; 33],
}
impl NativeKey {
    pub fn address(&self, prefix: &str) -> Result<String> {
        mudra::cosmos::address(&self.public, prefix).map_err(|e| format!("address: {e:?}"))
    }
}
/// Explicit local seed disclosure; callers must authorize it as a private host
/// operation. The returned buffer clears on drop and is never a graph record.
pub fn mnemonic(path: &Path, expected: [u8; 32]) -> Result<zeroize::Zeroizing<String>> {
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("custody is not a regular file".into());
    }
    file.take(4097)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4096 {
        return Err("custody size limit".into());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "invalid custody encoding")?
        .trim();
    let key = mudra::seed::cosmos_key(text, "").map_err(|_| "invalid retained custody")?;
    if mudra::claim::neuron_of(&mudra::cosmos::compressed(key.verifying_key())) != expected {
        return Err("custody differs from selected subject".into());
    }
    Ok(zeroize::Zeroizing::new(text.to_owned()))
}

/// Scoped local vault material. Both ID validation and derivation consume the
/// same bounded read, so replacing a locator cannot substitute another subject.
pub(crate) fn vault_material(
    path: &Path,
    expected: [u8; 32],
) -> Result<zeroize::Zeroizing<[u8; 32]>> {
    use sha2::{Digest, Sha256};
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("custody is not a regular file".into());
    }
    file.take(4097)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4096 {
        return Err("custody size limit".into());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "invalid custody encoding")?
        .trim();
    let key = mudra::seed::cosmos_key(text, "").map_err(|_| "invalid retained custody")?;
    if mudra::claim::neuron_of(&mudra::cosmos::compressed(key.verifying_key())) != expected {
        return Err("vault custody differs from selected subject".into());
    }
    let seed = zeroize::Zeroizing::new(
        mudra::seed::seed(text, "").map_err(|_| "invalid retained custody")?,
    );
    let mut hash = Sha256::new();
    hash.update(b"cyb-vault-v1");
    hash.update(seed.as_slice());
    Ok(zeroize::Zeroizing::new(hash.finalize().into()))
}

pub fn load(path: &Path) -> Result<NativeKey> {
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("key {}: {e}", path.display()))?;
    let mut file = std::fs::File::open(&canonical).map_err(|e| format!("key open: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("key is not a regular file".into());
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    Read::by_ref(&mut file)
        .take(4097)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4096 {
        return Err("mnemonic file too large".into());
    }
    let mnemonic = std::str::from_utf8(&bytes)
        .map_err(|_| "mnemonic is not UTF-8")?
        .trim();
    let key = mudra::seed::cosmos_key(mnemonic, "")
        .map_err(|_| "invalid mnemonic; existing file retained")?;
    let public = mudra::cosmos::compressed(key.verifying_key());
    let locator = canonical
        .to_str()
        .ok_or("key path is not UTF-8")?
        .to_owned();
    let handle = Arc::new(VaultKey::new(locator, Arc::new(KeyVault::new(key)))?);
    Ok(NativeKey { handle, public })
}
/// Caller explicitly requested creation. Exclusive open, owner-only from the start.
pub fn create(path: &Path) -> Result<NativeKey> {
    let mnemonic = zeroize::Zeroizing::new(
        mudra::seed::generate_mnemonic().map_err(|_| "mnemonic generation failed")?,
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    {
        return Err("owner-only mnemonic creation is unsupported on this platform".into());
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("exclusive key creation: {e}"))?;
    file.write_all(mnemonic.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("key persistence: {e}"))?;
    std::fs::File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("key directory persistence: {e}"))?;
    load(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_creation_and_invalid_reads_never_replace_existing_custody() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mnemonic");
        assert!(load(&path).is_err());
        assert!(!path.exists());
        let key = create(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(create(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(load(&path).unwrap().handle.subject(), key.handle.subject());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::write(&path, b"broken key").unwrap();
        assert!(load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken key");
    }
}
