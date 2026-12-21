#!/usr/bin/env python3
"""Real CLI and Bevy model tasks, isolated custody, then read-only store reopen.

Requires built cy/cyb and a local SOMA_TEST_MODEL; never downloads weights.
Only this harness's process groups are stopped. Artifacts are retained.
"""
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
MODEL = Path(os.environ["SOMA_TEST_MODEL"]).resolve(strict=True)
WORK = Path(tempfile.mkdtemp(prefix="cyb-tasks."))
CLI = Path(os.environ.get("CYB_TASK_CLI", ROOT / "target/debug/cy")).resolve(strict=True)
GUI = Path(os.environ.get("CYB_TASK_GUI", ROOT / "target/debug/cyb")).resolve(strict=True)


def command(home, *args):
    result = subprocess.run([str(CLI), *args], cwd=home, env=environment(home),
                            capture_output=True, text=True, timeout=300)
    if result.returncode:
        raise RuntimeError(f"cy {args[0]} failed: {result.stderr[-4000:]}")
    return result.stdout


def environment(home):
    return dict(os.environ, HOME=str(home), CYB_DEVICE="task-fixture-body",
                SOMA_MODEL=str(MODEL))


def initialize(name):
    home = WORK / name
    home.mkdir()
    command(home, "neuron", "create", name, "01" * 32)
    robot = json.loads(command(home, "neuron", "--json"))
    return home, robot


def inspect(home, before):
    tasks = json.loads(command(home, "task", "list"))
    assert len(tasks) == 1, tasks
    task = tasks[0]
    assert task["answer"] and not task["control"]["cancelled"], task
    task_id = bytes(task["id"]).hex()
    shown = json.loads(command(home, "task", "show", task_id))
    assert shown["observations"], shown
    (home / "task-evidence.json").write_text(json.dumps(shown, indent=2))
    after = json.loads(command(home, "neuron", "--json"))
    assert before["attachments"] == after["attachments"]
    assert len(list((home / "cyb/keys").glob("*.mnemonic"))) == 1
    assert not (home / "cyb/mnemonic").exists()
    # Running a completed receipt returns its answer without another inference.
    replay = command(home, "task", "run", task_id)
    assert replay.strip() == task["answer"].strip()
    assert json.loads(command(home, "task", "show", task_id)) == shown
    print(f"PASS {home.name}: durable model result, exact terminal read, original attachment", flush=True)


def main():
    print(f"task body artifacts: {WORK}", flush=True)
    print(f"task executables: CLI={CLI}; GUI={GUI}", flush=True)
    home, robot = initialize("cli")
    answer = command(home, "task", "ask", "Reply briefly: what is two plus two?")
    (home / "answer.txt").write_text(answer)
    inspect(home, robot)
    home, robot = initialize("bevy")
    env = environment(home)
    env.update(CYB_WORLD="com", SOMA_ASK="Reply briefly: what is three plus four?",
               CYB_SHOT=str(home / "shot.png"), CYB_SHOT_AT="130", RUST_LOG="warn")
    with (home / "body.log").open("wb") as output:
        process = subprocess.Popen([str(GUI)], cwd=home, env=env, stdout=output,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        try:
            for interval in range(15):
                time.sleep(10)
                assert process.poll() is None, f"Bevy exited {process.returncode}"
                if interval % 3 == 2:
                    print(f"Bevy observation: {(interval + 1) * 10}s", flush=True)
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)
                    raise RuntimeError("owned Bevy body did not stop on SIGTERM")
    assert (home / "shot.png").is_file(), "Bevy did not render its screenshot"
    inspect(home, robot)
    print("PASS both actual bodies completed through the shared durable task host", flush=True)


if __name__ == "__main__":
    main()
