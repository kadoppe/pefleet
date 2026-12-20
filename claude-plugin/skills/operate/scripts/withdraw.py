"""Read one pefleet state and report the next outstanding operation. See withdraw.md."""

import json
import subprocess
import sys


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def work_tip(work):
    branch, tree = work["branch"], work["worktree"]
    if work["status"] == "pending" and branch is None and tree is None:
        return None
    require(branch and tree, "cannot locate branch and worktree")

    def git(*args):
        return subprocess.check_output(
            ["git", "--no-optional-locks", "-C", tree, *args], text=True, timeout=10
        ).strip()

    ref = "refs/heads/" + branch
    require(git("symbolic-ref", "HEAD") == ref, "worktree changed branch")
    tip = git("rev-parse", "--verify", ref)
    require(tip and tip == work.get("commit", tip), "branch moved since review")
    require(not git("status", "--porcelain", "--untracked-files=all",
                    "--ignore-submodules=none"), "uncommitted work")
    return tip


def check(state, intent, home, goal, source, tracker, previous):
    if intent in ("refuse", "unclear"):
        return {"next": "leave" if intent == "refuse" else "ask"}
    require(intent in ("pause", "withdraw", "withdraw-close"), "unknown scope")
    queue = state["queue"]
    require(queue["problem"] is None and queue["home"] == home, "check queue")
    goals = state["goals"]
    require(isinstance(goals, list), "missing goals")
    matches = [g for g in goals if g["goal"] == goal]
    url = None if source == "-" else source
    scope = dict(home=home, goal=goal, source=url, intent=intent)
    before = json.loads(previous)
    if before is not None:
        require(before["scope"] == scope, "different request")
    if matches:
        require(len(matches) == 1 and matches[0]["from"] == url, "check goal and source")
        g = matches[0]
        require(g["busy_with"] is None, "worker or check busy")
        need = g["needs_person"]
        if g["status"] == "gate":
            require(need["why"] == "gate", "gate unavailable")
        if intent == "pause":
            require(g["status"] == "gate", "not at a gate")
            gate = {k: need[k] for k in ("gate", "since", "commit")}
            paused = need["paused_since"] is not None
            if before is not None:
                require(before["gate"] == gate, "different gate visit")
                require(paused or before["next"] != "paused", "pause ended")
            return dict(scope=scope, gate=gate, next="paused" if paused else "pause")
        require(before is None or before["next"] == "remove-keep", "goal reappeared")
        require(g["status"] in ("gate", "pending", "park"), "check goal status")
        work = {k: g[k] for k in ("status", "step", "since", "branch", "worktree")}
        if need and need["commit"]:
            work["commit"] = need["commit"]
    else:
        require(before is not None and intent != "pause", "no original goal")
        work = before["work"]

    for other in goals:
        if other["goal"] == goal:
            continue
        for wait in other["waits_for"]:
            if wait["kind"] == "after" and goal in wait["goals"]:
                raise ValueError(other["goal"] + " depends on this goal")
        if intent == "withdraw-close" and url and other["from"] == url:
            raise ValueError("another goal shares this issue")

    result = dict(scope=scope, work=work, tip=work_tip(work), absent=not matches)
    if before is not None:
        require(before["work"] == work and before["tip"] == result["tip"], "work changed")
    next_step = "remove-keep" if matches else "verified"
    if intent == "withdraw-close":
        issue = json.loads(tracker)
        if issue is None and not matches:
            return dict(result, next="blocked", reason="issue unavailable",
                        issue=before["issue"], state=before["state"])
        require(url and issue and issue["url"] == url and isinstance(issue["id"], str)
                and issue["id"], "check issue identity")
        result["issue"] = issue["id"]
        if before is not None:
            require(before["issue"] == issue["id"], "different issue")
            require(before["state"] != "CLOSED" or issue["state"] != "OPEN", "issue reopened")
        require(issue["state"] in ("OPEN", "CLOSED"), "unknown issue state")
        result["state"] = issue["state"]
        if not matches and issue["state"] == "OPEN":
            next_step = "close"
    return dict(result, next=next_step)


try:
    print(json.dumps(check(json.load(sys.stdin), *sys.argv[1:])))
except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
    print(json.dumps({"next": "blocked", "reason": str(error)}))
