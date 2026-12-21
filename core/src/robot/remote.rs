//! Exact native network delivery. Generic effect retries are never routed here.
mod journal;
use super::*;
pub use neuron_model::action::SignedAction;
use serde_json::Value;
pub const PROFILE: &str = "neuron/signed-native/1";
pub fn hex(id: &Particle) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn parse_id(text: &str) -> Result<Particle> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected a complete 32-byte hex ID".into());
    }
    let mut id = [0; 32];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(err)?;
    }
    Ok(id)
}
pub fn verify_capabilities(value: &Value, network: Particle) -> Result<()> {
    if value["schema"] != "neuron/native-capabilities/1"
        || value["profile"] != PROFILE
        || value["network"] != hex(&network)
        || value["authenticated"] != true
        || value["idempotency"] != "network-subject-request/1"
        || value["receipt"] != "/v3/receipt/{subject}/{request}"
        || value["max_envelope_bytes"].as_u64()
            != Some(neuron_model::action::MAX_ENVELOPE_BYTES as u64)
        || !["native/signal", "native/pay"].iter().all(|kind| {
            value["kinds"]
                .as_array()
                .is_some_and(|v| v.iter().any(|k| k == kind))
        })
    {
        return Err("endpoint does not match the pinned signed native network/profile".into());
    }
    Ok(())
}
pub trait Transport {
    fn capabilities(&mut self) -> Result<Value>;
    /// None means a confirmed 404, never a timeout or malformed response.
    fn lookup(&mut self, path: &str) -> Result<Option<Value>>;
    fn submit(&mut self, request: Particle, exact_envelope: &[u8]) -> Result<Value>;
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub height: u64,
    pub root: Particle,
    pub value: Value,
}
fn derived_request(envelope: &SignedAction) -> Result<Particle> {
    let (network, subject) = native_context(envelope)?;
    Ok(hash(
        &serde_json::to_vec(&(
            "neuron/native-request/1",
            network,
            subject,
            envelope.action.request,
        ))
        .map_err(err)?,
    ))
}
fn native_context(envelope: &SignedAction) -> Result<(Particle, Particle)> {
    envelope.validate().map_err(err)?;
    let subject = envelope
        .action
        .context
        .subject
        .native()
        .ok_or("unsupported native subject")?;
    let NetworkRef::Native(network) = envelope.action.context.network else {
        return Err("unsupported native network".into());
    };
    if !matches!(
        envelope.action.kind.as_str(),
        "native/signal" | "native/pay"
    ) || !mudra::neuron::verify_statement(
        subject,
        super::dispatch::statement(&envelope.action)?,
        &envelope.evidence,
    ) {
        return Err("unsupported or invalid signed native action".into());
    }
    if envelope.action.kind == "native/signal" {
        let signal = foculus::signal_codec::decode_signal(&envelope.action.payload).map_err(err)?;
        if signal.neuron != subject || signal.network != network {
            return Err("signal context differs".into());
        }
    } else {
        let pay: Pay = serde_json::from_slice(&envelope.action.payload).map_err(err)?;
        if pay.amount == 0 || serde_json::to_vec(&pay).map_err(err)? != envelope.action.payload {
            return Err("noncanonical payment".into());
        }
    }
    Ok((network, subject))
}
fn receipt(envelope: &SignedAction, value: &Value) -> Result<Option<Accepted>> {
    let (network, subject) = native_context(envelope)?;
    let request = derived_request(envelope)?;
    if serde_json::to_vec(value).map_err(err)?.len() > 1024 * 1024
        || value["schema"] != "neuron/native-receipt/1"
        || value["profile"] != PROFILE
        || value["network"] != hex(&network)
        || value["subject"] != hex(&subject)
        || value["request"] != hex(&envelope.action.request)
        || value["native_request"] != hex(&request)
        || value["envelope"] != hex(&hash(&envelope.encode().map_err(err)?))
    {
        return Err("uncorrelated native receipt".into());
    }
    match value["state"].as_str() {
        Some("prepared") if value["receipt"].is_null() => Ok(None),
        Some("accepted") => {
            let inner = &value["receipt"];
            if inner["ok"] != true
                || inner["request_id"] != hex(&request)
                || inner["applied"].as_u64() != Some(1)
            {
                return Err("invalid inner native receipt".into());
            }
            let height = inner["height"].as_u64().ok_or("missing accepted height")?;
            let root = parse_id(inner["root"].as_str().ok_or("missing accepted root")?)?;
            Ok(Some(Accepted {
                height,
                root,
                value: value.clone(),
            }))
        }
        _ => Err("invalid native receipt state".into()),
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pay {
    to: Particle,
    amount: u64,
}
impl Registry {
    pub fn prepare_native_pay(
        &self,
        key: &VaultKey,
        binding: Particle,
        revision: u64,
        request: Particle,
        to: Particle,
        amount: u64,
    ) -> Result<PendingAction> {
        if amount == 0 {
            return Err("payment must be positive".into());
        }
        if self
            .robot()?
            .attachment(binding)
            .ok_or("missing binding")?
            .binding
            .revision
            != revision
        {
            return Err("stale selected binding".into());
        }
        let action = self.admit(
            request,
            binding,
            "native/pay",
            serde_json::to_vec(&Pay { to, amount }).map_err(err)?,
        )?;
        if action.context.binding_revision != revision {
            return Err("binding changed during admission".into());
        }
        self.dispatch(&action, key, |_, _| ())?;
        Ok(action)
    }
    pub fn native_envelope(&self, request: Particle) -> Result<SignedAction> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        envelope(&graph, request)
    }
    /// Lookup is read-only even after revocation. POST retains the original grant.
    pub fn deliver_native(
        &self,
        request: Particle,
        key: Option<&VaultKey>,
        network: Particle,
        transport: &mut impl Transport,
    ) -> Result<Accepted> {
        let envelope = self.native_envelope(request)?;
        let (bound, subject) = native_context(&envelope)?;
        if bound != network {
            return Err("destination differs from action network".into());
        }
        if let Some(accepted) = self.native_receipt(request)? {
            return Ok(accepted);
        }
        verify_capabilities(&transport.capabilities()?, network)?;
        let path = format!("/v3/receipt/{}/{}", hex(&subject), hex(&request));
        if let Some(value) = transport.lookup(&path)? {
            if let Some(accepted) = receipt(&envelope, &value)? {
                self.record_native_receipt(request, &value)?;
                return Ok(accepted);
            }
        }
        let value = {
            let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
            let (_, robot) = current(&graph)?;
            let attachment = robot
                .attachment(envelope.action.attachment)
                .ok_or("missing binding")?;
            let key = key.ok_or("custody unavailable; unresolved action retained")?;
            if envelope.action.context != super::dispatch::context(attachment)?
                || attachment.key_ref.as_deref() != Some(key.locator())
                || subject != key.subject()
            {
                return Err("current binding grant denies native transmission".into());
            }
            // The explicit destination contract, not the historical Dispatch record,
            // permits repeating these exact bytes. No generic executor token is minted.
            transport.submit(request, &envelope.encode().map_err(err)?)?
        };
        let accepted =
            receipt(&envelope, &value)?.ok_or("endpoint has not accepted the prepared action")?;
        self.record_native_receipt(request, &value)?;
        Ok(accepted)
    }
}
fn envelope(graph: &ApplicationGraph, request: Particle) -> Result<SignedAction> {
    let head = graph
        .resolve(
            &namespace(),
            &super::dispatch::request_key("cyb/robot-dispatch/1", request)?,
        )
        .map_err(err)?
        .ok_or("missing signed dispatch")?;
    let Command::Dispatch { action, evidence } = read(graph, head)?.command else {
        return Err("invalid dispatch record".into());
    };
    if action.request != request {
        return Err("dispatch request mismatch".into());
    }
    let envelope = SignedAction::new(action, evidence).map_err(err)?;
    native_context(&envelope)?;
    Ok(envelope)
}
