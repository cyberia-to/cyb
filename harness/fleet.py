#!/usr/bin/env python3
"""Isolated GUI bodies, a real signed native node, readonly beacon, and blackhole.

No automatic identity bootstrap, plaintext secret capture, flat-log assumptions,
unsigned relay fixture, or process-name-wide cleanup. Artifacts survive failure.
"""
from __future__ import annotations
import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(tempfile.mkdtemp(prefix="cyb-fleet."))
COUNT = int(os.environ.get("FLEET_N", "3"))
DURATION = float(os.environ.get("FLEET_SECS", "45"))
PROCESSES: list[subprocess.Popen] = []
LOGS = []
FAILURES: list[str] = []
PASSED = 0
KEEP = os.environ.get("FLEET_KEEP") == "1"


def report(condition, text):
    global PASSED
    print(f"  {'ok  ' if condition else 'FAIL'} {text}", flush=True)
    if condition:
        PASSED += 1
    else:
        FAILURES.append(text)


def run(argv, *, cwd=ROOT, env=None):
    result = subprocess.run([str(a) for a in argv], cwd=cwd, env=env,
                            capture_output=True, text=True, timeout=1200)
    if result.returncode:
        # Never pass secret command arguments to this helper.
        raise RuntimeError(f"{argv[0]} failed: {result.stderr[-6000:]}")
    return result.stdout


def launch(argv, log, *, env=None):
    output = open(log, "wb")
    LOGS.append(output)
    process = subprocess.Popen([str(a) for a in argv], cwd=ROOT, env=env,
                               stdout=output, stderr=subprocess.STDOUT,
                               start_new_session=True)
    PROCESSES.append(process)
    return process


def stop(process):
    # Only the process groups created by this harness; no pkill patterns.
    if process.poll() is None:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=8)
        except subprocess.TimeoutExpired:
            report(False, f"owned process {process.pid} required SIGKILL")
            os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=3)


def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def get(url, as_json=False):
    with urllib.request.urlopen(url, timeout=3) as response:
        body = response.read(32 * 1024 * 1024 + 1)
    if len(body) > 32 * 1024 * 1024:
        raise RuntimeError("oversized fixture response")
    return json.loads(body) if as_json else body.decode()


def ready(url):
    for _ in range(60):
        try:
            return get(url)
        except (OSError, urllib.error.URLError):
            time.sleep(0.25)
    raise RuntimeError(f"fixture did not start: {url}")


def mark(text):
    return dict(line.split(": ", 1) for line in text.splitlines() if ": " in line)


def main():
    if not 1 <= COUNT <= 8 or not 15 <= DURATION <= 300:
        raise RuntimeError("Fleet requires 1..8 bodies and 15..300 seconds")
    print(f"fleet: {COUNT} bodies, {DURATION:g}s; artifacts {WORK}", flush=True)
    cargo = os.environ.get("CARGO", "cargo")
    if os.environ.get("FLEET_SKIP_BUILD") != "1":
        print("fleet: building GUI, headless host and native fixture", flush=True)
        run([cargo, "build", "-p", "cyb", "-p", "cy", "--offline"])
        run([cargo, "build", "--bin", "soft3", "--offline"], cwd=ROOT.parent / "soft3/crate")
    binary = ROOT / "target/debug/cyb"
    cli = ROOT / "target/debug/cy"
    node = ROOT.parent / "soft3/crate/target/debug/soft3"
    for path in (binary, cli, node):
        if not path.is_file():
            raise RuntimeError(f"missing built executable: {path}")
    native_port, beacon_port, void_port = port(), port(), port()
    if len({native_port, beacon_port, void_port}) != 3:
        raise RuntimeError("fixture port allocation collided; no processes launched")
    endpoint = f"http://127.0.0.1:{native_port}"
    beacon = f"http://127.0.0.1:{beacon_port}"
    node_home = WORK / "native"
    network = run([node, "auth", "enable", "--home", node_home]).strip().split()[-1]
    if len(network) != 64:
        raise RuntimeError("native fixture did not return its genesis identity")
    launch([node, "node", "--home", node_home, "--bind", f"127.0.0.1:{native_port}"], WORK / "native.log")
    ready(endpoint + "/capabilities")
    initial = mark(get(endpoint + "/status"))
    capabilities = get(endpoint + "/capabilities", True)
    report(capabilities.get("profile") == "neuron/signed-native/1", "real node advertises signed native profile")
    launch([sys.executable, ROOT / "harness/mockchain.py", str(beacon_port), "3"], WORK / "beacon.log")
    ready(beacon + "/status")
    blackhole = socket.socket()
    blackhole.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    blackhole.bind(("127.0.0.1", void_port))
    blackhole.listen(32)
    held = []
    def accept():
        while True:
            try:
                connection, _ = blackhole.accept()
                held.append(connection)
            except OSError:
                break
    threading.Thread(target=accept, daemon=True).start()
    bodies = []
    public_subjects = []
    homes = []
    try:
        for i in range(1, COUNT + 1):
            home = WORK / f"env-{i}"
            (home / "cyb").mkdir(parents=True)
            (home / "llm").mkdir()
            env = dict(os.environ, HOME=str(home), CYB_DEVICE=f"fleet-device-{i}")
            run([cli, "neuron", "create", "fleet", network], env=env)
            robot = json.loads(run([cli, "neuron", "--json"], env=env))
            selected = next(a for a in robot["attachments"] if a["id"] == robot["selected"])
            public_subjects.append(bytes(selected["binding"]["subject"]["Native"]).hex())
            config = (f'[[network]]\nname = "pussy"\nurl = "{endpoint}"\nnetwork = "{network}"\nprofile = "neuron/signed-native/1"\n\n'
                      f'[[network]]\nname = "beacon"\nurl = "{beacon}"\n\n'
                      f'[[network]]\nname = "void"\nurl = "http://127.0.0.1:{void_port}"\n')
            (home / "cyb/networks.toml").write_text(config)
            (home / "cyb/proving").write_text("on")
            env.update(CYB_WORLD="log", CYB_RUN="vault add fleet-check password s3cr3t-fleet-canary" if i == 1 else "",
                       CYB_TOUR="body:3,brain:3,sigma:2,body:99", CYB_SHOT=str(home / "shot.png"),
                       CYB_SHOT_AT="12", RUST_LOG="warn")
            bodies.append(launch([binary], home / "stdout.log", env=env))
            homes.append((home, env))
        started = time.monotonic()
        while time.monotonic() - started < DURATION:
            remaining = DURATION - (time.monotonic() - started)
            if remaining <= 0:
                break
            time.sleep(min(10, remaining))
            print(f"fleet: observing bodies ({min(DURATION, time.monotonic()-started):.0f}/{DURATION:g}s)", flush=True)
        hits = int(get(beacon + "/hits"))
        report(hits >= COUNT, f"readonly beacon answered {hits} probes despite blackhole")
        report(int(get(beacon + "/links")) == 0, "unsigned readonly fixture received no relay writes")
        receipts = {0: initial["bbg-root"]}
        after = None
        signals = 0
        while True:
            page = get(endpoint + "/v3/history?limit=16" + (f"&after={after}" if after is not None else ""), True)
            for entry in page["entries"]:
                receipt = entry["receipt"]
                receipts[receipt["height"]] = receipt["root"]
                signals += len(entry["signals"])
            if not page["entries"]:
                break
            after = page["next"]
        report(signals >= COUNT, f"real authenticated node retained {signals} complete signals")
        (WORK / "native-receipts.json").write_text(json.dumps(receipts, indent=2))
        for body in bodies:
            stop(body)
        report(len(set(public_subjects)) == COUNT, f"{COUNT} distinct explicitly created native identities")
        for i, (home, env) in enumerate(homes, 1):
            shot = home / "shot.png"
            report(shot.is_file() and shot.stat().st_size > 20000, f"env-{i} rendered a screenshot")
            report((home / "cyb/keys/fleet.mnemonic").is_file() and not (home / "cyb/mnemonic").exists(), f"env-{i} uses explicit custody without a root mnemonic")
            state = run([cli, "state"], env=env)
            report("0 signals" not in state, f"env-{i} restored its BBG-backed graph: {state.strip()}")
            netstate = home / "cyb/netstate"
            rows = [line.split() for line in netstate.read_text().splitlines()] if netstate.is_file() else []
            native = next((r for r in rows if r[0] == "pussy"), None)
            observed_beacon = next((r for r in rows if r[0] == "beacon"), None)
            report(native is not None, f"env-{i} observed the signed native endpoint")
            report(native is not None and receipts.get(int(native[1])) == native[2], f"env-{i} native root matches an actual history receipt")
            report(observed_beacon is not None and observed_beacon[2] == hashlib.sha256(f"mockchain-{observed_beacon[1]}".encode()).hexdigest(), f"env-{i} readonly beacon root matches deterministic fixture")
            report(not any(r[0] == "void" for r in rows), f"env-{i} blackhole produced no fake state")
            proofs = home / "cyb/proofs"
            report(proofs.is_file() and int(proofs.read_text()) > 0, f"env-{i} verified prover tickets")
        first, env = homes[0]
        private = json.loads(run([cli, "neuron", "private-status"], env=env))
        report(private["entries"] == 1 and private["encrypted_head"] is not None, "vault canary recovered from encrypted subject storage")
        canary = b"s3cr3t-fleet-canary"
        leaks = []
        for path in (first / "cyb").rglob("*"):
            if path.is_file() and canary in path.read_bytes():
                leaks.append(str(path.relative_to(first)))
        if canary in (first / "stdout.log").read_bytes():
            leaks.append("stdout.log")
        report(not leaks, f"vault has no plaintext canary in files/logs ({len(leaks)} leaks)")
    finally:
        blackhole.close()
        for connection in held:
            connection.close()
    for process in PROCESSES:
        stop(process)
    report(all(p.poll() is not None for p in PROCESSES), "all owned processes stopped")
    print(f"fleet: {PASSED} passed, {len(FAILURES)} failed; {'RED' if FAILURES else 'GREEN'}", flush=True)


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        report(False, str(error))
    finally:
        for process in PROCESSES:
            stop(process)
        for log in LOGS:
            log.close()
        if FAILURES or KEEP:
            print(f"fleet: retained artifacts {WORK}", flush=True)
        else:
            import shutil
            shutil.rmtree(WORK)
    sys.exit(bool(FAILURES))
