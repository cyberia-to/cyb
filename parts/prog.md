---
title: prog
tags: cyb, core, neuron
alias: robot extension, cyb prog, live-loaded program
crystal-type: entity
crystal-domain: cyb
---
# prog

A loaded program grows the robot a new ability. An attached neuron executes it;
the prog has its own installation ID, state, revision and lifecycle, without a
second key or signing subject. Several progs can share a neuron, and several
invocations can use one prog within its concurrency/resource contract.

Part of [the anatomy](../anatomy.md), flesh. [Architecture](../specs/architecture.md)
defines ownership; [neuron specifications](../../neuron/specs/README.md) define
durable execution. Independent rights/attribution can require another neuron.
An independent page, schedule, state machine or child task alone does not.

## Behavior and presentation

Rune source uses the existing parse/lower/eval pipeline. A pure expression can
produce a chunk-noun for rune-prysm/prysm without persistent installation; drawing
a result or opening a typed route does not authorize a new external effect.
Stateful behavior installs under the captured subject/network/grant. Consequential
acts retain operation/attempt/result records and cross the current ward boundary.

A page is a view. It can show a neuron, a prog, a particle or a named product view.
Buttons carry typed destinations or explicit user actions. Navigation cannot
create a neuron, load arbitrary executable source or borrow a later-selected key.
The historical landing URI resolves only to the Robot view through the bounded
compatibility adapter. The current Robot view renders name/configuration directly.

The earlier Rune landing-page proposal retains useful future presentation work:
file-watch reload, heading/image/section chunk constructors, radio-backed source
resolution and live graph queries. Those are separately supported page/renderer
profiles, not already active account creation or a new runtime identity. Existing
text/annotation/button/column chunks remain the reusable representation.

## Durable work

A prog pins source and state; an invocation additionally pins context/input and
resource allowance. Pause/resume/upgrade/retire change program behavior. Cancel,
steer and child joins change task state. None deletes the subject, its tokens or
independent work. Missing dependencies leave state inspectable; unknown effects
require correlated reconciliation and never restart merely because a view opened.

Soma's local model/tool loop uses these invocations through the common headless
and Bevy host. Skills can be instructions or executable progs. Services in aos
may expose several progs under governance; a building does not inherently own a
signing key. Graph shards and token books keep their distinct domain protocols.
