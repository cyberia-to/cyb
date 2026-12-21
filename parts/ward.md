---
tags: cyb, core, security, permissions
alias: ward, the ward, permissions, capabilities, caps, cyb permissions, cyb-ward
crystal-type: pattern
crystal-domain: cyber
---
# ward

the robot's permission system. ward authorizes an exact act by an attached
[[neuron]] under current policy. [[soul]] describes configuration, [[vault]] holds
secrets, and the host enforces the decision through publication and dispatch.
[[prog]] and task IDs identify work under the subject; they add no signing keys.

## the authority boundary

a runtime evaluates and requests acts. the host binds subject, network, attachment
revision, prog/invocation, policy epoch, arguments, grant and worker generation.
program-visible `~caps`, a model tool list or a manifest describes requested or
available rights. the live authority handle stays with the host. modifying a
noun, replaying a checkpoint or returning a fabricated tool result cannot enlarge
that authority.

ward checks current rights at the point that can prevent the action. native graph
publication holds `Authority::with_current` through commit; worker dispatch binds
a fresh generation and one-use durable claim through the physical handoff. the
node independently verifies the signed statement. a past signature or receipt
continues to explain history after revocation, while a new act needs current rights.

the exact contract is [neuron authority](../../neuron/specs/authority.md), with
[local signature bytes](../../neuron/specs/local-authority.md) and
[worker dispatch](../../neuron/specs/worker-dispatch.md).

## runtimes and adapters

| owner | evaluates | enforced boundary |
|---|---|---|
| [[Nox]] / [[rune]] | structural computation and serialized continuations | host-bound act context, independently of mutable subject slots |
| [[Inf]] | graph queries | granted read scope and bounded source adapter |
| [[glia]] | model inference selected by [[soma]] | captured model/context and gated tool/provider adapter |
| [[wysm]] | WebAssembly modules | only the imports admitted by a supported sandbox host |
| native host code | console, filesystem and device adapters | trusted process code, plus explicit scoped product grants |

an in-process native adapter has the operating system capabilities of its process.
a profile for untrusted native code must enforce process/sandbox confinement.
cooperative inference deadlines do not claim hard GPU preemption. a console
command grant does not automatically become a task's tool grant.

## acts and policy

acts include surface output, graph reads and publication, file/process/network
access, device use and cross-runtime calls. each adapter declares its supported
arguments/results, resource limits, observations and reconciliation behavior.
granting an act tag cannot create a missing adapter or verifier.

soul policy is interpreted by ward. installation requests a bounded subset of
available rights. delegation can narrow target scope, disclosure, acts and budget;
a child cannot widen them. changing code, importing a skill or learning a
preference does not issue a grant. a permitted policy update is an explicit,
versioned action.

human approval, when required by the owning policy, binds the exact pending
request. the UI can present allow/deny choices through [[prysm]]; changing the
request invalidates a previous decision. unavailable authorization leaves the
operation undispatched. saved permission descriptions require current validation
after restart or device replacement.

## history and uncertainty

an attempt is durable before external dispatch. a crash or timeout after that
point leaves Unknown until a correlated observation or supported receipt lookup
resolves it. revocation stops future dispatch and preserves already accepted
work and its original attribution. cancellation cannot erase an unknown effect.
[[cybergraph]] and [[BBG]] retain these records; [[log]] presents them.

vault references select permitted signing or private-data operations. keys,
mnemonics and live grants stay outside ordinary runtime checkpoints and public
receipts. data access and permission to disclose it to a model/provider are
separate decisions.

## evidence and extension

a static manifest/import scan helps identify requested effects. dynamic code,
callbacks and native process access require their actual enforcement boundary.
a formula trace alone cannot prove that an external executor checked the current
host grant. a confinement proof must bind the exact policy, authority context,
interpreter semantics and effect boundary accepted by its verifier.

additional runtimes, remote executors and proof profiles must implement these
contracts before advertising their guarantees. the current native host/registry,
neuron and Soma boundaries are described in their specs; observed coverage lives
in [the migration audit](../../soft3/audit/neuron-cell/implementation.md).
