#!/bin/bash
# Build cyb on a prepared Linux host, preserving the Cargo sibling layout.
# Local validation only: build-node.sh --dry-run HOST VERSION [linux|windows|all]
# Actual builds require an explicit invocation without --dry-run. No deployment.
# Remote prerequisites: Rust, native Bevy libraries; cargo-xwin for Windows.
set -euo pipefail

usage() {
  echo 'usage: build-node.sh [--dry-run] HOST VERSION [linux|windows|all]' >&2
  exit 2
}
DRY_RUN=0
if [[ "${1:-}" == '--dry-run' ]]; then DRY_RUN=1; shift; fi
[[ $# -ge 2 && $# -le 3 ]] || usage
HOST=$1
VERSION=$2
PLATFORM=${3:-all}
# These values also appear in remote shell arguments and artifact names.
[[ "$HOST" =~ ^[a-zA-Z0-9][a-zA-Z0-9._@-]*$ && ${#HOST} -le 253 ]] || usage
[[ "$VERSION" =~ ^[0-9][a-zA-Z0-9.+_-]*$ && ${#VERSION} -le 128 ]] || usage
case "$PLATFORM" in linux|windows|all) ;; *) usage ;; esac

ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/cyb-build.XXXXXXXX")
trap 'rm -rf -- "$WORK"' EXIT
python3 "$ROOT/cyb/harness/build-siblings.py" --workspace-root "$ROOT" > "$WORK/manifest.json"
python3 - "$WORK/manifest.json" > "$WORK/repositories" <<'PY'
import json, sys
print('\n'.join(json.load(open(sys.argv[1]))['repositories']))
PY
REPOSITORIES=()
while IFS= read -r repo; do REPOSITORIES+=("$repo"); done < "$WORK/repositories"
ARTIFACTS=()
if [[ "$PLATFORM" == linux || "$PLATFORM" == all ]]; then ARTIFACTS+=("cyb-$VERSION-linux-x86_64.tar.gz"); fi
if [[ "$PLATFORM" == windows || "$PLATFORM" == all ]]; then ARTIFACTS+=("cyb-$VERSION-windows-x86_64.zip"); fi
OUT="$ROOT/cyb/target/release"
for artifact in "${ARTIFACTS[@]}"; do
  if [[ -e "$OUT/$artifact" || -L "$OUT/$artifact" ]]; then
    echo "build-node: refusing to overwrite $OUT/$artifact" >&2
    exit 1
  fi
done
if [[ "$DRY_RUN" == 1 ]]; then
  cat "$WORK/manifest.json"
  printf '\nvalidated build plan: host=%s version=%s platform=%s\n' "$HOST" "$VERSION" "$PLATFORM"
  printf 'artifact: %s\n' "${ARTIFACTS[@]}"
  echo 'dry-run: no ssh, rsync, scp, build or artifact publication performed'
  exit 0
fi

# A fresh source/artifact tree prevents concurrent builds or rsync --delete from
# modifying another build. Artifacts never live in the synchronized source tree.
RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)-${WORK##*.}"
REMOTE="cyber-build/$RUN_ID"
ssh "$HOST" "mkdir -p '$REMOTE/sources' '$REMOTE/artifacts'"
printf 'build-node: syncing %s repos to %s:%s\n' "${#REPOSITORIES[@]}" "$HOST" "$REMOTE"
for repo in "${REPOSITORIES[@]}"; do
  rsync -a --delete --exclude target --exclude .git -- "$ROOT/$repo" "$HOST:$REMOTE/sources/"
done
scp -q "$WORK/manifest.json" "$HOST:$REMOTE/artifacts/build-siblings.json"

# Stream build errors directly. In particular no `cargo | tail` pipeline can
# turn a failed compiler invocation into a successful SSH result.
ssh "$HOST" bash -se -- "$REMOTE" "$VERSION" "$PLATFORM" <<'REMOTE_SCRIPT'
set -euo pipefail
root="$HOME/$1"
version=$2
platform=$3
cd "$root/sources/cyb"
if [[ "$platform" == linux || "$platform" == all ]]; then
  nice -n 10 "$HOME/.cargo/bin/cargo" build --locked --release -p cyb --target x86_64-unknown-linux-gnu
  tar -C target/x86_64-unknown-linux-gnu/release -czf "$root/artifacts/cyb-$version-linux-x86_64.tar.gz" cyb
fi
if [[ "$platform" == windows || "$platform" == all ]]; then
  nice -n 10 "$HOME/.cargo/bin/cargo" xwin build --locked --release -p cyb --target x86_64-pc-windows-msvc
  cd target/x86_64-pc-windows-msvc/release
  zip -q "$root/artifacts/cyb-$version-windows-x86_64.zip" cyb.exe
fi
REMOTE_SCRIPT

# Receive into private staging, then publish complete files without replacing
# existing artifacts, including races with another invocation of this script.
mkdir -p "$OUT"
for artifact in "${ARTIFACTS[@]}"; do
  scp -q "$HOST:$REMOTE/artifacts/$artifact" "$WORK/$artifact"
done
python3 - "$WORK" "$OUT" "${ARTIFACTS[@]}" <<'PY'
import os, pathlib, shutil, sys, tempfile
source, output = map(pathlib.Path, sys.argv[1:3])
for name in sys.argv[3:]:
    with tempfile.NamedTemporaryFile(dir=output, prefix='.cyb-build-', delete=False) as staged:
        temp = pathlib.Path(staged.name)
        try:
            with (source / name).open('rb') as artifact:
                shutil.copyfileobj(artifact, staged)
            staged.flush()
            os.fsync(staged.fileno())
            os.link(temp, output / name)  # fails atomically if destination exists
        finally:
            temp.unlink(missing_ok=True)
PY
printf 'build-node: received %s\n' "${ARTIFACTS[@]}"
