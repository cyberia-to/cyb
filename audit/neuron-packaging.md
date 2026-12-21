# Neuron packaging and tool dispatch

Observed 2026-09-13 during neuron/cell convergence P12. This audit covers the
terminal registry/dispatch boundary and local preparation of the existing
remote build script. No remote build, release, deployment or custody installation
was performed.

## Command ownership

`cy neuron` remains the robot attachment builtin: selection, network/device/key
bindings, watch-only subjects and robot naming. `cy neuron-runtime …` dispatches
to the standalone runtime. The registry entry builds package `neuron-cli` in
`$CYBER_ROOT/neuron`, whose binary is `neuron`; installation links it as
`neuron-runtime`. Help and `cy tools` explain the two commands explicitly.
The independent repository's existing `neuron` executable is unchanged.

One-shot registered-tool dispatch preserves argument boundaries and the child's
exit code. Missing executables return 127, other launch failures 126, and Unix
signals produce 128 plus the signal number. Unknown commands fail with code 2
before graph, robot registry or key access. Help, tools and installation also
run without opening a graph or requiring an attached identity. Installation
rejects unknown entries, failed builds and absent output binaries.

The REPL reports failed tools and remains usable with no selected neuron. Its
command parser preserves quoted arguments. Robot attachment commands retain the
same internal owner. GraphSession variables/comments now use `session`; query
table cells retain their ordinary meaning. No signed bytes, identity codecs or
legacy wire strings changed.

## Cargo closure and remote script boundary

`harness/build-siblings.py` invokes `cargo metadata --format-version 1 --locked
--offline` through Nu. The result is the workspace resolution input closure:
all resolved local package manifests plus their declared local path dependencies,
including optional/development paths that Cargo must inspect. It is not a claim
that every package compiles for every selected target. Registry packages remain
Cargo's responsibility.

Every retained manifest must exist inside a named repository under the selected
workspace root. Escaping and symlinked dependencies, unsafe repository names,
missing manifests and metadata from another workspace are rejected. Output is a
versioned `cyb/build-siblings/v1` JSON manifest with sorted repositories, manifests
and package observations. Repositories are synchronized whole, excluding `.git`
and `target`, so nested source/assets keep their existing relative layout.

The local observation contains 82 resolved local packages, 87 required manifests
and 24 repositories. `neuron` and `soft3` were absent from the old hardcoded list.
The captured manifest is linked below; future builds recalculate it rather than
reusing this audit's count.

`build-node.sh --dry-run HOST VERSION [linux|windows|all]` validates arguments,
obtains fresh metadata and prints the plan without transport or compilation.
Actual invocation uses an isolated remote directory for each run; artifacts are
outside the synchronized source tree. Build errors stream directly through a
strict remote Bash body, so compiler failures cannot be hidden by `tail`.
Both build targets are explicit x86_64 targets and use the existing Cargo lock.
Local artifact names remain compatible with `ship.sh`. Existing destinations
are refused; staging and an exclusive hard-link publication also refuse races
that would overwrite an artifact. Remote source snapshots are working-copy
inputs, not content-addressed reproducible releases or consensus evidence.

## Validation

All checks used local processes. Subprocess fixtures use temporary HOME/PATH
and fake tools; the install test builds no real crate and touches no user key.
The dry-run additionally places refusal stubs in front of `ssh`, `rsync` and
`scp` and verifies none were called. The actual remote Bash body is tested
locally with a compiler that returns 45; the script returns 45 before packaging.

| Evidence | Result |
|---|---|
| [CLI final suite](../../soft3/audit/neuron-cell/implementation-baseline/p12-cyb-cli-final.log), `nu -c 'cargo test -p cy --no-fail-fast'` | 16 passed / 0 failed / 0 ignored / 0 filtered; includes all 8 dispatch subprocess tests |
| [Closure and script tests](../../soft3/audit/neuron-cell/implementation-baseline/p12-cyb-build-closure-tests.log), `python3 harness/build-siblings.py --self-test` | 8 passed, including path refusal, argument validation and local compiler-failure propagation |
| [Fresh Cargo manifest](../../soft3/audit/neuron-cell/implementation-baseline/p12-cyb-build-siblings.json) | 24 repos / 82 local packages / 87 manifests |
| [Actual local dry-run](../../soft3/audit/neuron-cell/implementation-baseline/p12-cyb-build-dry-run.log) | Passed; zero transport invocations |

`bash -n harness/build-node.sh` and scoped `git diff --check` pass. ShellCheck is
not installed here; no ShellCheck success is claimed. Native CLI checks use
Homebrew Rust 1.95.0 on aarch64-apple-darwin. Linux/Windows release compilation
and remote-host prerequisite validation remain unexecuted by this local-only
packaging check.
