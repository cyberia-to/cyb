---
title: chroma
tags: cyb, core
alias: cyb chroma, the nine, chroma grid, cy chroma, cy/chroma/README, cy/specs/chroma, cy/specs/chroma/README
crystal-type: entity
crystal-domain: cyb
status: draft
date: 2026-12-21
---
# chroma — the screen of the agent

chroma is how [[cyb]] shows the agent: nine slots on a 3×3 grid, eight of them organs of [[cy]] and one pluggable centre. [[cy]] is the agent of the line and has no layout; chroma is the first thing cyb adds when it extends the terminal into a graphical interface. each slot owns a fixed position, one role and a typed [[cyberlink]] interface; slots never share state. the grid is closed: a new feature is a new intent, never a new slot.

## the grid

```
┌──────────┬──────────┬──────────┐
│   now    │  voice   │   name   │
│  where   │   says   │   who    │
├──────────┼──────────┼──────────┤
│  sense   │          │  sigma   │
│ messages │spacetime │ the sum  │
├──────────┼──────────┼──────────┤
│  memory  │   com    │   time   │
│   book   │ command  │ log·plan │
└──────────┴──────────┴──────────┘
```

vertical: identity at the top, action at the bottom. horizontal: place and perception on the left, value and identity on the right. the centre, spacetime, hosts one renderer at a time — a world, the [[cyb/parts/brain|brain]], the file under now — and learns what it shows through now.

| slot | position | shows the organ of cy |
|---|---|---|
| now | top-left | [[cy/specs/now\|now]], the file the agent stands on |
| voice | top-centre | [[cy/specs/voice\|voice]], the neuron's signal |
| name | top-right | [[cy/specs/name\|name]], drawn as the [[cyb/parts/avatar\|avatar]] |
| sense | mid-left | [[cy/specs/sense\|sense]], networks and messages |
| sigma | mid-right | [[cy/specs/sigma\|sigma]], the sum |
| memory | bottom-left | [[cy/specs/memory\|memory]], the book |
| com | bottom-centre | [[cy/specs/com\|com]], the one input |
| time | bottom-right | [[cy/specs/log\|log]] ← now → [[cy/specs/plan\|plan]], the [[cyb/parts/time\|time]] view |

the organs behind — [[cy/specs/soma|soma]], [[cy/specs/soul|soul]], [[cy/specs/ward|ward]], [[cy/specs/vault|vault]], [[cy/specs/state|state]] — have no slot: soma answers into voice, ward gates what com may do, vault signs what sigma spends, soul names who acts.

## the cyberlink between slots

slots speak only by cyberlinks, the primitive of the [[cybergraph]]:

```
ℓ = (from, to, token, amount, valence)
```

| field | type | meaning |
|---|---|---|
| `from` | particle | the sending slot |
| `to` | particle | the target slot |
| `token` | particle | the intent, itself a particle |
| `amount` | u64 | weight, 1 for most interface messages |
| `valence` | i8 | -1 refute, 0 neutral, +1 confirm |

each slot and each intent is a particle: a new intent is a new particle, not new code. links that must land together travel as one [[signal]]; a local slot-to-slot signal carries no proof and becomes provable when the neuron signs and sends it.

| from | to | token | meaning |
|---|---|---|---|
| com | spacetime | submit | the owner submitted a line |
| com | spacetime | switch-renderer | replace the renderer of the centre |
| voice | time | said | an answer lands in the log |
| sense | now | arrived | a message names a file; now may move |

## CYB-CHROMA-1 · slots are fixed and unique

the nine slots, their positions and their particles are fixed: each slot has one particle and one grid position, no two share either.

| case | kind | given | when | then |
|---|---|---|---|---|
| CYB-CHROMA-1.1 | positive | the nine slots | their particles and positions are listed | all are distinct |
| CYB-CHROMA-1.2 | positive | an old particle named by a painter name (space, ad, ava, brain) | it is read | it resolves to now, voice, name, memory |

## CYB-CHROMA-2 · intents are particles

an intent is the particle spelled from its label `intent/<name>`, as a slot is the particle spelled from its own label; the built-in intents (submit, switch-renderer, output, hint, notify, identity, locate, map, record, resource) are distinct, and a custom intent is named the same way.

| case | kind | given | when | then |
|---|---|---|---|---|
| CYB-CHROMA-2.1 | positive | the built-in intents | their particles are listed | all are distinct |
| CYB-CHROMA-2.2 | positive | a custom intent named like a built-in | its particle is made | it equals the built-in's |

today: `core/src/chroma.rs` and `core/src/intent.rs` hold the slots and intents (tests `every_chroma_has_unique_particle`, `every_chroma_has_unique_grid_pos`, `builtin_intents_are_unique`, `custom_intent_matches_builtin_naming`); when the agent's code moves to [[cy]], these two files stay in cyb. the painting of each slot — pixels, cameras, overlay order — is [[prysm]]'s.

[[cyb/anatomy|anatomy]] · [[cy/specs/anatomy|cy anatomy]] · [[prysm]]
