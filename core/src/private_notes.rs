//! Encrypted owned notes and local payment recovery. Host callers hold the
//! current Registry private-access guard throughout each method; see the spec.
use crate::private_vault::{Entry, PrivateVault, Snapshot};
use crate::{BoxMoveRecord, GraphSession, MoneyError, MoneyWallet, PayLeg, PrivateNote};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use zeroize::Zeroizing;
type Id = [u8; 32];
type Result<T> = std::result::Result<T, String>;
pub const MAX_NOTES: usize = 32;
pub const MAX_RECEIPTS: usize = 64;
pub const MAX_CATALOG: usize = 64 * 1024;
const KIND: &str = "cyb/private-notes/1";
fn hash(bytes: &[u8]) -> Id {
    crate::robot::host::text_id(bytes)
}
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub enum Status {
    Imported,
    Pending,
    Committed,
    NotCommitted,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    request: Id,
    input: Id,
    status: Status,
    signal: Option<Id>,
    step: u64,
    note: Option<Id>,
    nullifier: Option<Id>,
    change: Option<PrivateNote>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    subject: Id,
    network: Id,
    notes: Vec<PrivateNote>,
    receipts: Vec<Receipt>,
}
#[derive(Serialize)]
pub struct View {
    pub available: Vec<Id>,
    pub receipts: Vec<ReceiptView>,
}
#[derive(Serialize)]
pub struct ReceiptView {
    pub request: Id,
    pub signal: Option<Id>,
    pub status: Status,
}
pub struct PrivateNotes {
    vault: PrivateVault,
    snapshot: Snapshot,
    state: State,
    #[cfg(test)]
    fault: Option<Fault>,
}
#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    BeforePrepare,
    AfterPrepare,
    AfterCommit,
}
impl PrivateNotes {
    /// Custody codec only; authority is the surrounding captured host operation.
    pub fn open(vault: &PrivateVault, subject: Id, network: Id) -> Result<Self> {
        let vault = vault.wallet(subject, network)?;
        let snapshot = vault.load()?;
        let state = if snapshot.entries.is_empty() {
            if snapshot.head.is_some() {
                return Err("empty persisted private note catalog".into());
            }
            State {
                version: 1,
                subject,
                network,
                notes: vec![],
                receipts: vec![],
            }
        } else {
            if snapshot.entries.len() != 1
                || snapshot.entries[0].kind != KIND
                || snapshot.entries[0].name != "catalog"
            {
                return Err("invalid private note catalog entry".into());
            }
            serde_json::from_str(&snapshot.entries[0].value)
                .map_err(|_| "invalid private note catalog")?
        };
        validate(&state)?;
        if state.subject != subject || state.network != network {
            return Err("private note ownership scope mismatch".into());
        }
        Ok(Self {
            vault,
            snapshot,
            state,
            #[cfg(test)]
            fault: None,
        })
    }
    pub fn view(&self) -> View {
        View {
            available: self
                .state
                .notes
                .iter()
                .filter(|n| !self.locked(n.commitment))
                .map(|n| n.commitment)
                .collect(),
            receipts: self
                .state
                .receipts
                .iter()
                .map(|r| ReceiptView {
                    request: r.request,
                    signal: r.signal,
                    status: r.status.clone(),
                })
                .collect(),
        }
    }
    fn locked(&self, note: Id) -> bool {
        self.state
            .receipts
            .iter()
            .any(|r| r.status == Status::Pending && r.note == Some(note))
    }
    fn session(&self) -> Result<GraphSession> {
        GraphSession::from_database(self.vault.database()).map_err(error)
    }
    fn save(&mut self, request: Id, state: State) -> Result<()> {
        validate(&state)?;
        let value = Zeroizing::new(
            serde_json::to_string(&state).map_err(|_| "private note encoding failed")?,
        );
        if value.len() > MAX_CATALOG {
            return Err("private note byte limit".into());
        }
        let mut snapshot = Snapshot {
            head: self.snapshot.head,
            entries: vec![Entry {
                name: "catalog".into(),
                kind: KIND.into(),
                value: value.to_string(),
                created: 0,
            }],
        };
        let head = self.vault.save(request, &snapshot)?;
        snapshot.head = Some(head);
        self.snapshot = snapshot;
        self.state = state;
        Ok(())
    }
    /// Explicit import from a live old wallet or bounded private input. Exact
    /// retry returns the old receipt; spent/nullifier collisions are rejected.
    pub fn import(&mut self, request: Id, notes: &[PrivateNote]) -> Result<()> {
        if notes.is_empty() || notes.len() > MAX_NOTES {
            return Err("private note import count".into());
        }
        let bytes = Zeroizing::new(
            serde_json::to_vec(&(KIND, "import", notes))
                .map_err(|_| "private note encoding failed")?,
        );
        let input = hash(&bytes);
        if let Some(r) = self.state.receipts.iter().find(|r| r.request == request) {
            return if r.input == input && r.status == Status::Imported {
                Ok(())
            } else {
                Err("private note request conflict".into())
            };
        }
        let session = self.session()?;
        let mut next = self.state.clone();
        for note in notes {
            if session
                .graph()
                .bbg
                .state
                .nullifiers
                .contains(&MoneyWallet::nullifier(&note.secret, note.nonce))
            {
                return Err("cannot import a spent note".into());
            }
            if let Some(old) = next.notes.iter().find(|n| n.commitment == note.commitment) {
                if old != note {
                    return Err("private note commitment conflict".into());
                }
            } else {
                next.notes.push(note.clone());
            }
        }
        next.receipts.push(Receipt {
            request,
            input,
            status: Status::Imported,
            signal: None,
            step: 0,
            note: None,
            nullifier: None,
            change: None,
        });
        self.save(phase(request, b"import"), next)
    }
    pub fn spend(&mut self, request: Id, commitment: Id, to: Id, amount: u64) -> Result<Id> {
        let input =
            hash(&serde_json::to_vec(&(KIND, "spend", commitment, to, amount)).map_err(error)?);
        if let Some(r) = self.state.receipts.iter().find(|r| r.request == request) {
            if r.input != input {
                return Err("private note request conflict".into());
            }
            return match r.status {
                Status::Committed => r.signal.ok_or("missing committed signal".into()),
                Status::Pending => {
                    Err("private spend outcome unresolved; reconcile the original request".into())
                }
                _ => Err("private spend did not commit; a new explicit request is required".into()),
            };
        }
        if self.locked(commitment) {
            return Err("note is held by an unresolved attempt".into());
        }
        let note = self
            .state
            .notes
            .iter()
            .find(|n| n.commitment == commitment)
            .ok_or("owned note not found")?
            .clone();
        if amount == 0 || amount > note.amount {
            return Err("invalid private spend amount".into());
        }
        let nullifier = MoneyWallet::nullifier(&note.secret, note.nonce);
        let change = if note.amount > amount {
            let nonce = note
                .nonce
                .checked_add(1)
                .ok_or("private note nonce exhausted")?;
            let amount = note.amount - amount;
            let commitment = MoneyWallet::note_commitment(&note.secret, nonce, amount, &note.token);
            Some(PrivateNote {
                secret: note.secret,
                nonce,
                amount,
                token: note.token,
                commitment,
            })
        } else {
            None
        };
        let mut session = self.session()?;
        if session.graph().bbg.state.nullifiers.contains(&nullifier) {
            return Err("private note nullifier is already spent".into());
        }
        if let Some(change) = &change {
            let next_nullifier = MoneyWallet::nullifier(&change.secret, change.nonce);
            if session
                .graph()
                .bbg
                .state
                .nullifiers
                .contains(&next_nullifier)
                || self
                    .state
                    .notes
                    .iter()
                    .any(|n| MoneyWallet::nullifier(&n.secret, n.nonce) == next_nullifier)
            {
                return Err("private change nonce is already used".into());
            }
        }
        let mut next = self.state.clone();
        next.receipts.push(Receipt {
            request,
            input,
            status: Status::Pending,
            signal: Some([0; 32]),
            step: 0,
            note: Some(commitment),
            nullifier: Some(nullifier),
            change: change.clone(),
        });
        // Reserve the worst-case terminal encoding before the effect.
        let mut terminal = next.clone();
        terminal.notes.retain(|n| n.commitment != commitment);
        if let Some(change) = &change {
            terminal.notes.push(change.clone());
        }
        let last = terminal.receipts.last_mut().unwrap();
        last.status = Status::NotCommitted;
        last.signal = Some([255; 32]);
        last.step = u64::MAX;
        for candidate in [&next, &terminal] {
            validate(candidate)?;
            let encoded = Zeroizing::new(
                serde_json::to_vec(candidate).map_err(|_| "private note encoding failed")?,
            );
            if encoded.len() + 256 > MAX_CATALOG {
                return Err("private note byte limit".into());
            }
        }
        let mut wallet = MoneyWallet::restore(self.state.subject, &session)
            .map_err(error)?
            .with_network(self.state.network);
        let moves = [BoxMoveRecord {
            nullifier,
            commitment: change.as_ref().map(|n| (n.commitment, n.amount)),
        }];
        wallet
            .pay_prepared(
                &mut session,
                &[PayLeg {
                    from: self.state.subject,
                    to,
                    token: note.token,
                    amount,
                    valence: 0,
                }],
                &moves,
                |signal| {
                    let r = next.receipts.last_mut().unwrap();
                    r.signal = Some(signal.content_id());
                    r.step = signal.step;
                    #[cfg(test)]
                    if self.fault == Some(Fault::BeforePrepare) {
                        return Err(MoneyError::PrivateStorage(
                            "fixture before preparation".into(),
                        ));
                    }
                    self.save(phase(request, b"prepare"), next)
                        .map_err(MoneyError::PrivateStorage)?;
                    #[cfg(test)]
                    if self.fault == Some(Fault::AfterPrepare) {
                        return Err(MoneyError::PrivateStorage(
                            "fixture after preparation".into(),
                        ));
                    }
                    Ok(())
                },
            )
            .map_err(error)?;
        #[cfg(test)]
        if self.fault == Some(Fault::AfterCommit) {
            return Err("fixture lost payment return".into());
        }
        self.reconcile(request)?;
        self.state
            .receipts
            .iter()
            .find(|r| r.request == request && r.status == Status::Committed)
            .and_then(|r| r.signal)
            .ok_or("payment receipt was not committed".into())
    }
    /// Read the sole local coordinator after a stopped attempt; never calls pay.
    pub fn reconcile(&mut self, request: Id) -> Result<Status> {
        let index = self
            .state
            .receipts
            .iter()
            .position(|r| r.request == request)
            .ok_or("private note request not found")?;
        let r = &self.state.receipts[index];
        if r.status != Status::Pending {
            return Ok(r.status.clone());
        }
        let session = self.session()?;
        let committed = session
            .graph()
            .chains
            .get(&self.state.subject)
            .and_then(|c| c.entries.get(&r.step))
            .is_some_and(|signal| {
                Some(signal.content_id()) == r.signal
                    && signal.network == self.state.network
                    && signal
                        .box_moves
                        .iter()
                        .any(|m| Some(m.nullifier) == r.nullifier)
            });
        let mut next = self.state.clone();
        if committed {
            next.notes.retain(|n| Some(n.commitment) != r.note);
            if let Some(change) = &r.change {
                next.notes.push(change.clone());
            }
            next.receipts[index].status = Status::Committed;
        } else {
            if session
                .graph()
                .bbg
                .state
                .nullifiers
                .contains(&r.nullifier.ok_or("missing private nullifier")?)
            {
                return Err(
                    "private nullifier spent by a different signal; retained for reconciliation"
                        .into(),
                );
            }
            next.receipts[index].status = Status::NotCommitted;
        }
        let status = next.receipts[index].status.clone();
        self.save(phase(request, b"resolve"), next)?;
        Ok(status)
    }
}
fn phase(request: Id, stage: &[u8]) -> Id {
    hash(&[KIND.as_bytes(), &request, stage].concat())
}
fn validate(state: &State) -> Result<()> {
    if state.version != 1 || state.notes.len() > MAX_NOTES || state.receipts.len() > MAX_RECEIPTS {
        return Err("private note version/count limit".into());
    }
    let mut notes = BTreeSet::new();
    let mut nullifiers = BTreeSet::new();
    for note in &state.notes {
        valid_note(note)?;
        if !notes.insert(note.commitment)
            || !nullifiers.insert(MoneyWallet::nullifier(&note.secret, note.nonce))
        {
            return Err("duplicate private note or nonce".into());
        }
    }
    let mut requests = BTreeSet::new();
    let mut held = BTreeSet::new();
    for r in &state.receipts {
        if !requests.insert(r.request) {
            return Err("duplicate private note request".into());
        }
        if let Some(change) = &r.change {
            valid_note(change)?;
        }
        if r.status == Status::Imported {
            if r.signal.is_some()
                || r.note.is_some()
                || r.nullifier.is_some()
                || r.change.is_some()
                || r.step != 0
            {
                return Err("invalid import receipt".into());
            }
        } else if r.signal.is_none() || r.note.is_none() || r.nullifier.is_none() {
            return Err("incomplete private spend receipt".into());
        }
        if r.status == Status::Pending {
            if !notes.contains(&r.note.unwrap()) || !held.insert(r.note.unwrap()) {
                return Err("invalid private note hold".into());
            }
            let original = state
                .notes
                .iter()
                .find(|n| Some(n.commitment) == r.note)
                .unwrap();
            if Some(MoneyWallet::nullifier(&original.secret, original.nonce)) != r.nullifier {
                return Err("private hold nullifier mismatch".into());
            }
            if let Some(change) = &r.change {
                if change.secret != original.secret
                    || Some(change.nonce) != original.nonce.checked_add(1)
                    || change.token != original.token
                    || change.amount >= original.amount
                {
                    return Err("invalid private note change".into());
                }
            }
        }
    }
    Ok(())
}
fn valid_note(note: &PrivateNote) -> Result<()> {
    if note.amount == 0
        || MoneyWallet::note_commitment(&note.secret, note.nonce, note.amount, &note.token)
            != note.commitment
    {
        return Err("invalid private note commitment".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::robot::{self, BindingState, NetworkRef, Registry};
    struct Fixture {
        dir: tempfile::TempDir,
        subject: Id,
        attachment: Id,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let key = robot::custody::create(&dir.path().join("key")).unwrap();
            let subject = key.handle.subject();
            let mut session = GraphSession::open(dir.path().join("graph")).unwrap();
            let registry = Registry::from_database(session.database()).unwrap();
            registry
                .attach(
                    [1; 32],
                    NetworkRef::Native([1; 32]),
                    [8; 32],
                    &key.handle,
                    vec!["body".into()],
                    None,
                )
                .unwrap();
            let attachment = robot::binding_id(
                &robot::SubjectRef::Native(subject),
                &NetworkRef::Native([1; 32]),
            )
            .unwrap();
            MoneyWallet::new(subject)
                .with_network([1; 32])
                .fund_for_test(&mut session, [3; 32], 100)
                .unwrap();
            Self {
                dir,
                subject,
                attachment,
            }
        }
        fn session(&self) -> GraphSession {
            GraphSession::open(self.dir.path().join("graph")).unwrap()
        }
        fn note(&self) -> PrivateNote {
            let mut wallet = MoneyWallet::new(self.subject);
            wallet.mint_private_note([3; 32], 40, *b"private-note-secret-canary-12345", 7)
        }
    }
    fn access<T>(
        f: &Fixture,
        request: u8,
        run: impl FnOnce(&PrivateVault) -> Result<T>,
    ) -> Result<T> {
        let session = f.session();
        let registry = Registry::from_database(session.database()).unwrap();
        let key = robot::custody::load(&f.dir.path().join("key")).unwrap();
        registry.private_access(
            [request; 32],
            f.attachment,
            0,
            &key.handle,
            "wallet-write",
            run,
        )
    }
    #[test]
    fn actual_private_spend_reopens_change_and_exact_receipt_without_repayment() {
        let f = Fixture::new();
        let note = f.note();
        access(&f, 2, |vault| {
            let mut notes = PrivateNotes::open(vault, f.subject, [1; 32])?;
            notes.import([10; 32], &[note.clone()])?;
            assert_eq!(notes.view().available, vec![note.commitment]);
            assert!(PrivateNotes::open(vault, [99; 32], [1; 32]).is_err());
            assert!(
                PrivateNotes::open(vault, f.subject, [2; 32])?
                    .view()
                    .available
                    .is_empty()
            );
            Ok(())
        })
        .unwrap();
        let signal = access(&f, 3, |vault| {
            PrivateNotes::open(vault, f.subject, [1; 32])?.spend(
                [11; 32],
                note.commitment,
                [4; 32],
                15,
            )
        })
        .unwrap();
        access(&f, 4, |vault| {
            let mut notes = PrivateNotes::open(vault, f.subject, [1; 32])?;
            assert_eq!(notes.state.notes.len(), 1);
            assert_eq!(notes.state.notes[0].amount, 25);
            assert_eq!(notes.spend([11; 32], note.commitment, [4; 32], 15)?, signal);
            assert!(notes.spend([11; 32], note.commitment, [4; 32], 16).is_err());
            assert!(notes.spend([12; 32], note.commitment, [4; 32], 15).is_err());
            assert!(notes.import([13; 32], &[note.clone()]).is_err());
            assert!(
                vault.load()?.entries.is_empty(),
                "password vault was not repurposed"
            );
            let graph =
                cybergraph::application::ApplicationGraph::from_database(notes.vault.database());
            let ciphertext = graph
                .get(&notes.snapshot.head.unwrap().commit)
                .map_err(error)?
                .unwrap();
            assert!(!ciphertext.bytes().windows(32).any(|b| b == note.secret));
            Ok(())
        })
        .unwrap();
        let session = f.session();
        let chain = &session.graph().chains[&f.subject];
        assert_eq!(chain.entries.len(), 1);
        let registry = Registry::from_database(session.database()).unwrap();
        let mut cursor = None;
        loop {
            let (next, actions) = registry.actions(cursor).unwrap();
            if next == cursor {
                break;
            }
            cursor = next;
            for a in actions {
                assert_eq!(a.payload, b"wallet-write");
            }
        }
    }
    #[test]
    fn crash_before_prepare_after_prepare_and_after_payment_never_reexecutes_an_unknown_spend() {
        for fault in [
            Fault::BeforePrepare,
            Fault::AfterPrepare,
            Fault::AfterCommit,
        ] {
            let f = Fixture::new();
            let note = f.note();
            access(&f, 2, |vault| {
                PrivateNotes::open(vault, f.subject, [1; 32])?.import([10; 32], &[note.clone()])
            })
            .unwrap();
            assert!(
                access(&f, 3, |vault| {
                    let mut notes = PrivateNotes::open(vault, f.subject, [1; 32])?;
                    notes.fault = Some(fault);
                    notes.spend([11; 32], note.commitment, [4; 32], 15)
                })
                .is_err()
            );
            access(&f, 4, |vault| {
                let mut notes = PrivateNotes::open(vault, f.subject, [1; 32])?;
                if fault == Fault::BeforePrepare {
                    assert_eq!(notes.view().available, vec![note.commitment]);
                    assert_eq!(notes.state.receipts.len(), 1);
                } else {
                    assert!(notes.view().available.is_empty());
                    assert!(notes.spend([11; 32], note.commitment, [4; 32], 15).is_err());
                    let expected = if fault == Fault::AfterCommit {
                        Status::Committed
                    } else {
                        Status::NotCommitted
                    };
                    assert_eq!(notes.reconcile([11; 32])?, expected);
                    assert_eq!(notes.reconcile([11; 32])?, expected);
                    assert_eq!(
                        notes.state.notes[0].amount,
                        if fault == Fault::AfterCommit { 25 } else { 40 }
                    );
                    if fault == Fault::AfterPrepare {
                        assert!(notes.spend([11; 32], note.commitment, [4; 32], 15).is_err());
                    }
                }
                Ok(())
            })
            .unwrap();
            let session = f.session();
            let count = session
                .graph()
                .chains
                .get(&f.subject)
                .map_or(0, |c| c.entries.len());
            assert_eq!(count, if fault == Fault::AfterCommit { 1 } else { 0 });
        }
    }
    #[test]
    fn malformed_duplicate_capacity_stale_snapshot_and_revocation_preserve_the_catalog() {
        let f = Fixture::new();
        let note = f.note();
        access(&f, 2, |vault| {
            let mut a = PrivateNotes::open(vault, f.subject, [1; 32])?;
            let mut stale = PrivateNotes::open(vault, f.subject, [1; 32])?;
            let mut bad = note.clone();
            bad.amount += 1;
            assert!(a.import([10; 32], &[bad]).is_err());
            a.import([10; 32], &[note.clone()])?;
            assert!(stale.import([11; 32], &[note.clone()]).is_err());
            let mut alias = note.clone();
            alias.amount = 20;
            alias.commitment = MoneyWallet::note_commitment(
                &alias.secret,
                alias.nonce,
                alias.amount,
                &alias.token,
            );
            assert!(a.import([12; 32], &[alias]).is_err());
            for n in 0..MAX_RECEIPTS - 1 {
                a.import(hash(&(n as u64).to_le_bytes()), &[note.clone()])?;
            }
            assert!(a.spend([13; 32], note.commitment, [4; 32], 15).is_err());
            assert_eq!(a.state.notes[0], note);
            Ok(())
        })
        .unwrap();
        {
            let session = f.session();
            let registry = Registry::from_database(session.database()).unwrap();
            registry
                .set_state([30; 32], f.attachment, 0, BindingState::Revoked)
                .unwrap();
        }
        assert!(access::<()>(&f, 3, |_| panic!("revoked private key access")).is_err());
    }
}
