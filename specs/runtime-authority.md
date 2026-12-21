# Robot attachment to neuron execution authority

Status: accepted local native adapter. A runtime authority is an opaque capture
of an existing controlled attachment, matching custody locator, binding revision,
network, device and explicitly bounded runtime policy (epoch, allowed acts/progs).
It has no new identity or key. Construction and every authorization re-read the
same Registry under its Database-scoped application coordination lock.

`neuron_engine::Authority::authorize` signs the unchanged canonical statement
through the captured vault. `with_current` holds the Registry guard through the
engine publication/fresh worker claim and synchronous physical host callback.
Independent Registry objects over the same Database share this guard. Device
removal, revision change, suspension, revocation, mismatched network, act or prog
scope deny before the handoff. Changing the UI selection alone does not change
an already captured authority.

The runtime policy is explicit trusted host configuration; model/tool payloads
cannot construct or expand it. Program and worker validation still enforce their
own supported ABI, caps, generation and argument bounds. An explicit policy
change/rebind uses the engine's management rules; a stale authority does not
silently update itself after attachment mutation. Observed effects remain
reconcilable under a current management grant, with no renewed tool permission.
The product must show pending/unknown outcomes if no such grant is available.

This adapter applies to the local native mnemonic/signing profile only. Foreign,
watch-only and unsupported remote worker profiles fail; their public identities
remain inspectable. Engine, native Signal and public account identity byte
formats are unchanged.

The common Host adapter opens Soma tasks for an explicit attachment/revision and
configured local device. The worker device identifier is
H(`cyb/local-device/1` || UTF-8 device label); it is a placement label, not hardware
attestation or another account. A caller supplies a fresh boot nonce, program
pool capacity and instruction budget. Reopening keeps existing charges and
unknown attempts and fences the previous worker generation. GUI and headless
entry points use this adapter with the same captured attachment; merely
inspecting tasks must not create keys, place workers or increase a budget.
