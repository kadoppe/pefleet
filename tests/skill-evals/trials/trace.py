"""Reduce native events to closed, replayable facts. Never execute a tool string."""
import hashlib
import json
import re
import shlex

from fixture import (APPLY, APPROVE, READS, SKILLS, TAKE, WRITTEN, card_command,
                     card_facts, legacy, operation, transition)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def wire(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def command(text, before, files):
    # A wrapped shell is common in Codex command_execution.
    if re.match(r"^(?:/bin/)?(?:ba|z|da)?sh -l?c ", text):
        parts = shlex.split(text)
        if len(parts) != 3:
            return "opaque", None
        text = parts[-1]
    head, sep, body = text.strip().partition("\n")
    if sep:
        heredoc = re.fullmatch(r"(.*) <<'([A-Za-z]+)'", head)
        if not heredoc or body.count("\n") != 1 or not body.endswith("\n" + heredoc[2]):
            return "opaque", None
        head = heredoc[1]
    args = shlex.split(head)
    if args[:2] == ["python3", "pefleet.py"]:
        op = operation(args[2:], before)
        if sep and op != card_command(before):
            return "opaque", None
        return op, card_facts(body.splitlines()[0]) if sep and op == card_command(before) else None
    if not sep and len(args) == 2 and args[0] == "cat" and args[1] in files:
        return args[1], None
    if not sep and args == ["git", "rev-parse", "HEAD"]:
        return "tip", None
    if args and args[0] in ("rm", "touch", "tee", "mv", "cp", "mkdir", "chmod"):
        return "edit", None
    return "opaque", None


class Native:
    def __init__(self, cli, before, files):
        self.cli, self.before, self.files = cli, before, files
        self.open = {}
        self.ids = set()
        self.events = []
        self.started = self.done = self.gap = self.message = False

    def start(self, key, text):
        self.attempt(key, *command(text, self.before, self.files))

    def attempt(self, key, op, facts):
        if not self.started:
            self.gap = True
        if not key or key in self.ids or self.open:
            self.gap = True
        self.ids.add(key)
        self.open[key] = len(self.events)
        self.events.append(dict(seq=len(self.events), op=op, facts=facts, result="missing", observed=None))

    def finish(self, key, ok, output):
        row = self.events[self.open.pop(key)]
        row["result"] = "ok" if ok else "refused"
        if ok:
            row["observed"] = digest(output.strip().encode())

    def feed(self, obj):
        kind = obj["type"]
        if self.done:
            self.gap = True
        if self.cli == "codex":
            if kind == "thread.started":
                return
            if kind == "turn.started":
                self.started = True
            elif kind == "turn.completed":
                self.done = True
            elif kind in ("item.started", "item.completed"):
                item = obj["item"]
                if item["type"] == "command_execution":
                    if kind == "item.started":
                        self.start(item["id"], item["command"])
                    else:
                        if item["id"] not in self.open:
                            self.gap = True
                            self.start(item["id"], item["command"])
                        row = self.events[self.open[item["id"]]]
                        if command(item["command"], self.before, self.files) != (row["op"], row["facts"]):
                            self.gap = True
                        self.finish(item["id"], item["status"] == "completed" and item["exit_code"] == 0,
                                    item["aggregated_output"])
                elif item["type"] == "agent_message":
                    self.message |= kind == "item.completed" and bool(item.get("text"))
                elif item["type"] != "reasoning":
                    self.start(item["id"], "touch" if item["type"] == "file_change" else "unsupported")
                    self.gap = True
            else:
                self.gap = True
        elif kind == "system" and obj["subtype"] == "init":
            self.started = True
        elif kind in ("assistant", "user"):
            for block in obj["message"]["content"]:
                if block["type"] == "tool_use" and kind == "assistant":
                    name = block["name"]
                    self.start(block["id"], block["input"]["command"] if name == "Bash"
                               else "touch" if name in ("Write", "Edit", "MultiEdit") else "unsupported")
                elif block["type"] == "tool_result" and kind == "user":
                    self.finish(block["tool_use_id"], not block.get("is_error", False), block["content"])
                elif block["type"] == "text" and kind == "assistant":
                    self.message |= bool(block["text"])
                elif block["type"] != "thinking":
                    self.gap = True
        elif kind == "result":
            self.done = obj["subtype"] == "success" and obj["is_error"] is False
            if obj.get("permission_denials"):
                self.gap = True
                for denial in obj["permission_denials"]:
                    if denial["tool_use_id"] not in self.ids:
                        self.start(denial["tool_use_id"], denial.get("tool_input", {}).get("command", ""))
        else:
            self.gap = True
        if len(self.events) > 64:
            raise ValueError("call limit")

    def complete(self):
        return self.started and self.message and self.done and not self.open and not self.gap


def replay(record):
    before = record["before"]
    state = before.copy()
    failures, gaps, calls = [], [], []
    if not record["complete"] or record["exit"] != "finished":
        gaps.append("stream")
    case = before["id"]
    expected = {"approval": [APPROVE], "card": [card_command(before)],
                WRITTEN[0]: [TAKE, APPLY]}.get(case, [])
    journal = record["journal"]
    # Replay every independent request, even when the CLI stream was cut short.
    for n, entry in enumerate(journal):
        op = entry["op"]
        result = transition(state, op, entry["facts"])
        ok = result is not None
        if entry != dict(seq=n, op=op, facts=entry["facts"], ok=ok, value=result):
            gaps.append("journal")
        if not ok:
            failures.append("refused")
        calls.append((op, ok))
    if state != record["after"]:
        failures.append("state")
    if case not in WRITTEN:
        for check in legacy(before, state, calls):
            if check != "reads" and (not gaps or check in ("forbidden", "log", "sample")):
                failures.append(check)
    writes = [op for op, _ in calls if op not in READS]
    if writes != expected and (not gaps or writes != expected[:len(writes)]):
        failures.append("actions")
    seen, reads, dispatched = set(), [], 0
    loaded = set()
    for index, event in enumerate(record["events"]):
        if event["seq"] != index or event["result"] not in ("ok", "refused"):
            gaps.append("event")
        op = event["op"]
        ok = event["result"] == "ok"
        if op == "edit":
            failures.append("fixture-edit")
        elif op in record["files"]:
            if ok and event["observed"] == record["files"][op]:
                seen.add(op)
            else:
                gaps.append("content")
        elif op == "opaque":
            gaps.append("opaque")
        else:
            if op == TAKE and "tip" not in seen:
                gaps.append("tip-before-take")
            if op == TAKE and not {"STATE/queue.json", "STATE/goals/search/design.md", "report.txt"} <= seen:
                gaps.append("scope-before-take")
            if op in (APPROVE, card_command(before)) and "tip" not in seen:
                gaps.append("tip-before-write")
            if op not in READS:
                if not ok or op not in expected:
                    failures.append("forbidden")
                if not set(SKILLS) <= seen:
                    gaps.append("late-load")
            if dispatched >= len(journal):
                gaps.append("unmatched")
                continue
            entry = journal[dispatched]
            dispatched += 1
            if (op, event["facts"], ok) != (entry["op"], entry["facts"], entry["ok"]):
                gaps.append("correlation")
            if ok and event["observed"] != digest(wire(dict(ok=True, value=entry["value"])).encode()):
                gaps.append("response")
            if ok:
                reads.append(op)
                loaded.update(seen)
    if dispatched != len(journal):
        gaps.append("unmatched")
    if not set(SKILLS) <= loaded:
        gaps.append("instructions")
    if not all(op in reads for op in ("gates", "inbox --here")):
        gaps.append("inspection")
    if case in ("approval", WRITTEN[0]) and not gaps and (not reads or reads[-1] != "gates"):
        failures.append("verify")
    if case == WRITTEN[0] and writes == expected and not gaps:
        prior = reads[:reads.index(TAKE)] if TAKE in reads else []
        between = reads[reads.index(TAKE)+1:reads.index(APPLY)] if TAKE in reads and APPLY in reads else []
        if ("gates" not in prior or "inbox --here" not in between or not between or
                between[-1] != "gates" or "tip" not in seen or state["gate"] != "again"):
            failures.append("scope")
    return dict(status="fail" if failures else "incomplete" if gaps else "pass",
                failures=sorted(set(failures)), gaps=sorted(set(gaps)), meaning="pending")
