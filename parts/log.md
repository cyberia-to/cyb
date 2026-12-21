---
title: log
tags: cyb, core
alias: cyb log
crystal-type: entity
crystal-domain: cyb
---
# log

Log renders the history of interactions. Cybergraph owns the canonical records;
BBG makes them durable. Tape is a stream representation, including the legacy
signal-log format, rather than another owner of history. [Time](time.md) presents
the past through Log alongside Now and Plan.

The view can filter by neuron/network, prog/task, source and evidence. A tool
attempt, its observed result, local commit, endpoint acceptance and network
finality remain distinct facts. Changing the selected neuron changes the view,
not the author of an earlier action. Unknown outcomes remain visible.

Old log files are imported through [GraphSession](../specs/graph-session.md),
with exact original bytes and explicit legacy provenance. Log must not label an
unsigned historical author as newly authenticated. A successful display is not a
storage receipt; a failed durable publication cannot be shown as completed work.

Backups preserve graph records, required content/checkpoints, claims and private
ciphertext under their owner contracts. A rendered transcript alone cannot
restore keys, missing continuations or an unresolved external effect.

Part of [the anatomy](../anatomy.md), time.
