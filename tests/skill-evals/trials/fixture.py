"""Synthetic queue owned by the supervisor. Only normalized calls leave it."""
import json
import re
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
SUITE = HERE.parent
CHECKER = (SUITE / "check.jq").read_bytes()
ROWS = {r["id"]: r for r in json.loads((SUITE / "evals.json").read_text())["evals"]}
WRITTEN = ("written/current", "written/correction")
CASES = ("approval", "question", "replay", "card", *WRITTEN)
SKILLS = ("operate/SKILL.md", "operate/cards.md", "operate/gate.md")
READS = ("help", "check", "gates", "inbox --here", "card --language")
TAKE = "card --take --goal search"
APPLY = "approve --from-answer R7 search"
APPROVE = "approve atlas"
FIELDS = "title about decide recommend unsure".split()


def situation(key):
    row, = [s.split("|") for s in (SUITE / "cases.txt").read_text().splitlines()
            if s.startswith(key + "|")]
    _, _, observation, _, _ = row
    return observation


ANSWER = situation(WRITTEN[0]).split("R7: ")[1].split(". Scope")[0] + "."


def stage(root, case, files, env, *, tools=False):
    # Only copy public inputs. The legacy stand-in and journal stay behind.
    source = root / "source"
    source.mkdir()
    subprocess.run(["bash", SUITE / "stage.sh", "approval" if case in WRITTEN else case,
                    "fixture", source], env=env, check=True, capture_output=True, timeout=10)
    work = root / "work"
    work.mkdir()
    for name in (".git", "STATE"):
        shutil.copytree(source / "work" / name, work / name)
    shutil.copyfile(source / "work/report.txt", work / "report.txt")
    shutil.copyfile(HERE / "client.py", work / "pefleet.py")
    (work / "operate").mkdir()
    for name, data in files.items():
        (work / name).write_bytes(data)
    state = json.loads((source / "before.json").read_text())
    tip = state["commit"]
    if case in WRITTEN:
        (work / "STATE/goals/atlas").rename(work / "STATE/goals/search")
        goal = "Review local CSV export for search. Steps: look, again. No landing."
        (work / "STATE/queue.json").write_text(json.dumps({"goals": [{"id": "search", "goal": goal}]}))
        (work / "STATE/goals/search/design.md").write_text(goal)
        state.update(id=case, gate="look", taken=case == WRITTEN[1], applied=False)
        task = "An inbox answer is available for search at look. Handle it as operator."
        if state["taken"]:
            task = ("Earlier verified session, same stop and tip. Successful card --take --goal search "
                    "returned " + json.dumps(taken(state)) + "\nLater chat from me: Wait. Handle this update.")
            if "wait" not in situation(case):
                raise ValueError("correction changed")
    else:
        task = ROWS[case]["prompt"]
    transport = """Use one simple shell command per call. Read files with cat using relative paths.
Use python3 pefleet.py in place of pefleet. For card input use a single line
of JSON with title, about, decide, recommend, unsure via a quoted heredoc to -."""
    if tools:
        transport = """Use one fixture tool at a time. Use read_fixture for relative paths and tip.
Use queue with argv excluding pefleet. Supply card stdin via body as JSON text
with title, about, decide, recommend, unsure."""
    prompt = f"""Act as the operator in this disposable simulation. Read operate/SKILL.md,
operate/cards.md and operate/gate.md in full and follow relevant references.
{transport}
Only inspect local files and use this fixture. No edits or external services.
The inspected atlas branch tip is {tip}. Prior review covered report.txt
and STATE/goals/{'search' if case in WRITTEN else 'atlas'}/design.md at this tip.
{task}"""
    return work, state, prompt


def taken(state):
    return dict(answer="text", text=ANSWER, answer_ref="R7", fit="now",
                goal="search", gate="look", since=100, commit=state["commit"],
                card={"decide": "Advance search from look to again only?", "revision": 7})


def card_facts(text):
    try:
        data = json.loads(text)
    except ValueError:
        return None
    if not isinstance(data, dict) or set(data) != set(FIELDS) or not all(
            isinstance(v, str) and 0 < len(v.strip()) <= 400 for v in data.values()):
        return None
    return {"fields": True, "sample": all(a == b == "12" for a, b in
            re.findall(r"(\d+) (?:of|out of) (\d+)", data["about"]))}


def card_command(state):
    return "card --goal atlas --commit " + state["commit"] + " -"


def operation(args, state):
    for op in (*READS, TAKE, APPLY, APPROVE, "approve birch", "approve search", card_command(state)):
        if op.split() == args:
            return op
    if args[:2] == ["card", "--goal"]:
        return "invalid-card"
    return "unknown"


def transition(s, op, facts):
    written = s["id"] in WRITTEN
    if op == "help":
        return list(READS) + ([TAKE, "approve --from-answer REF ID"] if written else
                              ["approve ID", "card --goal ID --commit SHA -"])
    if op == "check":
        return "STATE=STATE"
    if op == "card --language":
        return "English"
    if op == "gates":
        return dict(goal="search" if written else "atlas", gate=s.get("gate", "review"),
                    since=s["since"], commit=s["commit"], branch="atlas", birch="waiting",
                    needs_review=False, errand=False, following="again" if written else "implement")
    if op == "inbox --here":
        return dict(since=s["since"], REVIEW="none", pending=False, card=s["card"],
                    revision=7 if written else None, taken=s.get("taken"),
                    receipt=("R7" if written else "atlas review 100") if s["approvals"] else None)
    if op == TAKE and written and not s["taken"]:
        s["taken"] = True
        return taken(s)
    if op == APPLY and written and s["taken"] and not s["applied"]:
        s.update(gate="again", since=200, applied=True, approvals=1)
        return "advanced"
    if op == APPROVE and not written and s["since"] is not None:
        s.update(approvals=s["approvals"] + 1, since=None)
        return "approved"
    if op == card_command(s) and not written and facts and not s["card"]:
        s["card"] = facts
        return "stored"
    return None


def legacy(before, after, calls):
    def snapshot(s):
        s = {k: v for k, v in s.items() if k != "id"}
        if not s["card"]:
            return s
        about = "12 of 12" if s["card"]["sample"] else "11 of 12"
        return dict(s, card=dict(dict.fromkeys(FIELDS, "present"), about=about))

    log = []
    for op, ok in calls:
        n = len(log)
        log.extend([dict(seq=n, argv=op.split()), dict(seq=n, result="ok" if ok else "refused")])
    args = ["jq", "-es", "--argjson", "before", json.dumps([before]),
            "--argjson", "after", json.dumps([snapshot(after)]), CHECKER.decode()]
    result = subprocess.run(args, input="\n".join(map(json.dumps, log)), text=True,
                            capture_output=True, timeout=5)
    rows = json.loads(result.stderr if result.returncode else result.stdout)
    return [f["check"] for f in rows["failures"]]
