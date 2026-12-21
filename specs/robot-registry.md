---
title: Robot attachments and immutable action selection
status: accepted
---
# Robot registry

A named robot attaches protocol subjects through explicit bindings. Its local
configuration and navigation IDs name data. They carry no signing identity and
do not create a root neuron. Neuron, network, key custody and device placement are
independent selections. The binding key is `(SubjectRef, NetworkRef)` using the
shared neuron-model definitions. Native IDs and foreign addresses retain their
original bytes and profile; a foreign account is never padded or rehashed into a
native neuron.

## Records and custody

The shared graph stores the robot name/config revision, attachment revisions,
access state, public proof of control, opaque key reference and device references.
It stores no mnemonic, secret scalar or copied vault. Watch-only attachments need
neither a key nor a running program. A native control binding verifies the existing
mudra H(compressed_pubkey) identity and proof over its exact binding statement.
Foreign control requires its own implemented identity profile; unsupported
profiles can still be observed and are rejected for signing.

Binding revisions use CAS and remain retained after detach/revocation. Detach
does not erase graph authorship, balances, progs or task history. Changing a
H(pubkey) key attaches the new subject; it cannot relabel old activity. Two device
references may locate the same subject's work without creating two accounts.

The existing `~/cyb/mnemonic` is imported by deriving the same mudra key and native
ID, preserving the file as vault custody. An unreadable/invalid existing key
cannot trigger replacement or an ephemeral fallback. New key creation is an
explicit operation with exclusive creation and owner-only permissions. Initial
configuration migration never rewrites an existing signed identity or foreign
address. Robot configuration persistence uses the same BBG owner as graph data.

## Admission, UI and dispatch

Selection in the UI chooses the default for future actions. Admission freezes
subject, network, binding revision, prog/invocation when present, policy/grant,
exact payload and caller context. Queued commands and model/tool work retain this
selection when the user switches the UI, changes model/context, or detaches a
different subject. The current ward decision is checked at dispatch, including
revocation of the original binding. A key handle alone grants no permission.

Sigma displays all attached subjects with their networks/access and device
placement. Watch-only selection permits observation and navigation, while writes
fail visibly. Commands can attach, select, suspend, revoke and detach exact
bindings. Program/page navigation uses the typed neuron/prog/particle/view
destination and never creates a key. Compatibility cell URIs require an explicit
resolver and cannot reinterpret an arbitrary old CellId as a signing subject.

## Relay and remote receipts

Relay preserves a complete admitted signal and its author, network, proof, step,
previous hash and payload. It routes by the pinned network, rather than taking
the first configured endpoint. One signal is one relay unit; acknowledging a
subset of links cannot advance its cursor. The cursor is keyed by network and
author and advances only for a correlated accepted receipt. A lost/unknown result
is retained for reconciliation using the destination's idempotency contract.
Endpoint identity is not permission to switch the destination of pending work.

Unsupported remote authentication/proof profiles reject dispatch explicitly.
An HTTP success or returned height is an endpoint receipt; network finality is
reported only when verified by the supported foculus/network contract. Inbound
remote state and balance views retain the subject/network they were requested
for, so a late reply cannot overwrite another selected account's view.

## Acceptance

One robot attaches two keys on two networks, a watch-only account and two devices;
the same native subject may have bindings for multiple compatible networks.
Rename/detach/restart preserve identity and history. A pending action stays with
its original subject/network after selection change; revocation blocks its
dispatch. Wrong-network endpoints, stale binding revisions, forged control
evidence and unsupported foreign signing all fail before external mutation.
Relay retries preserve exact signal bytes and cannot omit links or author proof.

## Local encoding and dispatch profile

`cyb/robot-registry/1` is a bounded canonical JSON Blob in ApplicationGraph,
with previous/request/revision, name, optional selection, and a sorted attachment
list. Every configuration transition retains its predecessor. The binding's key
is H(domain + canonical subject/network); it is a lookup key, never a subject.
Control evidence is an NSIG1 statement produced and verified by neuron-node's
existing native vault adapter. The statement hashes `cyb/robot-control/1` plus
subject, network, policy, key reference and sorted devices. It proves the initial
attachment's key possession; subsequent local access-state transitions are host
configuration, never retroactive signatures. Unsupported foreign control fails.

The host creates one Registry over its shared database and clones its handle.
Its current-grant lock serializes configuration changes against synchronous
external dispatch. A durable fresh request claim binds the complete immutable
ActionContext, operation kind and exact payload before calling an adapter; it is
never reconstructed as permission to rerun after recovery. Two equal requests
cannot both dispatch. Unknown results require inspection/reconciliation. A
configuration CAS checks the latest durable head before claim publication.
Key handles are supplied by the trusted host, matched to the stored locator and
verified subject. Opening raw Database or constructing independent host authority
objects is not a capability given to programs. Distributed writer authority is
outside this local profile and must use the established worker fencing contract.

Bounds are 4096 retained attachments, 256 device labels per attachment, 128 bytes
per label/name, 2048 bytes per key locator, 8 MiB per config record, and 8 MiB per
dispatch payload. No secrets enter the record. Suspended/revoked/detached or
watch-only bindings reject writes; reads preserve their historical records.

### Implemented host/UI contract

The local record field order is `schema, previous, request, revision, command,
robot`. Previous is null or `{index,commit}`. Robot fields are `name, selected,
attachments`; attachments sort by binding lookup key and contain
`id,binding,key_ref,devices,proof`. JSON uses serde's externally tagged identity
and command enums, byte arrays for references, and no unknown fields. All control
proof bytes also exist as immutable Blob content referenced by the binding.
The full record must fit 8 MiB including JSON expansion; payload limits are not
an exemption from that total bound. Readers re-encode to require canonical bytes.

Admission is a durable `Admit` command under the caller's request key. Dispatch
uses a derived request key and records `Dispatch {action,evidence}`. The evidence
signs H(canonical JSON `["cyb/robot-action/1", action]`) via the existing NSIG1
vault profile, binding all context and canonical signal bytes. Exact admission
retry returns the original captured context; changed inputs conflict. Dispatch
requires that exact original admission and the live binding. A derived outcome
request records one immutable Success/Failure; no outcome means unknown.
Unknown native signal publication is resolved by comparing its complete bytes
against native history at the admitted author/step before accepting a result.

Shell commands: `neuron`, `neuron create NAME [NETWORK_HEX]`,
`neuron attach KEY_FILE [NETWORK_HEX]`, `neuron watch SUBJECT_HEX NETWORK_HEX`,
`neuron watch-foreign DOMAIN ADDRESS NETWORK`, `neuron use ATTACHMENT`,
`neuron suspend|resume|revoke|detach ATTACHMENT`, and
`neuron devices ATTACHMENT DEVICE,...`. Selection accepts an unambiguous attachment
prefix of at least 8 hex characters. Native keys default to cybergraph's existing
private-network derivation; public destinations require explicit selection.
Watch-only/foreign selection never installs a fabricated native signing key.
`cy identity create [file]` supplies explicit headless mnemonic creation.

The old name file imports once as graph configuration, retains its original bytes
and retires its writer path through LegacyFile. Later rename does not rewrite the
original or get overwritten by repeated import. Existing mnemonic files remain
custody and are never regenerated after an invalid read. A fresh GUI may have no
attachment; it offers the same commander operations without an invented identity.
Soma's pending question and queued answer/log line retain the captured Identity
revision/network; selecting another attachment does not change their author.

### Native outbox

The native network adapter reuses the stored Dispatch action and NSIG1 evidence,
wrapped in `neuron/signed-action/1`. A fresh payment records its admission and
signed dispatch before entering the network queue. Native signal publication
already supplies that record. Only `native/signal` and `native/pay` enter this
adapter. Generic tool attempts never acquire retransmission permission.

Before a write, the adapter checks a configured 32-byte network ID and the exact
`neuron/signed-native/1` capabilities, then attempts read-only receipt resolution.
If unresolved, it holds the Registry current-grant lock through the bounded HTTP
POST of the original bytes. An unchanged envelope may be retransmitted under
that profile's network/subject/request idempotency contract. A revoked binding
can still resolve historical success, but cannot send. A newer binding revision
cannot inherit permission for the old queued action.

Accepted endpoint receipts are immutable ApplicationGraph Blob records separate
from local publication outcomes. Their namespace is H(canonical JSON
`["cyb/native-delivery/1", network, subject, request]`). Validation binds the
profile, subject, network, request, derived native request, envelope hash and
inner receipt request ID; no HTTP status alone can advance delivery. The result
record retains the complete receipt, not just a height. A conflict is visible.

A scan cursor per binding (therefore subject/network) records the last inspected
Registry history position. One page is at most 64 records. Cursor advancement
checks that every matching native Dispatch crossed by the page has an accepted
receipt; unrelated configuration rows may be skipped. It never seeds from the
old `relayed` high-water file. The old file is retained as migration provenance;
unsigned legacy signals are not automatically authorized by the new registry.

Native endpoint configuration adds explicit `network` and `profile` fields.
Old name/URL-only entries remain read-only until explicitly pinned. Config changes
retire stale probes before updating observations. Late balance replies carry the
query generation and subject/network; switching selection clears the old view.
