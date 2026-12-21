---
tags: cyb, core, scripting, rune
alias: scripting, rune scripting, soul script, cybscript
crystal-type: pattern
crystal-domain: cyber
---
# scripting

[[rune]] is the immediate authoring path for code inside the [[robot]]. a gate
evaluates an input against a subject, returns a value and may request host acts.
[[neuron]] owns identity and durable execution; [[prog]] names installed code/state.
A one-shot view gate can evaluate without installation or remote publication.

## execution and presentation

source passes through Rune's parser/lowering and existing bounded machine. the
host selects the input, state, graph context and clock semantics. context slots
are data; live grants remain with [[ward]]. a program cannot gain authority by
rewriting `~self` or `~caps`. `~now` is the runtime clock slot; the cyb now organ
selects semantic graph context carried by the host's separate binding.

rendering gates produce a chunk noun using the supported [[prysm]] constructors:

```text
rune col(text("hello cyber"), error("boom"), button("ok", "@master"))
rune add(2, 3)
```

prysm turns supported chunks into presentation. grid cells here mean positions
on a display, and introduce no execution identity. a button/route resolves a view;
consequential work requires a separately admitted action with captured identity.

## host entry points

| trigger | entry point | contract |
|---|---|---|
| typed command | one-shot gate | captured console request, bounded output and explicit current command grant |
| durable work | installed prog and invocation | authenticated neuron admission, finite allowance, retained continuation/effects |
| task | Soma local composition | pinned context/model/tools, child/steering/schedule records over the same engine |
| surface | view gate | presentation and separately admitted input; general plug-in convention |
| particle pipeline | processor | scoped transformation; application-specific adapter |
| named address | resolver | typed resolution and provenance; navigation alone supplies no execution authority |
| reactive source | companion | bounded subscription/trigger contract before autonomous effects |

The last four are extension conventions whose adapters must declare their actual
support. They do not create a `CellId` or imply that arbitrary addresses can run
code. The current robot view is provided directly by the body; an old
`cell://landing` route resolves through its compatibility mapping.

## state, context and recovery

durable source pins a prog code artifact and state. admission records input,
context, nonce, allowance and optional parent; a checkpoint preserves the Rune
machine at a bounded slice/event/act boundary. after restart the host uses the
retained values, obtains current authority and resumes only with a correlated
result. multiple progs under one neuron have independent state without keys.

[[soma]] owns cognition and task strategy; [[glia]] executes its selected inference.
[[avatar]] presents the robot. soul is versioned configuration. none of these
roles changes merely because an implementation uses Rune. replacing a model or
context is an explicit task transition, while selection/navigation leaves an
already admitted task's author and inputs intact.

## acts and limits

`emit`, `query`, `subscribe`, `link`, `seal` and `host` are requested act names;
only the host's supported adapters can implement them. an allowed-act manifest
requests a subset of current rights. a granted tag with no implementation fails
explicitly. private content and provider disclosure obey their own scopes.

current console execution uses a captured command grant and a bounded background
queue/output path. native console code runs with trusted process capabilities;
it is not an untrusted-code sandbox or an automatically exposed agent tool.
durable agent work uses the neuron/worker attempt and observation contract.
Unknown external outcomes stay Unknown and are never blindly rerun.

see [execution](../../neuron/specs/execution.md), [[ward]],
[prog extension](../parts/prog.md), [task profile](../../soma/specs/neuron-tasks.md)
and [navigation](../../neuron/specs/navigation.md) for exact boundaries.
