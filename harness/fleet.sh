#!/bin/bash
# Fleet uses explicit attachments, shared BBG storage and the signed native node.
# FLEET_N=3 FLEET_SECS=45 FLEET_KEEP=1; FLEET_SKIP_BUILD=1 only with fresh binaries.
set -eu
exec python3 "$(dirname "$0")/fleet.py"
