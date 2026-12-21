# Subject-scoped private vault

Status: accepted. The robot has no vault root identity. A native subject owns
one private vault across its attached networks; opening it is separately gated
by the exact current controlled binding. Foreign/watch-only/disabled bindings do
not borrow another subject's local mnemonic.

The local mnemonic profile retains `SHA256("cyb-vault-v1" || BIP39 seed)` and the
CYBVLT1 XChaCha20-Poly1305 bytes. Derivation verifies the mnemonic's original
compressed-key native ID against the selected subject. Keys and decrypted data
remain inside custody/host operations and zeroize on drop. Every new encryption
uses 24 fresh random nonce bytes. Vault plaintext is never a graph action payload,
text particle, log message or runtime checkpoint. Registry actions record only
operation kinds and non-secret result status.

Ciphertext lives in a subject-qualified ApplicationGraph namespace in the same
local BBG database. Updates use expected-head CAS and immutable request receipts;
conflict or a lost result never authorizes a blind overwrite. At most 4096 unique
named entries, 128-byte names/kinds, 64 KiB per value and 8 MiB encoded ciphertext
are accepted. A malformed/oversized store errors without returning an empty vault.
Encrypted historical revisions remain graph data; Log only projects permitted
metadata. Native/public history export does not project vault blobs.

Legacy `~/cyb/vault.enc` belongs to the identity derived from the retained
`~/cyb/mnemonic`, independent of current UI selection. Import decrypts and
validates it with that exact key before publishing the original encrypted bytes.
The source file is then retired through LegacyFile; its exact bytes remain under
`vault.enc/source`. A deterministic receipt resumes the copy/retire boundary.
An existing target without that receipt conflicts; a retired source with missing
target cannot initialize an empty vault. No plaintext export or re-encryption is
needed to migrate the first revision. An already running uncooperative legacy
process must be stopped before retiring its writer path.

The GUI clears decrypted rows and rendered plaintext on exit or binding changes.
Reveal/copy/add/remove require the current grant and retain their captured
subject. Secret commands are intercepted before echo/logging. Clipboard cleanup
retains its timeout across navigation, clears only its own unchanged payload,
and zeroizes the retained comparison copy. The identity-seed row, if shown, must
come from the selected custody locator under the same grant; no ambient file.

Private money notes use encrypted vault records through the owning wallet
adapter; an in-memory wallet cache is not persistence. Implementations must prove
round-trip recovery and spend/nullifier handling before claiming note durability.
