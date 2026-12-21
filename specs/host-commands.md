# Shared robot host commands

Shell and headless cy use the same Registry and command adapter. The adapter
receives an explicit robot data directory, home directory (for ~/ paths), device
label and local policy. It contains no second identity model and creates no key
on a read. Validated create/attach/watch/use/state/devices commands delegate to
Registry operations; names, networks, paths and device labels are checked before
exclusive key creation. A command's returned native ID always comes from custody
or an explicit native observation. Foreign addresses keep their domain/bytes.

Initialization imports name/legacy mark provenance and, when available, the
existing mnemonic's original native identity into its private-network binding.
It selects that binding only if there were no previous attachments. Invalid
existing custody is reported and retained; it never mints replacement keys or
changes an unrelated controlled selection. The same adapter can initialize a
fresh robot with no mnemonic, then explicitly attach keys to public networks.

Headless read-only graph/registry commands need no selected signer. An authored
command resolves a selected native attachment, captures its revision/network,
loads matching custody and uses the Registry current-grant dispatch boundary.
Watch-only and foreign control fail explicitly. Generic local wallet commands
bind their exact arguments as host actions; existing wallet proof codecs and
local economic semantics stay unchanged and cannot claim remote finality.
Full native signal commands use the canonical signed signal path/outbox.

Verified legacy claims are evidence about their declared subject. Possessing a
claim cannot create a new Signal signed by that subject. A new publication uses
the selected controlled author's action and retains the original claim bytes
and subject as provenance. Claim signatures and legacy particle aliases remain
unchanged; they do not fabricate a foreign subject's native identity.

CLI commands must have nonzero failure status for denied mutations in one-shot
mode. A REPL captures selection independently for each submitted command;
changing selection cannot retarget a previously admitted invocation. Headless
JSON registry output includes all native/foreign network bindings and devices,
never mnemonic/secret bytes. Fleet creates custody explicitly and seeds bindings
through this API before starting GUI bodies.

`neuron actions [AFTER]` pages at most 64 registry rows and returns admissions
with their immutable contexts and a resume cursor. `neuron result REQUEST`
reports admitted, unknown (attempted without observed terminal result), or
completed. Inspection never grants retry of a generic host effect.

Interactive shell/eval is a trusted local interpreter launch: exact command
bytes, captured attachment and a fresh Registry dispatch precede worker creation.
It uses the device's captured Nushell engine state. It has cooperative Ctrl-C,
not hard process isolation. This profile is separate from bounded agent tools.
Nushell and terminal Rune emit tape through a queue of 64 chunks. A result stores
whole frames up to 256 KiB, total observed bytes and explicit omission/error
fields as `cyb/shell-result/1`; output is not a new author's signal. Terminal Rune
rejects unsupported host acts. Revocation prevents a new launch but cannot erase
an observed result. Loss of the worker/result remains unknown without auto retry.

A missing attachment at submission stays missing. Configuration and readonly
navigation can proceed; later choosing a key does not authorize old input.
[Typed navigation](../../neuron/specs/navigation.md) is an inspection operation,
independent from the selected action attachment.

`neuron private-status` opens the selected native private vault through a current
Registry grant and reports only entry count, encrypted head and revision. Legacy
vault migration follows the original mnemonic owner independently of UI selection;
its exact retained ciphertext is required after writer retirement. The concrete
contract is [private vault](private-vault.md).
