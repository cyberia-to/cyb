---
title: neuron component boundary
tags: cyb, neuron, soft3, spec
status: accepted
date: 2026-09-12
---
# Neuron component

The neuron component combines protocol subject identity with durable program
execution. Its repository evolves from the existing cell engine, preserving
Git history and runtime behavior. The model is defined by
[robot, neuron and prog](architecture.md).

## Packages and dependency boundary

| Package | Owns |
|---|---|
| neuron-id | Dependency-free native 32-byte NeuronId contract, shared by foundational crates |
| neuron-model | Subject references, attachments/bindings, prog and execution records, bounded codecs |
| neuron-engine | Admission, transitions, continuations, effects, resources and recovery |
| neuron-rune | Rune program/checkpoint adapter |
| neuron-node | Graph/ward/vault/worker composition and migration |
| neuron-cli | Headless identity, prog execution, inspection, migration and recovery interface |

BBG/foculus can depend on neuron-id; they do not depend on the model/engine/node.
Importing or displaying an identity does not import a VM, GUI, scheduler or
storage implementation. A type alias/re-export preserves existing wire bytes.

## Identity and installation

Subject references preserve native identity domains, address bytes and supported
authentication profiles. A native subject may use several compatible networks;
foreign addresses retain their native representation. Binding changes require
revision checks and profile evidence. Observing a subject grants no write access.

A prog binding is graph data associating a neuron, installed code/revision,
application state, resource policy and permitted entries. It has no key. Tasks,
invocations, operation attempts and continuation references are data identities.
Independent state/lifecycle needs are met by these records; independent authorship
is represented by another neuron.

## Ownership

| Owner | Responsibility |
|---|---|
| neuron | Identity/binding semantics; bounded durable program execution and recovery |
| robot/soul | Composition, named attachments and versioned configuration |
| soma | Goals, tasks, strategy, context selection and learning |
| sigma | Identity selection, holdings and user workflows over protocol state |
| ward | Grants, policy decisions and revocation |
| vault | Secret custody and permitted key operations |
| mudra/nox/zheng | Supported cryptographic authentication/proof implementations |
| cybergraph/bbg | Authoritative records, graph/session API and durable storage |
| foculus | Signal ordering and finality rules |
| body/warriors/workers | Resource placement and bounded execution |
| prysm/log | Presentation, typed navigation and history views |

Balances, focus, stake and karma remain protocol-accounted values. Execution
budgets reference/reserve resources without creating another monetary ledger.

## Acceptance scenarios

1. One robot attaches two neurons with different networks/keys, plus a watch-only
   foreign subject. Identity-only use does not instantiate a runtime.
2. One neuron executes two progs and multiple tasks. Suspending one operation
   preserves independent progress and accounting across restart.
3. A task keeps its admitted subject/network/context despite UI selection changes.
   Revocation blocks new dispatch; existing attempts remain reconcilable.
4. Device/worker replacement preserves subject and continuation. Stale writers
   cannot commit or dispatch another authorized attempt.
5. Multiple legacy cells migrate to one neuron as distinct prog states. History,
   request claims, budgets and unresolved effects survive without retroactive authorship.
6. GraphSession hosts signals from several neurons; closing a view or removing
   a prog does not erase another subject's history or destroy the neuron.
