use super::*;
#[cfg(test)]
mod tests;
use cyb_core::robot::{
    NetworkRef,
    remote::{self, Transport},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub name: String,
    pub url: String,
    pub network: [u8; 32],
}
pub struct HttpTransport {
    endpoint: Endpoint,
    agent: ureq::Agent,
}
impl HttpTransport {
    pub fn history(&mut self, after: Option<u64>) -> Result<serde_json::Value, String> {
        self.verify()?;
        let query = after
            .map(|n| format!("?after={n}&limit=4"))
            .unwrap_or("?limit=4".into());
        let mut r = self
            .agent
            .get(&format!("{}/v3/history{query}", self.endpoint.url))
            .call()
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("history refused: {}", r.status()));
        }
        r.body_mut()
            .with_config()
            .limit(32 * 1024 * 1024)
            .read_json()
            .map_err(|e| e.to_string())
    }
    pub fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            agent: agent_raw(),
        }
    }
    pub fn verify(&mut self) -> Result<(), String> {
        remote::verify_capabilities(&self.capabilities()?, self.endpoint.network)
    }
}
impl Transport for HttpTransport {
    fn capabilities(&mut self) -> Result<serde_json::Value, String> {
        let mut r = self
            .agent
            .get(&format!("{}/capabilities", self.endpoint.url))
            .call()
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("capabilities refused: {}", r.status()));
        }
        r.body_mut().read_json().map_err(|e| e.to_string())
    }
    fn lookup(&mut self, path: &str) -> Result<Option<serde_json::Value>, String> {
        let mut r = self
            .agent
            .get(&format!("{}{path}", self.endpoint.url))
            .call()
            .map_err(|e| e.to_string())?;
        if r.status().as_u16() == 404 {
            return Ok(None);
        }
        if !r.status().is_success() {
            return Err(format!("receipt lookup refused: {}", r.status()));
        }
        r.body_mut()
            .read_json()
            .map(Some)
            .map_err(|e| e.to_string())
    }
    fn submit(&mut self, request: [u8; 32], bytes: &[u8]) -> Result<serde_json::Value, String> {
        let mut r = self
            .agent
            .post(&format!("{}/v3/action", self.endpoint.url))
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", remote::hex(&request))
            .send(bytes)
            .map_err(|e| format!("unknown native result: {e}"))?;
        let status = r.status();
        let value: serde_json::Value = r
            .body_mut()
            .read_json()
            .map_err(|e| format!("unknown native response: {e}"))?;
        if !status.is_success() {
            return Err(format!(
                "native request {status}: {}; request retained",
                value["error"]
            ));
        }
        Ok(value)
    }
}
impl NetHub {
    pub fn endpoint(&self, network: &NetworkRef) -> Result<Endpoint, String> {
        let NetworkRef::Native(network) = network else {
            return Err("unsupported foreign endpoint profile".into());
        };
        let states = self.states.lock().map_err(|_| "network hub poisoned")?;
        let mut matching = states.iter().filter(|n| {
            n.network == Some(*network) && n.profile.as_deref() == Some(remote::PROFILE)
        });
        let n = matching
            .next()
            .ok_or("no endpoint pinned to the selected network; net pin NAME NETWORK_HEX")?;
        if matching.next().is_some() {
            return Err("multiple endpoints pinned to network; choose one configured route".into());
        }
        Ok(Endpoint {
            name: n.name.clone(),
            url: n.url.clone(),
            network: *network,
        })
    }
    pub fn note_native(&self, endpoint: &Endpoint, height: u64, root: &str) {
        if let Ok(mut states) = self.states.lock() {
            if let Some(n) = states.iter_mut().find(|n| {
                n.name == endpoint.name
                    && n.url == endpoint.url
                    && n.network == Some(endpoint.network)
            }) {
                if height >= n.height {
                    n.height = height;
                    n.root = root.into();
                    n.ok = true;
                    n.last_step = format!("accepted h={height}");
                    n.last_advance = Some(Instant::now());
                    persist_state(&states);
                }
            }
        }
    }
}
