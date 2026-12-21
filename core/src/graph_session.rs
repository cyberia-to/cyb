//! A multi-neuron graph session backed by the shared native coordinator.
//! See specs/graph-session.md. The graph is read-only; every write is atomic.

use crate::signal::SignalBuilder;
use cyber_hemera as hemera;
use cybergraph::native::{Event, NativeNode, Operation};
use cybergraph::{Cybergraph, NeuronId, Particle, QueryError, QueryOutput, Signal};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub const GENESIS: &[u8] = b"cyb/local-graph-session/v1";

#[derive(Debug)]
pub enum SessionError {
    Storage(std::io::Error),
    Native(cybergraph::native::Error),
    Application(cybergraph::application::Error),
    Malformed(String),
    Equivocation,
    Gap,
    DoubleSpend,
}
impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(e) => write!(f, "graph storage: {e}"),
            Self::Native(e) => write!(f, "{e}"),
            Self::Application(e) => write!(f, "{e}"),
            Self::Malformed(e) => write!(f, "malformed graph input: {e}"),
            Self::Equivocation => f.write_str("different signal at an existing neuron step"),
            Self::Gap => f.write_str("signal chain gap or wrong previous hash"),
            Self::DoubleSpend => f.write_str("duplicate or spent nullifier"),
        }
    }
}
impl std::error::Error for SessionError {}
impl From<std::io::Error> for SessionError {
    fn from(e: std::io::Error) -> Self {
        Self::Storage(e)
    }
}
impl From<cybergraph::native::Error> for SessionError {
    fn from(e: cybergraph::native::Error) -> Self {
        Self::Native(e)
    }
}
impl From<cybergraph::application::Error> for SessionError {
    fn from(e: cybergraph::application::Error) -> Self {
        Self::Application(e)
    }
}

/// A batch error reports its durable prefix; retrying the entire batch is safe.
#[derive(Debug)]
pub struct AbsorbError {
    pub applied: usize,
    pub error: SessionError,
}
impl std::fmt::Display for AbsorbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({} signals durably applied)",
            self.error, self.applied
        )
    }
}
impl std::error::Error for AbsorbError {}

pub struct GraphSession {
    node: NativeNode,
    // Drop the coordinator before its disposable directory.
    _temporary: Option<tempfile::TempDir>,
}
impl GraphSession {
    /// Explicitly disposable storage using the same coordinator as durable runs.
    pub fn ephemeral() -> Self {
        let dir = tempfile::tempdir().expect("create disposable graph directory");
        let node =
            NativeNode::open(&dir.path().join("bbg"), GENESIS).expect("open disposable graph");
        Self {
            node,
            _temporary: Some(dir),
        }
    }

    pub fn from_database(db: bbg::storage::database::Database) -> Result<Self, SessionError> {
        Ok(Self {
            node: NativeNode::from_database(db, GENESIS)?,
            _temporary: None,
        })
    }
    pub fn database(&self) -> bbg::storage::database::Database {
        self.node.database()
    }
    pub fn graph(&self) -> &Cybergraph {
        self.node.graph()
    }
    pub fn node(&self) -> &NativeNode {
        &self.node
    }

    pub fn text_archive(&self) -> cybergraph::text_archive::TextArchive {
        cybergraph::text_archive::TextArchive::from_database(
            self.database(),
            *hemera::hash(b"cyb/text-archive/1").as_bytes(),
        )
    }
    pub fn import_texts(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Option<cybergraph::text_archive::ImportReport>, SessionError> {
        let path = path.as_ref();
        let resolved;
        let path = if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            resolved = std::fs::canonicalize(path)?;
            resolved.as_path()
        } else {
            path
        };
        let Some(mut source) = cybergraph::legacy_file::LegacyFile::load(
            path,
            "cyb/text-jsonl/1",
            cybergraph::text_archive::MAX_SOURCE_BYTES,
        )?
        else {
            if path.try_exists()? {
                return Err(SessionError::Malformed(
                    "text source is an unrecognized directory".into(),
                ));
            }
            return Ok(None);
        };
        let archive = self.text_archive();
        if source.is_retired() {
            let hash = *hemera::hash(source.bytes()).as_bytes();
            let lines = source.bytes().split_inclusive(|b| *b == b'\n').count() as u64;
            if !archive.has_import(hash, lines)? {
                return Err(SessionError::Malformed(
                    "retired text archive target is missing; explicit recovery required".into(),
                ));
            }
        }
        let report = archive.import_jsonl(source.bytes())?;
        source.retire()?;
        Ok(Some(report))
    }

    /// Directory backend; strictly import an offline old file and retire its
    /// append path into a directory retaining the original source bytes.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SessionError> {
        let path = path.as_ref();
        let resolved;
        let path = if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            resolved = std::fs::canonicalize(path)?;
            resolved.as_path()
        } else {
            path
        };
        let mut legacy = cybergraph::legacy_file::LegacyFile::load(
            path,
            "cyb/signal-log/1",
            foculus::frames::MAX_LEGACY_LOG_BYTES,
        )?;
        let legacy_name =
            legacy.is_some() || (!path.is_dir() && path.extension().is_some_and(|e| e == "log"));
        let target = if legacy_name {
            let mut name = path.as_os_str().to_os_string();
            name.push(".bbg");
            PathBuf::from(name)
        } else {
            path.to_owned()
        };
        if let Some(parent)=target.parent().filter(|p|!p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        if let Some(source) = legacy.as_ref() {
            if source.is_retired() && !target.is_dir() {
                return Err(SessionError::Malformed(
                    "retired graph target is missing; explicit recovery required".into(),
                ));
            }
            NativeNode::import_legacy(&target, GENESIS, source.bytes())?;
        }
        let node = NativeNode::open(&target, GENESIS)?;
        if let Some(source) = legacy.as_mut() {
            source.retire()?;
        }
        Ok(Self {
            node,
            _temporary: None,
        })
    }

    pub fn tip(&self, neuron: &NeuronId) -> (u64, Particle) {
        match self
            .graph()
            .chains
            .get(neuron)
            .and_then(|c| c.entries.last_key_value())
        {
            Some((step, signal)) => (step + 1, signal.hash()),
            None => (0, [0; 32]),
        }
    }
    fn commit(&mut self, sig: Signal) -> Result<Particle, SessionError> {
        let id = sig.hash();
        if let Some(old) = self
            .graph()
            .chains
            .get(&sig.neuron)
            .and_then(|c| c.entries.get(&sig.step))
        {
            // Compare full canonical envelopes: proof/network cannot be elided by a hash profile.
            let a = foculus::signal_codec::encode_signal(old)
                .map_err(|e| SessionError::Malformed(e.to_string()))?;
            let b = foculus::signal_codec::encode_signal(&sig)
                .map_err(|e| SessionError::Malformed(e.to_string()))?;
            return if a == b {
                Ok(id)
            } else {
                Err(SessionError::Equivocation)
            };
        }
        if (sig.step, sig.prev) != self.tip(&sig.neuron) {
            return Err(SessionError::Gap);
        }
        let mut nullifiers = BTreeSet::new();
        for mv in &sig.box_moves {
            if self.graph().bbg.state.nullifiers.contains(&mv.nullifier)
                || !nullifiers.insert(mv.nullifier)
            {
                return Err(SessionError::DoubleSpend);
            }
        }
        self.node
            .accept(None, Operation::Events(vec![Event::Signal(sig)]), 0)?;
        Ok(id)
    }
    pub fn commit_public(&mut self, signal: Signal) -> Result<Particle, SessionError> {
        self.commit(signal)
    }
    /// Native public ledger projection owned by the coordinator.
    pub fn native_balance(&self, neuron: &NeuronId) -> u64 { self.node.balance(neuron) }
    pub fn cast(
        &mut self,
        neuron: NeuronId,
        links: impl IntoIterator<Item = (Particle, Particle)>,
    ) -> Result<Particle, SessionError> {
        self.cast_weighted(neuron, links.into_iter().map(|(a, b)| (a, b, 1)))
    }
    pub fn cast_weighted(
        &mut self,
        neuron: NeuronId,
        links: impl IntoIterator<Item = (Particle, Particle, u64)>,
    ) -> Result<Particle, SessionError> {
        let signal = self.prepare_signal(neuron, cybergraph::SELF_NETWORK, links);
        self.commit(signal)
    }
    /// Prepare exact signal bytes for explicit host authorization before commit.
    pub fn prepare_signal(
        &self, neuron: NeuronId, network: Particle,
        links: impl IntoIterator<Item = (Particle, Particle, u64)>,
    ) -> Signal {
        let (step, prev) = self.tip(&neuron);
        let mut builder = SignalBuilder::new(neuron);
        for (from, to, amount) in links {
            builder = builder.link(from, to, [0; 32], amount.max(1), 1);
        }
        let mut signal = builder.build();
        signal.step = step;
        signal.prev = prev;
        signal.height = self.node.height();
        signal.network = network;
        signal
    }
    pub fn link(
        &mut self,
        neuron: NeuronId,
        from: Particle,
        to: Particle,
    ) -> Result<Particle, SessionError> {
        self.cast(neuron, [(from, to)])
    }
    /// Commit an empty signal to advance the local block clock.
    pub fn finalize_block(&mut self, neuron: NeuronId) -> Result<Particle, SessionError> {
        self.cast(neuron, [])
    }
    /// Host-only public credit; caller verifies issuance policy. Reason pins retries.
    pub fn credit_local(
        &mut self,
        neuron: NeuronId,
        token: Particle,
        amount: u64,
        focus: u64,
        reason: Particle,
    ) -> Result<cybergraph::native::Receipt, SessionError> {
        let mut request = b"cyb/local-credit/v1:".to_vec();
        request.extend(neuron);
        request.extend(token);
        request.extend(reason);
        let request = *cyber_hemera::hash(&request).as_bytes();
        Ok(self.node.accept(
            Some(request),
            Operation::Events(vec![Event::LocalCredit {
                neuron,
                token,
                amount,
                focus,
                reason,
            }]),
            0,
        )?)
    }
    pub fn receive_frame(&mut self, bytes: &[u8]) -> Result<Option<Particle>, SessionError> {
        let mut events = crate::graph_wire::decode(bytes)?;
        if events.len() != 1 {
            return Err(SessionError::Malformed("expected one signal".into()));
        }
        let sig = events.remove(0);
        let held = self
            .graph()
            .chains
            .get(&sig.neuron)
            .is_some_and(|c| c.entries.contains_key(&sig.step));
        let id = self.commit(sig)?;
        Ok((!held).then_some(id))
    }
    /// A signal-chain view. Full state, including credits, lives in NativeNode history.
    pub fn snapshot(&self) -> Result<Vec<u8>, SessionError> {
        crate::graph_wire::encode(&self.signals())
    }
    pub fn absorb(&mut self, bytes: &[u8]) -> Result<usize, AbsorbError> {
        let events =
            crate::graph_wire::decode(bytes).map_err(|error| AbsorbError { applied: 0, error })?;
        let mut applied = 0;
        for sig in events {
            let held = self
                .graph()
                .chains
                .get(&sig.neuron)
                .is_some_and(|c| c.entries.contains_key(&sig.step));
            self.commit(sig)
                .map_err(|error| AbsorbError { applied, error })?;
            applied += usize::from(!held);
        }
        Ok(applied)
    }

    /// The signals this session holds, grouped by neuron and ordered by step — the
    /// event log, the source of truth from which the graph state is derived.
    pub fn signals(&self) -> Vec<&Signal> {
        self.graph()
            .chains
            .values()
            .flat_map(|chain| chain.entries.values())
            .collect()
    }

    /// Logical encoded signal bytes, excluding BBG indexes and other records.
    pub fn signal_bytes(&self) -> Result<u64,SessionError> {
        self.graph().chains.values().flat_map(|chain|chain.entries.values())
            .try_fold(0u64, |total, signal| {
                let bytes=foculus::signal_codec::encode_signal(signal)
                    .map_err(|e|SessionError::Malformed(format!("signal encoding: {e:?}")))?;
                total.checked_add(bytes.len() as u64).ok_or_else(||SessionError::Malformed("signal size overflow".into()))
            })
    }

    /// How many signals the session has applied across all chains.
    pub fn len(&self) -> usize {
        self.graph().chains.values().map(|c| c.entries.len()).sum()
    }

    /// Whether the session holds no signals yet.
    pub fn is_empty(&self) -> bool {
        self.graph().chains.values().all(|c| c.entries.is_empty())
    }

    /// Read the graph with an inf query.
    pub fn query(&self, script: &str) -> Result<QueryOutput, QueryError> {
        self.graph().query(script)
    }

    /// How many particles the session holds.
    pub fn particles(&self) -> usize {
        self.graph().bbg.state.particles.len()
    }

    /// The graph's nodes: every particle that appears as a cyberlink endpoint,
    /// paired with its energy. Derived from the axons (edges), so a pure *source*
    /// still shows up — energy only flows to a link's target, so a source has no
    /// energy record of its own, but it is a node nonetheless.
    ///
    /// This is the honest node set. The raw `particles` table also holds
    /// axon-particles (`H(from,to)`, carrying weight not energy); those are edges,
    /// not nodes, and are reported by [`GraphSession::axons`].
    pub fn nodes(&self) -> Vec<(Particle, u64)> {
        let st = &self.graph().bbg.state;
        let mut set = std::collections::BTreeSet::new();
        for (from, to) in st.axon_edges.values() {
            set.insert(*from);
            set.insert(*to);
        }
        set.into_iter()
            .map(|p| (p, st.particles.get(&p).map_or(0, |r| r.energy)))
            .collect()
    }

    /// The graph's axons (edges): `(from, to, weight)`, one per linked pair.
    pub fn axons(&self) -> Vec<(Particle, Particle, u64)> {
        let st = &self.graph().bbg.state;
        st.axon_edges
            .iter()
            .map(|(aid, (from, to))| (*from, *to, st.particles.get(aid).map_or(0, |r| r.weight)))
            .collect()
    }

    /// Does a particle exist in this session's state?
    pub fn has_particle(&self, p: &Particle) -> bool {
        self.graph().bbg.state.particles.contains_key(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_holds_a_link_and_serves_it() {
        let mut session = GraphSession::ephemeral();
        let (neuron, from, to) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        session.link(neuron, from, to).expect("link applies");
        assert!(session.has_particle(&to), "target particle materializes");
        session
            .query("?[particle, energy] := particles{particle, energy}")
            .expect("query runs");
    }

    #[test]
    fn links_chain_across_signals() {
        let mut session = GraphSession::ephemeral();
        let n = [1u8; 32];
        let h0 = session.link(n, [2u8; 32], [3u8; 32]).unwrap();
        let h1 = session.link(n, [2u8; 32], [4u8; 32]).unwrap();
        assert_ne!(h0, h1, "chained signals differ");
        assert!(session.has_particle(&[3u8; 32]) && session.has_particle(&[4u8; 32]));
    }

    #[test]
    fn frame_replicates_a_link_across_sessions() {
        let (n, from, to) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        // session A applies a link; its snapshot is the frame it would emit.
        let mut a = GraphSession::ephemeral();
        a.link(n, from, to).unwrap();
        let frame = a.snapshot().unwrap();
        // session B receives it over the "wire" and applies it.
        let mut b = GraphSession::ephemeral();
        assert_eq!(b.absorb(&frame).unwrap(), 1, "one new signal applied");
        assert!(b.has_particle(&to), "the linked particle replicated onto B");
    }

    #[test]
    fn gossip_is_idempotent_and_converges() {
        // Two sessions, two distinct neurons, each with its own links.
        let (na, nb) = ([0xAAu8; 32], [0xBBu8; 32]);
        let mut a = GraphSession::ephemeral();
        let mut b = GraphSession::ephemeral();
        a.link(na, [1u8; 32], [2u8; 32]).unwrap();
        a.link(na, [1u8; 32], [3u8; 32]).unwrap();
        b.link(nb, [4u8; 32], [5u8; 32]).unwrap();

        // exchange snapshots both ways
        let (sa, sb) = (a.snapshot().unwrap(), b.snapshot().unwrap());
        assert_eq!(b.absorb(&sa).unwrap(), 2, "B applies A's two signals");
        assert_eq!(a.absorb(&sb).unwrap(), 1, "A applies B's one signal");

        // both converge to the union
        for p in [[2u8; 32], [3u8; 32], [5u8; 32]] {
            assert!(
                a.has_particle(&p) && b.has_particle(&p),
                "converged on {p:?}"
            );
        }

        // re-applying the same snapshot is a pure no-op — the SignalChain dedups
        assert_eq!(b.absorb(&sa).unwrap(), 0, "no double-counting on re-gossip");
        assert_eq!(a.absorb(&sb).unwrap(), 0, "no double-counting on re-gossip");
    }

    #[test]
    fn durable_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph.bbg");

        let (n, from, to) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        {
            let mut session = GraphSession::open(&path).expect("open");
            session.link(n, from, to).expect("link");
            assert!(session.has_particle(&to));
        } // dropped — file remains

        {
            let session = GraphSession::open(&path).expect("reopen");
            assert!(
                session.has_particle(&to),
                "particle survived restart via replay"
            );
        }
    }
}
