# Durable local wallet notes

Status: accepted local GraphSession profile. Notes are private wallet material,
not a second account and not proof of hidden-value ownership. Existing native
payment, commitment and nullifier bytes remain unchanged. A private spend still
moves the public balance in the current local wallet profile; it is not a remote
network settlement or a new privacy protocol.

`PrivateNotes` stores an encrypted, versioned catalog in the common BBG database,
under H(`cyb/private-wallet/1` || native subject || native network). It uses the
existing custody-derived CYBVLT1 cipher through vault; its plaintext explicitly
binds subject and network. The ordinary password vault has a separate head.
No secret, amount, note JSON or private command argument is serialized into the
public Registry action. Host entry requires the exact current captured binding
and existing key through `Registry.private_access` for the whole operation.

Import validates commitments, duplicate nullifiers, ownership scope and size
before saving. The old wallet only held notes in memory: there is no invented
legacy note file or recoverable secret implied by public commitments. A live
legacy caller may explicitly import its owned notes. Existing ciphertext and
history remain readable. Current profile limits are 32 notes, 64 retained
operation receipts and 64 KiB encoded catalog; saturation fails before an effect.

A spend persists its exact public signal content ID, nullifier, original note
and planned change before calling the existing local commit path. The original
note is unavailable while that attempt is pending. The terminal encrypted
snapshot removes it and installs change only after observing that exact signal
in the durable local chain. An exact request retry reads the original result;
a changed request is rejected and an unknown attempt is never executed again.

After a crash, explicit reconciliation compares the pending content ID, subject,
network and nullifier to the current GraphSession. A matching committed signal
finishes the note transition exactly once. If absent, a spent nullifier remains
a conflict; otherwise reconciliation may record local non-commit and release the
note. This negative observation is valid only after reopening the sole local
database writer, with no remote/in-flight submission. It never authorizes remote
retry. A failed encrypted write reports failure and preserves the prepared
attempt; it cannot report a spend as safely reusable.

CLI `notes status`, `notes import FILE`, `notes spend COMMITMENT TO AMOUNT` and
`notes reconcile REQUEST` use this same host boundary. The import file is a
bounded JSON array of owned notes; it is never logged or copied to public graph
content. Status exposes receipt IDs, commitment IDs and pending states, not note
secrets. Existing ordinary wallet APIs remain an explicitly in-memory adapter;
durable product entry points use `PrivateNotes`.
