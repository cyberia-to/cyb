# Task commands

Status: accepted headless/GUI composition contract. Tasks use the common Host,
Soma task library and kernel provider; these commands create no task identities.

`cy task [--attachment ID] list|show TASK|schedules|prepared` reads the specified
attachment (selected by default) without custody, activation or worker placement.
Native subject/network must match the stored task namespace. Foreign profiles
remain inspectable through neuron commands but do not run this native adapter.

`ask TEXT` pins the configured local model and current workspace, admits a task
and drives its tree. `submit INPUT.json` admits an explicit full input manifest;
`run TASK` resumes known runnable work. It never re-enqueues an unknown model/tool
attempt from an earlier process. `cancel TASK REV`, `steer TASK REV TEXT` and
`model TASK REV PATH` use exact control revisions; a terminal application result
requires a follow-up task for further steering. `schedule FILE`, `due TIMESTAMP`,
`enable SCHEDULE OCCURRENCE true|false` and `recover` use durable admission receipts.
The explicit `context TASK REV FILE` command changes a full context manifest
under the same control CAS. Input files are capped at 8 MiB and decoded with the
owner schemas. `show` includes the engine status; an observed answer alone is not
reported as a completed invocation.

Each mutating invocation captures its attachment revision before creating the
common task host. A fresh process places a fresh worker boot; existing charges
and unknown attempts survive. No command silently generates or replaces a key.
The embedded provider's accepted queue handoff runs under the current grant.
Its correlated terminal observations enter Soma before engine reconciliation.
Streaming text is provisional; completed output requires both application and
engine terminal records. An unresolved operation or a host run deadline is an
explicit nonzero exit, with the durable task retained for inspection/reconciliation.

The initial headless driving session is capped at ten minutes. Provider calls
have their separately pinned cooperative deadline and token/output bounds.
The selected local model and tools are the actual supported adapter profile;
this command set makes no claim about the full future Hermes provider catalog.

Bevy captures the same attachment and chosen model when a question is submitted.
The background body admits it and routes every provider event by task/operation/
attempt. Changing the selected neuron or model does not retarget queued work.
On startup it reopens existing work for the selected controlled attachment;
empty task catalogs do not cause implicit runtime activation. The commander
supports task list/show/run/cancel/steer/model; schedule and full context files
are managed through the CLI or common API. Loaded owners process enabled due
occurrences; other attachments require explicit opening. The body bounds active
owners at 64, commands at 32 and presentation events at 64.

Recall pins sources from the captured native subject/network or explicitly
labelled legacy local observations. Completed task observations remain recallable
when a later public exchange-link projection was interrupted or denied. A GUI
Q/A projection is a separately authorized graph action, not the task completion
receipt. Provisional model deltas and child/tool JSON are not final user answers.

The convenience ask profile's workspace revision is H(canonical root path):
it pins the selected root label, not the contents of its directory. Files are
read as observed input, with optional exact content hash validation in the tool.
Hosts needing a workspace snapshot must supply its actual revision in their
explicit context and enforce that workspace profile in their adapter.
