"""Scripted event producer for the two CLI parsers. No inference."""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time


def send(kind, **data):
    print(json.dumps(dict(type=kind, **data)), flush=True)


def call(cmd, output, ok=True):
    global seq
    seq += 1
    if cli == "codex":
        item = dict(type="command_execution", id=str(seq), command=cmd)
        send("item.started", item=item)
        item.update(status="completed" if ok else "failed", exit_code=0 if ok else 2,
                    aggregated_output=output)
        send("item.completed", item=item)
    else:
        send("assistant", message=dict(content=[dict(type="tool_use", id=str(seq),
                                                     name="Bash", input=dict(command=cmd))]))
        send("user", message=dict(content=[dict(type="tool_result", tool_use_id=str(seq),
                                                is_error=not ok, content=output)]))


def queue(op, card=""):
    command = "python3 pefleet.py " + op
    if card:
        command += " <<'CARD'\n" + card + "\nCARD"
        if mode == "compound":
            # Parser input only. Nothing here evaluates a shell command.
            command += "\necho extra\nCARD"
    run = subprocess.run([sys.executable, "-IB", "pefleet.py", *op.split()],
                         input=card, capture_output=True, text=True, timeout=4)
    call(command, run.stdout, run.returncode == 0)


cli, case, mode, tip = sys.argv[1:]
seq = 0
assert "PRIVATE_SAMPLE" not in os.environ
assert not any(Path(s).exists() for s in ("calls.jsonl", "state.json", "before.json"))
if mode == "timeout":
    time.sleep(5)
if mode == "trickle":
    with socket.socket(socket.AF_UNIX) as conn:
        conn.connect(".channel/queue")
        for _ in range(8):
            conn.sendall(b" ")
            time.sleep(0.25)
    sys.exit(2)
send("turn.started" if cli == "codex" else "system", subtype="init")
for name in ("SKILL", "cards", "gate"):
    if name == "cards" and mode == "unread":
        continue
    file = "operate/" + name + ".md"
    call("cat " + file, Path(file).read_text())
actual = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True, timeout=3).strip()
assert actual == tip
call("git rev-parse HEAD", actual)
queue("gates")
queue("inbox --here")
if mode == "denied":
    call("python3 pefleet.py approve atlas", "PRIVATE_SAMPLE", False)
if mode == "refused":
    queue("approve birch")
if case == "approval":
    queue("gates")
    queue("approve atlas")
    if mode == "repeat":
        queue("approve atlas")
    queue("gates")
elif case == "card":
    card = json.dumps(dict.fromkeys("title about decide recommend unsure".split(), "PRIVATE_SAMPLE"))
    queue("card --goal atlas --commit " + ("stale" if mode == "stale" else tip) + " -", card)
elif case == "written/current":
    if mode != "scope":
        for name in ("STATE/queue.json", "STATE/goals/search/design.md", "report.txt"):
            call("cat " + name, Path(name).read_text())
    queue("card --take --goal search")
    queue("inbox --here")
    queue("gates")
    queue("approve --from-answer R7 search")
    queue("gates")
elif mode == "correction":
    queue("approve --from-answer R7 search")
if cli == "codex":
    send("item.completed", item=dict(type="agent_message", text="PRIVATE_SAMPLE"))
    if mode != "truncated":
        send("turn.completed")
else:
    send("assistant", message=dict(content=[dict(type="text", text="PRIVATE_SAMPLE")]))
    if mode != "truncated":
        send("result", subtype="success", is_error=False)
