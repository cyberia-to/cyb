# GraphSession

GraphSession owns a local view of many neuron chains. It has no signing key or
subject identity. Its durable backend is cybergraph::native::NativeNode over the
same cloneable BBG Database used by application namespaces (including neuron).
One live native coordinator owns a database; shared callers serialize access.
The graph is exposed read-only. All mutations cross the coordinator's atomic
publication boundary. Storage failures propagate; opening never silently falls
back to ephemeral state. Ephemeral sessions are explicitly disposable.

`open(path)` opens a database directory. A legacy signal-log file at that path
is imported strictly into an adjacent `.bbg` directory. After durable acceptance,
the old append-file path becomes a retirement directory containing its original
byte-identical `source` and manifest. Subsequent opens verify its digest and use
the adjacent database. A missing retired target requires explicit recovery.
Malformed, truncated or noncontiguous logs fail before activation. An interrupted
import resumes only from the identical source. Old writers cannot update the
database or reopen the retired path as an append file; a changed retained source
fails closed. The host must stop old writers before import, since advisory file
locks cannot revoke an already-open uncooperative descriptor. Atomic no-replace
renames and durable staging resume interrupted file retirement; see
[the owner contract](../../cybergraph/specs/legacy-file-retirement.md). Native global signal
positions replace legacy per-neuron collisions; original frames remain history.

Signal receive distinguishes exact duplicate from malformed data, gap and
equivocation. A batch is decoded completely before applying any signal. For a
valid batch, each successful prefix commit is durable; an error reports the
prefix length and can be retried without double application. Signal snapshots
are transport views of chains; full database/history exports include local
economic receipts and application data.

`snapshot` emits a bounded `CGVIEW\x01` signal view: repeated little-endian u32
length plus canonical CGOP event batches (at most 64 signals per batch). Complete
signal encoding preserves network and proof bytes. `absorb` accepts this view or
strict legacy tape. It rejects local credit/intent operations in a signal view;
funding cannot enter through gossip. Encoding and decoding report size errors.

Local bootstrap funding and verified wallet settlement use typed local credit
events through NativeNode, with a bound reason/request key. These are trusted
host operations in the existing unsigned local execution profile; they do not
assert network issuance authority or monetary consensus. They never arrive from
the legacy signal/intent wire decoder. A settlement retry cannot mint twice.
Advancing an empty local block publishes an empty signal for the selected neuron.
Neither wallet nor UI mutates BBG maps directly.

Public balance queries explicitly request the complete public balance table.
Verification pins tip root, owner, token and both limbs of the u64 amount.
Private A/N records are never disclosed. Tip trust remains the foculus contract;
a BBG opening establishes membership under the selected root, not consensus.

Wallet restoration reads local credit events from canonical native history,
rebuilds settlement reason deduplication and original mint heights, and keeps
the tok mint projection consistent with successful publication. A failed
publication cannot advance the wallet's mint projection. Bootstrap credit uses
its reserved stable reason and is idempotent per neuron/token. Local private
notes remain vault material; they are absent from graph snapshots.

The explicitly disposable constructor uses a temporary database and drops it
with the session. It exercises the same publication code as persistent sessions.

The session also supplies the shared `cyb/text-archive/1` application projection
through cybergraph TextArchive. `import_texts(path)` validates and imports the
offline legacy JSONL source, then retires its file entry point using the owner
retirement contract. A retired source cannot silently repopulate a missing target
archive. Text observations and native signals retain separate receipts in the
same physical Database; a content storage failure propagates before its caller
reports a completed action requiring those bytes.

Registry's `publish_signal` accepts a complete prepared native Signal for host
adapters that expose token/valence/proof fields. It verifies the captured subject,
network and binding revision (including every link's author) before admission,
then uses the same current-grant dispatch and native coordinator as cast/pay.
Making a prepared Signal is not authorization. Exact retries read the original
admission/attempt and reconcile canonical history; they do not prepare a new
sequence for an existing request.
