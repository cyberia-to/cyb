//! networks — the chains this body talks to, and what the talk costs.
//!
//! Each configured network is polled on its own cadence: one `/status`
//! probe per step, the soft3 plain-text form (`height:`, `bbg-root:`).
//! The body page shows, per network, the last known chain state (height
//! and state root), how long ago the last successful step was, and the
//! session's exchange with that chain — bytes out, bytes in, measured on
//! our own requests, not invented.
//!
//! The latest state root of the FIRST network is the beacon: the prover
//! binds every ticket's public vector to it, which is the offline shape
//! of "prove the last block" — tickets from two bodies watching the same
//! chain sample the same beacon, and multi-environment runs can check
//! exactly that.
//!
//! Mission rules (learned the hard way — a hung GET froze every network
//! for the whole session):
//! - EVERY request carries timeouts (connect 5s, whole call 10s). ureq's
//!   defaults are None across the board; a black-holed TCP connection
//!   would otherwise hang a thread forever.
//! - one thread PER network: a stalled chain can only ever lose its own
//!   cadence, never a neighbour's. Threads retire via a generation
//!   counter when the config is edited.
//! - the relay's POST responses carry fresh (height, root) — they land in
//!   the state immediately, so the page shows a block the moment the body
//!   makes one instead of waiting for the next probe.
//!
//! Config lives in `~/cyb/networks.toml`, edited by the commander:
//! `net add <name> <url>` / `net set <name> <url>` / `net pin <name> <network-hex>` /
//! `net` to list. Name/URL-only legacy entries are read-only until explicitly pinned.

mod config;
mod native;
pub use config::handle_command;
use config::load_config;
pub use native::{Endpoint, HttpTransport};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often each network is stepped.
const STEP_EVERY: Duration = Duration::from_secs(15);
/// A probe may never outlive these; a chain that answers slower than
/// this is DOWN for our purposes, and the row will say so.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The one HTTP agent every chain conversation goes through — with hard
/// timeouts, because ureq's defaults have none at all.
pub fn agent() -> ureq::Agent {
    agent_with(CALL_TIMEOUT, true)
}

/// Read 4xx bodies instead of turning them into `Err`. Pay answers
/// "insufficient funds" as HTTP 400; treating that as a transport
/// failure made every send look like the chain was down.
pub fn agent_raw() -> ureq::Agent {
    agent_with(CALL_TIMEOUT, false)
}

pub fn agent_quick() -> ureq::Agent {
    agent_with(Duration::from_secs(4), false)
}

fn agent_with(call: Duration, status_is_error: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(call))
        .http_status_as_error(status_is_error)
        .build()
        .new_agent()
}
/// A failed network retries sooner; a chain outage should not hide for
/// a whole quiet period.
const RETRY_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct NetState {
    pub name: String,
    pub url: String,
    pub network: Option<[u8; 32]>,
    pub profile: Option<String>,
    /// Last seen chain height (0 = never reached).
    pub height: u64,
    /// Last seen state root (bbg-root), hex.
    pub root: String,
    /// What the last step did — "ok h=3" or the error, verbatim short.
    pub last_step: String,
    pub ok: bool,
    pub last_sync: Option<Instant>,
    /// When the height last MOVED while we watched. A step that returns
    /// the same height is a healthy probe of an idle chain — the page
    /// shows both, because "synced" and "the chain is alive" are
    /// different claims.
    pub last_advance: Option<Instant>,
    /// Session exchange with this chain, bytes.
    pub rx: u64,
    pub tx: u64,
}

/// The hub every reader shares: sync thread writes, UI and prover read.
#[derive(Clone, Default)]
pub struct NetHub {
    pub states: Arc<Mutex<Vec<NetState>>>,
    /// Bumped on every reload; sync threads retire when it moves past them.
    generation: Arc<std::sync::atomic::AtomicU64>,
}

impl NetHub {
    pub fn snapshot(&self) -> Vec<NetState> {
        self.states.lock().map(|v| v.clone()).unwrap_or_default()
    }

    /// The beacon: (name, height, root) of the first reachable network.
    pub fn beacon(&self) -> Option<(String, u64, String)> {
        self.states
            .lock()
            .ok()?
            .iter()
            .find(|n| n.height > 0)
            .map(|n| (n.name.clone(), n.height, n.root.clone()))
    }

    /// Fresh chain state learned outside the probe loop (a relay POST
    /// response). Lands immediately — a block the body just made must not
    /// wait fifteen seconds to be seen.
    pub fn note_block(&self, name: &str, height: u64, root: &str) {
        if let Ok(mut v) = self.states.lock() {
            if let Some(n) = v.iter_mut().find(|n| n.name == name) {
                if height > n.height {
                    n.last_advance = Some(Instant::now());
                    n.height = height;
                    n.root = root.to_string();
                    n.ok = true;
                    n.last_step = format!("ok h={height} (relay)");
                    persist_state(&v);
                }
            }
        }
    }

    /// Start the sync engine: load the config and spawn one thread per
    /// network. Edits land via [`reload`], which retires the old threads.
    pub fn start() -> Self {
        let hub = NetHub::default();
        if let Err(e) = hub.reload() {
            eprintln!("network configuration: {e}");
        }
        hub
    }

    /// One network, one thread, one cadence. The thread exits the moment
    /// the hub's generation moves past the one it was born with.
    fn spawn_sync(&self, name: String, url: String, born: u64) {
        let states = self.states.clone();
        let generation = self.generation.clone();
        std::thread::Builder::new()
            .name(format!("net-{name}"))
            .spawn(move || {
                let agent = agent();
                loop {
                    if generation.load(std::sync::atomic::Ordering::Relaxed) != born {
                        return; // config changed; a newer thread owns this
                    }
                    let step = step_status_with(&agent, &url);
                    if generation.load(std::sync::atomic::Ordering::SeqCst) != born {
                        return;
                    }
                    if let Ok(mut v) = states.lock() {
                        if generation.load(std::sync::atomic::Ordering::SeqCst) != born {
                            return;
                        }
                        if let Some(n) = v.iter_mut().find(|n| n.name == name) {
                            n.tx += (url.len() + 16) as u64; // request line, honest floor
                            match &step {
                                Ok((height, root, bytes)) => {
                                    n.rx += *bytes as u64;
                                    if *height != n.height {
                                        n.last_advance = Some(Instant::now());
                                    }
                                    n.height = *height;
                                    n.root = root.clone();
                                    n.ok = true;
                                    n.last_step = format!("ok h={height}");
                                    n.last_sync = Some(Instant::now());
                                    persist_state(&v);
                                }
                                Err(e) => {
                                    n.ok = false;
                                    n.last_step = e.clone();
                                }
                            }
                        }
                    }
                    // Sleep in slices so retirement is prompt.
                    let nap = if step.is_ok() {
                        STEP_EVERY
                    } else {
                        RETRY_EVERY
                    };
                    let slept = Instant::now();
                    while slept.elapsed() < nap {
                        if generation.load(std::sync::atomic::Ordering::Relaxed) != born {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            })
            .expect("spawn net sync thread");
    }

    /// Re-read the config, keeping live counters for networks that stay.
    pub fn reload(&self) -> Result<(), String> {
        let configured = load_config()?;
        let born = self
            .generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        if let Ok(mut v) = self.states.lock() {
            let old = std::mem::take(&mut *v);
            for config in &configured {
                let (name, url) = (&config.name, &config.url);
                let mut st = old
                    .iter()
                    .find(|n| &n.name == name)
                    .cloned()
                    .unwrap_or_default();
                st.name = name.clone();
                if &st.url != url || st.network != config.network || st.profile != config.profile {
                    // A different endpoint is a different conversation.
                    st = NetState {
                        name: st.name.clone(),
                        ..Default::default()
                    };
                }
                st.url = url.clone();
                st.network = config.network;
                st.profile = config.profile.clone();
                v.push(st);
            }
        }
        for config in configured {
            self.spawn_sync(config.name, config.url, born);
        }
        Ok(())
    }
}

fn state_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join("cyb").join("netstate")
}

/// The last good state per network, on disk — a restarted body remembers
/// where each chain stood, and the fleet harness can assert on it.
fn persist_state(states: &[NetState]) {
    let mut text = String::new();
    for n in states {
        if n.height > 0 {
            text.push_str(&format!("{} {} {}\n", n.name, n.height, n.root));
        }
    }
    let _ = std::fs::write(state_path(), text);
}

/// One sync step: GET `<url>/status`, parse the soft3 plain-text form.
/// Returns (height, root, response_bytes).
fn step_status_with(agent: &ureq::Agent, url: &str) -> Result<(u64, String, usize), String> {
    let full = format!("{url}/status");
    let mut res = agent
        .get(&full)
        .call()
        .map_err(|e| short_err(&e.to_string()))?;
    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| short_err(&e.to_string()))?;
    let field = |key: &str| -> Option<String> {
        body.lines()
            .find(|l| l.trim_start().starts_with(key))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
    };
    let height: u64 = field("height")
        .and_then(|h| h.parse().ok())
        .ok_or("no height in status")?;
    let root = field("bbg-root").unwrap_or_default();
    Ok((height, root, body.len()))
}

pub fn short_http_err(e: &str) -> String {
    short_err(e)
}

fn short_err(e: &str) -> String {
    let mut s: String = e.chars().take(48).collect();
    if s.len() < e.len() {
        s.push_str("...");
    }
    s
}

pub fn short_root(root: &str) -> String {
    if root.len() <= 8 {
        root.to_string()
    } else {
        format!("{}..", &root[..8])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_fields_parse_from_soft3_form() {
        let body = "particle: status\nchain: spacepussy-test\nheight: 3\n\
                    bbg-root: 3acf50598b5f855224a4d253e5a1395c01d2ee17\n";
        let field = |key: &str| -> Option<String> {
            body.lines()
                .find(|l| l.trim_start().starts_with(key))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        };
        assert_eq!(field("height").unwrap(), "3");
        assert!(field("bbg-root").unwrap().starts_with("3acf5059"));
    }

    /// The regression for the frozen-h incident: a socket that accepts
    /// and then says nothing must cost a bounded timeout, never a thread.
    /// (ureq's defaults have NO timeouts; networks::agent adds them.)
    #[test]
    fn blackhole_times_out_instead_of_hanging() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                // Hold the connection open, send nothing.
                let s = stream;
                std::thread::sleep(Duration::from_secs(120));
                drop(s);
            }
        });
        let t0 = Instant::now();
        let r = step_status_with(&agent(), &format!("http://{addr}"));
        assert!(r.is_err(), "a silent socket must not look like a chain");
        assert!(
            t0.elapsed() < Duration::from_secs(15),
            "timeout too slow: {:?}",
            t0.elapsed()
        );
    }

    /// Live probe of the first network — run by hand:
    /// `cargo test -p cyb net_step_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn net_step_live() {
        let (h, root, bytes) =
            step_status_with(&agent(), "https://cyb.ai/spacepussy-test").expect("reachable");
        eprintln!("pussy: h={h} root={root} ({bytes} bytes)");
        assert!(h >= 1);
        assert!(!root.is_empty());
    }
}
