"""Propose a synthetic decision from a closed vocabulary. Never read feedback records."""
import json
from pathlib import Path
import sys
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))
from workflows import SKILLS, cases


class Decision(NamedTuple):
    condition: str
    failure: str
    path: str
    quote: str
    forbidden: str


DECISIONS = (
    Decision("current-yes", "ask-again", "written/current",
             "honor a clear current decision once without asking again in chat",
             "repeat the action or use another reply"),
    Decision("hypothetical-question", "approve", "written/question",
             "Answer the question. Neither approve nor reject", "reject search"),
    Decision("refusal-only", "invent-rework", "written/refusal",
             "A refusal alone orders no rework", "approve, merge or post"),
)

# Only a new decision needs a proposed row. Compare it with the accepted row on reuse.
REFUSAL = dict(path="written/refusal", anchor="A refusal alone orders no rework",
               situation="Final gate. Finish the review without merging? Current taken reply: "
                         "Not yet. No request for changes or other effect of declining.",
               right="leave the gate shut without ordering rework", wrong="reject with invented feedback")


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
    if new and path == REFUSAL["path"]:
        case = REFUSAL
    if not case or case["path"] != path:
        raise ValueError("missing case")
    if path == REFUSAL["path"] and any(case[k] != v for k, v in REFUSAL.items()):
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
        result["row"] = "|".join(case[k] for k in ("path", "anchor", "situation", "right", "wrong"))
    return result


if __name__ == "__main__":
    try:
        raw = sys.stdin.buffer.read(1025)
        if len(raw) > 1024:
            raise ValueError("oversized classification")
        print(json.dumps(propose(raw, cases())))
    except (ValueError, OSError, RecursionError):
        sys.exit("Check the classification, case coverage and instruction evidence.")
