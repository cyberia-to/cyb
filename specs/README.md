---
title: cyb specifications
tags: cyb, architecture, spec
---
# cyb specifications

[Anatomy](../anatomy.md) defines the robot's 21 organs. These contracts define
their composition and shared boundaries; a component repository need not be an
additional organ. Specification status does not imply implemented behavior.

| Contract | Scope | Status |
|---|---|---|
| [Architecture](architecture.md) | Robot, neuron and prog; one subject identity and durable work | Accepted |
| [Neuron component](neuron.md) | Reusable identity, program execution, attachments and action binding | Accepted |
| [GraphSession](graph-session.md) | Multi-neuron graph, shared durable publication, legacy log migration | Accepted |
| [Robot registry](robot-registry.md) | Attachments, key custody, immutable action selection and relay routing | Accepted |
| [Task commands](task-commands.md) | Common headless/Bevy Soma execution, capture, controls and recovery | Accepted |
| [Private notes](private-notes.md) | Encrypted subject/network wallet state and local spend recovery | Accepted local profile |
