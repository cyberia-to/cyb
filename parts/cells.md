---
title: former runtime-cell extension
status: compatibility
alias: cyb cells
---
# Former extension name

The robot's loaded ability is now [prog](prog.md), executed by its attached
[neuron](../specs/neuron.md). Programs and pages retain addressable data identities
and lifecycles; there is no separate CellId signing subject.

This historical path remains for old links. `cell://landing` is a bounded
navigation alias to the Robot view; it neither loads source nor creates a key.
See [typed destinations](../../neuron/specs/navigation.md). Other meanings of the
old ladder resolve by role in [domain architecture](../../cyber/specs/domain-ladder.md).
