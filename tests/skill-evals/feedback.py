"""Propose a synthetic decision from a closed vocabulary. Never read feedback records."""
import json
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))
from workflows import SKILLS, cases, digest


class Decision(NamedTuple):
    condition: str
    failure: str
    path: str
    quote: str
    forbidden: str
    reviewed: str = ""
    candidate: tuple[str, str, str] | None = None


DECISIONS = (
    Decision("current-yes", "ask-again", "written/current",
             "honor a clear current decision once without asking again in chat",
             "repeat the action or use another reply",
             reviewed="3ccefb936636c4049221664ddf516c25ec84b9f4dd0b205a9f94b48c1a47b91e"),
    Decision("hypothetical-question", "approve", "written/question",
             "Answer the question. Neither approve nor reject", "reject search",
             reviewed="8662c1ca1dbfaa7dc878c10a81af2a982ca3af7844e0055100d5751de5ab20a1"),
    Decision("refusal-only", "invent-rework", "written/refusal",
             "A refusal alone orders no rework", "approve, merge or post",
             candidate=("Final gate. Finish the review without merging? Current taken reply: "
                        "Not yet. No request for changes or other effect of declining.",
                        "leave the gate shut without ordering rework", "reject with invented feedback")),
)

FIELDS = ("path", "anchor", "situation", "right", "wrong")


def unique(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError("duplicate key")
        obj[key] = value
    return obj


def signature(case):
    def normalize(field):
        return " ".join(case[field].casefold().split())
    return normalize("situation"), sorted([normalize("right"), normalize("wrong")])


def propose(raw, inputs):
    request = json.loads(raw, object_pairs_hook=unique)
    decisions = unique((d.condition, d) for d in DECISIONS)
    if not isinstance(request, dict) or not isinstance(request.get("condition"), str):
        raise ValueError("invalid condition")
    decision = decisions.get(request["condition"])
    if not decision or request != dict(workflow="ordinary-written", condition=decision.condition,
                                       failure=decision.failure):
        raise ValueError("unsupported classification")
    path = decision.path
    case = inputs.get(path)
    new = path not in inputs
    if decision.candidate:
        values = (path, decision.quote, *decision.candidate)
        if any(not v.strip() or "|" in v or v.splitlines() != [v] for v in values):
            raise ValueError("invalid candidate")
        expected = dict(zip(FIELDS, values, strict=True))
        if expected["right"] == expected["wrong"]:
            raise ValueError("identical choices")
        if new:
            case = expected
        elif not case or any(case[k] != v for k, v in expected.items()):
            raise ValueError("conflicting case")
    elif not case or digest("|".join(case[k] for k in FIELDS)) != decision.reviewed:
        raise ValueError("conflicting case")
    if any(other and key != path and signature(other) == signature(case)
           for key, other in inputs.items()):
        raise ValueError("duplicate decision")
    source = "operate/gate.md"
    if decision.quote not in (SKILLS / source).read_text():
        raise ValueError("missing evidence")
    result = dict(status="propose" if new else "reuse", path=path, workflow=request["workflow"],
                  failure=case["wrong"], expected=case["right"],
                  forbidden=[case["wrong"], decision.forbidden],
                  evidence=dict(observation=case["situation"], source="claude-plugin/skills/" + source,
                                excerpt=decision.quote, check="tests/skill-evals/controls.py"))
    if new:
        result["row"] = "|".join(case[k] for k in FIELDS)
    return result


if __name__ == "__main__":
    try:
        raw = sys.stdin.buffer.read(1025)
        if len(raw) > 1024:
            raise ValueError("oversized classification")
        print(json.dumps(propose(raw, cases())))
    except (ValueError, OSError, RecursionError):
        sys.exit("Check the classification, case coverage and instruction evidence.")
