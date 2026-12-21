//! Endpoint observations in the shared graph. This never executes copied host events.
use crate::{GraphSession, robot::remote};
use cybergraph::{
    Particle, Signal,
    application::{ApplicationGraph, Head, Proposal},
    content::{Codec, Content},
    native::{self, Event, Operation},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn hash(bytes: &[u8]) -> Particle {
    *cyber_hemera::hash(bytes).as_bytes()
}
fn namespace(network: Particle) -> Particle {
    hash(&serde_json::to_vec(&("cyb/native-observation/1", network)).expect("fixed tuple"))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    schema: String,
    network: Particle,
    position: u64,
    previous: Option<Particle>,
    receipt: Value,
    operation: Particle,
    signals: Vec<Particle>,
}
struct Entry {
    position: u64,
    receipt: Value,
    operation: Content,
    signals: Vec<(Signal, Content)>,
}
#[derive(Debug, Default)]
pub struct Progress {
    pub signals: usize,
    pub observations: usize,
}
pub struct Mirror {
    network: Particle,
}
impl Mirror {
    pub fn new(network: Particle) -> Self {
        Self { network }
    }
    pub fn cursor(&self, session: &GraphSession) -> Result<Option<u64>> {
        BoundMirror::new(session, self.network).cursor()
    }
    pub fn ingest(&self, session: &mut GraphSession, page: &Value) -> Result<Progress> {
        BoundMirror::new(session, self.network).ingest(session, page)
    }
}
struct BoundMirror {
    graph: ApplicationGraph,
    network: Particle,
}
impl BoundMirror {
    pub fn new(session: &GraphSession, network: Particle) -> Self {
        Self {
            graph: ApplicationGraph::from_database(session.database()),
            network,
        }
    }
    pub fn cursor(&self) -> Result<Option<u64>> {
        let Some(head) = self.graph.head(&namespace(self.network)).map_err(err)? else {
            return Ok(None);
        };
        Ok(Some(self.read(head)?.position))
    }
    fn read(&self, head: Head) -> Result<Observation> {
        let content = self
            .graph
            .get(&head.commit)
            .map_err(err)?
            .ok_or("missing native observation")?;
        if content.codec() != Codec::Blob || content.bytes().len() > 1024 * 1024 {
            return Err("invalid observation codec/bound".into());
        }
        let r: Observation = serde_json::from_slice(content.bytes()).map_err(err)?;
        if r.schema != "cyb/native-observation/1"
            || r.network != self.network
            || Some(r.position) != head.index.checked_add(1)
            || (r.position == 1) != r.previous.is_none()
            || serde_json::to_vec(&r).map_err(err)? != content.bytes()
        {
            return Err("invalid native observation".into());
        }
        for id in r
            .previous
            .into_iter()
            .chain([r.operation])
            .chain(r.signals.iter().copied())
        {
            self.graph
                .get(&id)
                .map_err(err)?
                .ok_or("missing observation provenance")?;
        }
        Ok(r)
    }
    /// Validate the whole page before writing any signal. Exact prior observations
    /// allow retry after a partial page; the source cursor never leaps over a gap.
    pub fn ingest(&self, session: &mut GraphSession, page: &Value) -> Result<Progress> {
        if serde_json::to_vec(page).map_err(err)?.len() > 32 * 1024 * 1024
            || page["schema"] != "neuron/native-history/1"
            || page["profile"] != remote::PROFILE
            || page["network"] != remote::hex(&self.network)
        {
            return Err("wrong or oversized native history profile/network".into());
        }
        let after = optional_position(page.get("after").ok_or("missing requested cursor")?)?;
        if after.unwrap_or(0) > self.cursor()?.unwrap_or(0) {
            return Err("source page skips unobserved history".into());
        }
        let rows = page["entries"]
            .as_array()
            .ok_or("missing native history entries")?;
        if rows.len() > 16 {
            return Err("history page exceeds 16 entries".into());
        }
        let mut position = after.map_or(Ok(1), |n| {
            n.checked_add(1).ok_or("source position exhausted")
        })?;
        let mut entries = Vec::new();
        for row in rows {
            let entry = decode(row)?;
            if entry.position != position {
                return Err("noncontiguous native page".into());
            }
            position = position.checked_add(1).ok_or("source position exhausted")?;
            entries.push(entry);
        }
        if optional_position(page.get("next").ok_or("missing next cursor")?)?
            != entries.last().map(|e| e.position)
        {
            return Err("wrong next native cursor".into());
        }
        let mut progress = Progress::default();
        for entry in entries {
            self.observe(session, entry, &mut progress).map_err(|e| {
                format!(
                    "{e}; durable prefix: {} observations, {} signals",
                    progress.observations, progress.signals
                )
            })?;
        }
        Ok(progress)
    }
    fn observe(
        &self,
        session: &mut GraphSession,
        entry: Entry,
        progress: &mut Progress,
    ) -> Result<()> {
        let ns = namespace(self.network);
        let expected = self.graph.head(&ns).map_err(err)?;
        let signal_ids: Vec<_> = entry.signals.iter().map(|(_, c)| c.id()).collect();
        if expected.is_some_and(|h| entry.position <= h.index.saturating_add(1)) {
            let rows = self
                .graph
                .history(&ns, entry.position.checked_sub(2), 1)
                .map_err(err)?;
            let old = self.read(
                *rows
                    .first()
                    .filter(|h| h.index.checked_add(1) == Some(entry.position))
                    .ok_or("missing prior observation")?,
            )?;
            if old.receipt != entry.receipt
                || old.operation != entry.operation.id()
                || old.signals != signal_ids
            {
                return Err("source history conflicts with retained observation".into());
            }
            return Ok(());
        }
        if expected.map_or(Some(1), |h| h.index.checked_add(2)) != Some(entry.position) {
            return Err("native observation gap".into());
        }
        for (signal, _) in &entry.signals {
            let held = session
                .graph()
                .chains
                .get(&signal.neuron)
                .is_some_and(|c| c.entries.contains_key(&signal.step));
            session.commit_public(signal.clone()).map_err(err)?;
            progress.signals += usize::from(!held);
        }
        let record = Observation {
            schema: "cyb/native-observation/1".into(),
            network: self.network,
            position: entry.position,
            previous: expected.map(|h| h.commit),
            receipt: entry.receipt,
            operation: entry.operation.id(),
            signals: signal_ids,
        };
        let bytes = serde_json::to_vec(&record).map_err(err)?;
        if bytes.len() > 1024 * 1024 {
            return Err("observation metadata exceeds bound".into());
        }
        let content = Content::new(Codec::Blob, bytes).map_err(err)?;
        let head = Head {
            index: entry.position.checked_sub(1).ok_or("invalid source position")?,
            commit: content.id(),
        };
        let request = hash(
            &serde_json::to_vec(&(
                "cyb/native-observation-request/1",
                self.network,
                entry.position,
            ))
            .map_err(err)?,
        );
        let mut contents = std::collections::BTreeMap::new();
        for c in [content, entry.operation]
            .into_iter()
            .chain(entry.signals.into_iter().map(|(_, c)| c))
        {
            contents.insert(c.id(), c);
        }
        let required = record
            .previous
            .into_iter()
            .chain([record.operation])
            .chain(record.signals)
            .collect();
        self.graph
            .commit(
                &Proposal {
                    namespace: ns,
                    request,
                    expected,
                    head,
                    content: contents.into_values().collect(),
                    required,
                    claims: vec![],
                },
                |_| Ok(()),
            )
            .map_err(err)?;
        progress.observations += 1;
        Ok(())
    }
}
fn optional_position(value: &Value) -> Result<Option<u64>> {
    if value.is_null() {
        Ok(None)
    } else {
        value.as_u64().map(Some).ok_or("invalid cursor".into())
    }
}
fn hex_bytes(value: &Value) -> Result<Vec<u8>> {
    let s = value.as_str().ok_or("expected native bytes in hex")?;
    if s.len() > 2 * native::MAX_OPERATION_BYTES
        || s.len() % 2 != 0
        || !s.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("invalid native byte encoding or bound".into());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(err))
        .collect()
}
fn decode(value: &Value) -> Result<Entry> {
    let receipt = &value["receipt"];
    if receipt["ok"] != true || serde_json::to_vec(receipt).map_err(err)?.len() > 64 * 1024 {
        return Err("invalid source receipt".into());
    }
    remote::parse_id(
        receipt["request_id"]
            .as_str()
            .ok_or("missing source request")?,
    )?;
    remote::parse_id(receipt["root"].as_str().ok_or("missing source root")?)?;
    let position = receipt["position"]
        .as_u64()
        .ok_or("missing source position")?;
    let bytes = hex_bytes(&value["operation"])?;
    let operation = native::decode_operation(&bytes).map_err(err)?;
    let operation_content = Content::new(Codec::Blob, bytes).map_err(err)?;
    let rows = value["signals"]
        .as_array()
        .filter(|a| a.len() <= 64)
        .ok_or("invalid signal count")?;
    let mut signals = Vec::new();
    let mut total = 0;
    for row in rows {
        let bytes = hex_bytes(row)?;
        total += bytes.len();
        if total > native::MAX_OPERATION_BYTES {
            return Err("signal page entry exceeds operation bound".into());
        }
        let signal = foculus::signal_codec::decode_signal(&bytes).map_err(err)?;
        signals.push((signal, Content::new(Codec::Blob, bytes).map_err(err)?));
    }
    match operation {
        Operation::Events(events) => {
            let expected = events
                .into_iter()
                .filter_map(|e| match e {
                    Event::Signal(s) => Some(s),
                    _ => None,
                })
                .map(|s| foculus::signal_codec::encode_signal(&s).map_err(err))
                .collect::<Result<Vec<_>>>()?;
            if expected.len() != signals.len()
                || expected
                    .iter()
                    .zip(&signals)
                    .any(|(a, (_, b))| a != b.bytes())
            {
                return Err("source operation/signal projection mismatch".into());
            }
        }
        Operation::Link {
            neuron,
            from,
            to,
            token,
            amount,
            valence,
        } => {
            let s = single(&signals)?;
            if s.neuron != neuron || !s.delta_pi.is_empty() || s.links.len() != 1 {
                return Err("source link projection mismatch".into());
            }
            let l = &s.links[0];
            if (l.neuron, l.from, l.to, l.token, l.amount, l.valence)
                != (neuron, from, to, token, amount, valence)
            {
                return Err("source link content mismatch".into());
            }
        }
        Operation::Pay { from, to, amount } => {
            let s = single(&signals)?;
            if s.neuron != from || !s.links.is_empty() || s.delta_pi != [(to, amount)] {
                return Err("source payment projection mismatch".into());
            }
        }
    }
    Ok(Entry {
        position,
        receipt: receipt.clone(),
        operation: operation_content,
        signals,
    })
}
fn single(signals: &[(Signal, Content)]) -> Result<&Signal> {
    if signals.len() != 1 {
        return Err("native generated operation requires one signal".into());
    }
    let s = &signals[0].0;
    if s.network != cybergraph::SELF_NETWORK || !s.box_moves.is_empty() || s.proof.is_some() {
        return Err("native generated signal projection differs".into());
    }
    Ok(s)
}
