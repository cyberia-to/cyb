//! Scoped endpoint balance observations and durable signed payments.
use crate::worlds::{
    body::networks::{self, Endpoint, HttpTransport, NetHub},
    identity::Identity,
};
use bevy::prelude::*;
use cyb_core::robot::{NetworkRef, remote};
use std::sync::{Arc, Mutex};
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    subject: [u8; 32],
    network: NetworkRef,
    attachment: [u8; 32],
    revision: u64,
}
impl Scope {
    fn of(who: &Identity) -> Self {
        Self {
            subject: who.neuron,
            network: who.network.clone(),
            attachment: who.attachment,
            revision: who.revision,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct ChainMoneyState {
    pub balance: u64,
    pub supply: u64,
    pub height: u64,
    pub receipt: String,
    pub error: String,
    pub busy: bool,
    pub version: u64,
    scope: Option<Scope>,
    generation: u64,
}
#[derive(Resource, Clone, Default)]
pub struct ChainMoney(pub Arc<Mutex<ChainMoneyState>>);
impl ChainMoney {
    pub fn snapshot(&self) -> ChainMoneyState {
        self.0.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub fn select(&self, who: Option<&Identity>) {
        let scope = who.map(Scope::of);
        if let Ok(mut s) = self.0.lock() {
            if s.scope != scope {
                *s = ChainMoneyState {
                    scope,
                    version: s.version + 1,
                    generation: s.generation + 1,
                    ..Default::default()
                };
            }
        }
    }
    fn begin(&self, who: &Identity) -> Result<u64, String> {
        let mut s = self.0.lock().map_err(|_| "balance view poisoned")?;
        let scope = Some(Scope::of(who));
        if s.scope != scope {
            *s = ChainMoneyState {
                scope,
                version: s.version + 1,
                generation: s.generation + 1,
                ..Default::default()
            };
        }
        s.generation += 1;
        s.version += 1;
        s.busy = true;
        Ok(s.generation)
    }
    pub fn unavailable(&self, who: &Identity, error: String) {
        self.select(Some(who));
        if let Ok(mut s) = self.0.lock() {
            s.generation += 1;
            s.version += 1;
            s.busy = false;
            s.error = error;
        }
    }
    pub fn refresh(&self, endpoint: Endpoint, who: Identity) {
        let Ok(generation) = self.begin(&who) else {
            return;
        };
        let me = self.clone();
        std::thread::Builder::new()
            .name("sigma-balance".into())
            .spawn(move || {
                let result = read_balance(&endpoint, who.neuron);
                me.finish(generation, |s| match result {
                    Ok((balance, supply, height)) => {
                        s.balance = balance;
                        s.supply = supply;
                        s.height = height;
                        s.error.clear();
                    }
                    Err(e) => s.error = e,
                });
            })
            .expect("spawn sigma-balance");
    }
    /// Called on the command boundary: selection and exact payment are durable
    /// before the background transport begins. Failure retains the outbox entry.
    pub fn pay(
        &self,
        endpoint: Endpoint,
        who: Identity,
        shared: &crate::worlds::SharedGraphSession,
        to: String,
        amount: u64,
    ) -> Result<[u8; 32], String> {
        if who.network != NetworkRef::Native(endpoint.network) {
            return Err("payment endpoint differs from selected network".into());
        }
        // The shared local graph can contain several networks. Its aggregate
        // native ledger is never evidence of funds on this particular endpoint.
        let observed = self.snapshot();
        if observed.scope != Some(Scope::of(&who)) || observed.busy || !observed.error.is_empty() {
            return Err("refresh the selected network balance before paying".into());
        }
        if observed.balance < amount {
            return Err("insufficient observed balance on the selected network".into());
        }
        let recipient = remote::parse_id(&to)?;
        let request = who.prepare_pay(shared, recipient, amount)?;
        let generation = self.begin(&who)?;
        let me = self.clone();
        std::thread::Builder::new()
            .name("sigma-pay".into())
            .spawn(move || {
                let mut transport = HttpTransport::new(endpoint.clone());
                let result = who.deliver_native(request, endpoint.network, &mut transport);
                // This read cannot reselect an account: the generation check below
                // drops it if the user has switched while the payment was in flight.
                let balance = if result.is_ok() {
                    read_balance(&endpoint, who.neuron).ok()
                } else {
                    None
                };
                me.finish(generation, |s| match result {
                    Ok(receipt) => {
                        s.receipt = format!(
                            "endpoint accepted {amount} to {} at h={} {}; request {}",
                            &to[..8],
                            receipt.height,
                            &remote::hex(&receipt.root)[..8],
                            remote::hex(&request)
                        );
                        s.error.clear();
                        if let Some((balance, supply, height)) = balance {
                            s.balance = balance;
                            s.supply = supply;
                            s.height = height;
                        }
                    }
                    Err(e) => s.error = format!("{e}; retained request {}", remote::hex(&request)),
                });
            })
            .map_err(|e| {
                format!(
                    "request {} retained; worker failed: {e}",
                    remote::hex(&request)
                )
            })?;
        Ok(request)
    }
    fn finish(&self, generation: u64, update: impl FnOnce(&mut ChainMoneyState)) {
        if let Ok(mut s) = self.0.lock() {
            if s.generation != generation {
                return;
            }
            s.busy = false;
            s.version += 1;
            update(&mut s);
        }
    }
}
fn read_balance(endpoint: &Endpoint, subject: [u8; 32]) -> Result<(u64, u64, u64), String> {
    HttpTransport::new(endpoint.clone()).verify()?;
    let mut r = networks::agent_quick()
        .get(&format!(
            "{}/balance/{}",
            endpoint.url,
            remote::hex(&subject)
        ))
        .call()
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("balance refused: {}", r.status()));
    }
    let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    parse_balance(&body, subject)
}
fn parse_balance(body: &str, subject: [u8; 32]) -> Result<(u64, u64, u64), String> {
    let field = |key: &str| -> Result<&str, String> {
        let mut values = body
            .lines()
            .filter_map(|l| l.split_once(':'))
            .filter(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim());
        let value = values
            .next()
            .ok_or_else(|| format!("balance missing {key}"))?;
        if values.next().is_some() {
            return Err(format!("duplicate balance {key}"));
        }
        Ok(value)
    };
    if field("neuron")? != remote::hex(&subject) {
        return Err("balance subject differs from query".into());
    }
    let number = |key| {
        field(key)?
            .parse::<u64>()
            .map_err(|_| format!("invalid balance {key}"))
    };
    Ok((number("balance")?, number("supply")?, number("height")?))
}
pub fn neuron_hex(who: &Identity) -> String {
    remote::hex(&who.neuron)
}
pub fn chain_endpoint(hub: &NetHub, who: &Identity) -> Result<Endpoint, String> {
    hub.endpoint(&who.network)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_observation_cannot_replace_a_new_selection() {
        let money = ChainMoney::default();
        {
            let mut s = money.0.lock().unwrap();
            s.generation = 2;
            s.balance = 7;
        }
        money.finish(1, |s| s.balance = 99);
        assert_eq!(money.snapshot().balance, 7);
        money.finish(2, |s| s.balance = 8);
        assert_eq!(money.snapshot().balance, 8);
        let body = format!(
            "neuron: {}\nbalance: 4\nsupply: 8\nheight: 2\n",
            remote::hex(&[1; 32])
        );
        assert_eq!(parse_balance(&body, [1; 32]).unwrap(), (4, 8, 2));
        assert!(parse_balance(&body, [2; 32]).is_err());
        assert!(parse_balance(&format!("{body}balance: 0\n"), [1; 32]).is_err());
    }
}
