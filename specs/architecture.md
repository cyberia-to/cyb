---
title: robot, neuron and prog
tags: cyb, soft3, architecture, spec
status: accepted
date: 2026-09-12
---
# Robot, neuron and prog

A robot is a named organism composing configuration, cognition, abilities and
attached neurons. A neuron is the protocol subject: it has its own identity,
authors actions, carries rights and protocol-accounted resources, and can execute
programs. A prog is installed behavior and state belonging to that neuron.

The [anatomy](../anatomy.md) governs organ meanings: soul is configuration, soma
is cognition, avatar is visualization, body supplies devices and resources.
[Soft3 execution](../../soft3/specs/execution-model.md) governs warriors/workers.

## One subject identity

Robot → neurons is the subject decomposition. A robot may attach multiple
neurons from different identity domains, with different keys, networks and
devices. A neuron may use multiple compatible networks and execute on multiple
devices. Observation, control and delegated access are distinct attachment modes.
Attaching a watch-only subject needs no program, running process or secret.

Programs, tasks, invocations, operations and checkpoints have addressable data
identities and independent lifecycles. They do not introduce another signing
subject. Runtime-cell functionality is part of neuron execution; a separate
CellId subject is removed. Program removal, cancellation and device migration
preserve the neuron's identity, history and independent work.

Different authority or attribution can justify another neuron. Independent
program state, a tab, a tool call or a child task does not require another neuron.
Programs with the same code may have distinct installation records without keys.

## Identity and access

A subject reference preserves its identity domain and native identifier. Network
destination and display address are separate fields. Reusing a key or the same
address text cannot silently merge foreign subjects. Native identity derivation
and key rotation follow an explicitly supported profile; H(pubkey) addresses
retain their bytes. Changing the pubkey creates a new identity unless a protocol
profile proves another continuity rule.

Robot names and attachments are graph records under disclosure policy. They do
not implicitly expose all attached identities or grant access to their secrets.
Detach removes access through the attachment, preserving the protocol subject.

## Authority belongs to an action

Before dispatch an operation binds its subject, prog/invocation or native caller,
binding revision, target network, exact payload, grant, executor contract and
resource reservation. Switching UI selection cannot alter a persisted operation.
Changing author, target or meaning requires a newly authorized operation.

Ward checks grants and current revocation. Vault performs scoped key operations;
mudra and proof implementations establish supported authentication. Programs and
worker checkpoints contain references, not secrets or ambient authority. An
operation through a second attached neuron requires an explicit permitted binding.
Pending attempts retain their original author and uncertain outcomes on revoke,
detach, cancellation or restart. Reconciliation never invents a successful result.

## Execution, storage and protocol order

Neuron executes durable progs through the shared engine and compatible workers.
It coordinates logical continuations, budget accounting and effect records;
workers execute bounded jobs. State commits serialize under declared conflict
rules while independent work proceeds concurrently. One hung tool must not block
all programs of the neuron. Shared writable prog state has revision checks.

Cybergraph owns authoritative records and history; BBG owns durable transactions;
log presents history. GraphSession hosts a graph containing many neurons and
has no signing identity. There is one graph write/ordering implementation.
Foculus defines protocol chain ordering/finality; local runtime commit indices,
per-neuron SignalChain steps and network finality are distinct.

One local writer is fenced by the durable store. Distributed writers require
the explicit protocol fencing/authority profile; data sync alone is not proof
that a second writer may dispatch. History imports preserve original bytes,
authors, claims and unknown effects. Legacy birth hashes remain provenance data;
they never become authenticated NeuronIds by a type cast.

The [neuron component](neuron.md) implements reusable identity/execution semantics.
Organs, repositories and runtime instances have independent counts.
The [convergence roadmap](../../soft3/roadmap/neuron-cell-convergence.md) tracks
implementation and migration; acceptance of this contract is not a release claim.
