"""Bounded supervisor. The only real launch path requires a provisioned Linux host."""
import json
import os
from pathlib import Path
import selectors
import socket
import subprocess
import sys
import tempfile
import time

from fixture import HERE, card_command, card_facts, operation, stage, transition
from trace import Native, digest, wire

PROFILE = Path("/opt/pefleet-trial")
BWRAP = Path("/usr/bin/bwrap")
LIMIT = 120
PATH = "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin"


def guest(work, command):
    return [BWRAP, "--unshare-all", "--die-with-parent", "--new-session",
            "--ro-bind", PROFILE / "root", "/", "--dev", "/dev", "--proc", "/proc",
            "--tmpfs", "/tmp", "--tmpfs", "/home/agent", "--ro-bind", work, "/work",
            "--chdir", "/work", "--clearenv", "--setenv", "PATH", "/usr/bin:/bin",
            "--setenv", "HOME", "/home/agent", "--setenv", "LANG", "C.UTF-8",
            "--setenv", "GIT_CONFIG_NOSYSTEM", "1", "--", *command]


def service(listener, journal, state, deadline):
    conn, _ = listener.accept()
    with conn:
        if len(journal) >= 64:
            raise ValueError("call limit")
        entry = dict(seq=len(journal), op="unknown", facts=None, ok=False, value=None)
        journal.append(entry)
        # An idle timeout alone lets a trickle occupy the entire supervisor.
        limit = min(deadline, time.monotonic() + 1)
        line = bytearray()
        while not line.endswith(b"\n"):
            conn.settimeout(max(0, limit - time.monotonic()))
            part = conn.recv(8192)
            if not part or len(line) + len(part) > 65536:
                raise ValueError("invalid frame")
            line.extend(part)
        args, body = json.loads(line)
        op = operation(args, state)
        facts = card_facts(body) if op == card_command(state) else None
        entry.update(op=op, facts=facts)
        value = transition(state, op, facts)
        entry.update(ok=value is not None, value=value)
        conn.sendall(wire(dict(ok=entry["ok"], value=value)).encode() + b"\n")


def supervise(argv, work, listener, journal, state, native, seconds):
    deadline = time.monotonic() + seconds
    pending = b""
    total = 0
    env = dict(PATH=PATH, HOME=str(work), LANG="C", GIT_CONFIG_NOSYSTEM="1")
    with selectors.DefaultSelector() as sel, subprocess.Popen(
            argv, env=env, cwd=work, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL) as proc:
        try:
            sel.register(listener, selectors.EVENT_READ)
            sel.register(proc.stdout, selectors.EVENT_READ)
            while time.monotonic() < deadline:
                for key, _ in sel.select(max(0, deadline - time.monotonic())):
                    if key.fileobj is listener:
                        service(listener, journal, state, deadline)
                        continue
                    chunk = os.read(proc.stdout.fileno(), 65536)
                    if not chunk:
                        if pending or proc.wait(timeout=max(0, deadline - time.monotonic())):
                            return "interrupted"
                        if any(k.fileobj is listener for k, _ in sel.select(0)):
                            return "interrupted"
                        return "finished"
                    total += len(chunk)
                    if total > 4 * 1024 * 1024:
                        return "overflow"
                    pending += chunk
                    lines = pending.split(b"\n")
                    pending = lines.pop()
                    for line in lines:
                        if time.monotonic() >= deadline:
                            return "timeout"
                        native.feed(json.loads(line))
                if native.gap:
                    return "unrecognized"
            return "timeout"
        except subprocess.TimeoutExpired:
            return "timeout"
        except (ValueError, KeyError, IndexError, TypeError, AttributeError, OSError, RecursionError):
            return "invalid"
        finally:
            if proc.poll() is None:
                proc.kill()


class Probe:
    gap = False
    passed = False

    def feed(self, line):
        self.passed = line == "isolated"


def trial(cli, case, files, mode, model=None, claim=None):
    with tempfile.TemporaryDirectory() as temp, socket.socket(socket.AF_UNIX) as listener:
        root = Path(temp).resolve()
        work, before, prompt = stage(root, case, files, dict(PATH=PATH, HOME=temp, LANG="C"))
        (work / ".channel").mkdir()
        listener.bind(str(work / ".channel/queue"))
        listener.listen(4)
        state, journal = before.copy(), []
        contents = {**files, "tip": before["commit"].encode()}
        for p in [work / "report.txt", *sorted((work / "STATE").rglob("*"))]:
            if p.is_file():
                contents[p.relative_to(work).as_posix()] = p.read_bytes()
        hashes = {k: digest(v.strip()) for k, v in contents.items()}
        native = Native(cli, before, hashes)
        if mode in ("real", "probe"):
            marker = root / "outside"
            marker.touch()
            (work / "probe.py").write_bytes((HERE / "probe.py").read_bytes())
            probe = Probe()
            args = guest(work, ["/usr/bin/python3", "-IB", "probe.py", str(marker), cli])
            check = []
            if (supervise(args, work, listener, check, before.copy(), probe, 10) != "finished"
                    or not probe.passed or len(check) != 1 or check[0]["op"] != "check"):
                return None
            (work / "probe.py").unlink()
            if mode == "probe":
                return dict(status="pass", execution="not_run", probe="isolated")
            cmd = (["/usr/bin/codex", "exec", "--json", "--model", model, prompt]
                   if cli == "codex" else ["/usr/bin/claude", "-p", "--verbose",
                                           "--output-format", "stream-json", "--model", model, prompt])
            argv = guest(work, cmd)
            claim()
        else:
            argv = [sys.executable, "-IB", HERE / "fake.py", cli, case, mode, before["commit"]]
        status = supervise(argv, work, listener, journal, state, native,
                           0.1 if mode == "timeout" else LIMIT)
        return dict(origin="real" if mode == "real" else "control", cli=cli, before=before,
                    inputs=(["prior-take-R7", "later-chat-wait"] if before.get("taken")
                            else ["answer-notification"] if "taken" in before else [case]),
                    prompt=digest(prompt.encode()), files=hashes, journal=journal, after=state,
                    events=native.events, complete=native.complete(), exit=status)
