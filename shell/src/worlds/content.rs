//! Text observations in the session's cybergraph. No ambient file writer.
use super::SharedGraphSession;
use std::collections::HashMap;

pub fn particle_of(text: &str) -> [u8; 32] {
    *hemera::hash(text.as_bytes()).as_bytes()
}

pub fn com_anchor() -> [u8; 32] {
    particle_of("com")
}

/// Persist required text before publishing a signal. Each observation is durable;
/// a failed later cast can leave unlinked content, never a successful dangling link.
/// Request nonces identify observations, not subjects or signing keys.
pub fn cast<'a, T>(
    shared: &SharedGraphSession,
    identity: &super::identity::Identity,
    texts: impl IntoIterator<Item = &'a str>,
    publish: impl FnOnce(
        &mut super::identity::SelectedSession<'_>,
    ) -> Result<T, cyb_core::graph_session::SessionError>,
) -> Result<T, String> {
    let mut session = shared
        .session
        .lock()
        .map_err(|_| "graph session poisoned")?;
    let archive = session.text_archive();
    archive
        .remember(particle_of("cyb/com-anchor-observation/1"), "com", None)
        .map_err(|e| format!("content: {e}"))?;
    for text in texts {
        let mut request = [0; 32];
        getrandom::getrandom(&mut request).map_err(|e| format!("observation nonce: {e}"))?;
        let created = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
        archive
            .remember(request, text, created)
            .map_err(|e| format!("content: {e}"))?;
        shared.bump();
    }
    let result = publish(&mut super::identity::SelectedSession {
        session: &mut session,
        identity,
    })
    .map_err(|e| e.to_string());
    if result.is_ok() {
        shared.bump();
    }
    result
}

#[derive(Clone)]
pub struct ParticleMeta {
    pub text: String,
    pub created: Option<u64>,
}

pub fn load_with_meta(
    shared: &SharedGraphSession,
) -> Result<HashMap<[u8; 32], ParticleMeta>, String> {
    let session = shared
        .session
        .lock()
        .map_err(|_| "graph session poisoned")?;
    Ok(session
        .text_archive()
        .load()
        .map_err(|e| format!("content: {e}"))?
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                ParticleMeta {
                    text: v.text,
                    created: v.created,
                },
            )
        })
        .collect())
}

pub fn load(shared: &SharedGraphSession) -> Result<HashMap<[u8; 32], String>, String> {
    Ok(load_with_meta(shared)?
        .into_iter()
        .map(|(k, v)| (k, v.text))
        .collect())
}
