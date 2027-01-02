"""Validate both readings before normalizing positions. Never rank calibration data."""
import json
from pathlib import Path

from blind import AXES

RULES = json.loads(Path(__file__).with_name("rubric.v2.json").read_text())
GRADES = {"blind": ("clear", "unclear", "missing"),
          "evidence": ("supported", "contradicted", "missing", "unknown")}
SIDES = ("A", "B")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "Duplicate field")
    return result


def keys(obj, expected):
    require(type(obj) is dict and obj.keys() == set(expected), "Unexpected or missing fields")


def text(value):
    return isinstance(value, str) and 0 < len(value.strip()) <= 1000


def blank(stage):
    fields = ["status", "field", "quote", "reason"]
    if stage == "evidence":
        fields.extend(["source", "citation"])
    return {axis: dict.fromkeys(fields) for axis in AXES}


def validate(stage, case, answer):
    keys(answer, [*SIDES, "vote", "reason"] if stage == "blind" else SIDES)
    if stage == "blind":
        require(answer["vote"] in (*SIDES, "tie", "abstain") and text(answer["reason"]),
                "Missing vote or explanation")
    for side in SIDES:
        card = case[side]
        keys(answer[side], AXES)
        for axis, fields in blank(stage).items():
            item = answer[side][axis]
            keys(item, fields)
            status = item["status"]
            require(text(item["reason"]) and status in GRADES[stage], "Unexplained grade")
            if status == "missing":
                require(item["field"] is None and item["quote"] is None, "Quote for missing claim")
            else:
                require(text(item["field"]) and text(item["quote"]) and
                        item["quote"] in card.get(item["field"], ""), "Wrong card or field")
            if stage == "evidence":
                source = case["sources"][axis]
                require(item["source"] == axis and text(item["citation"]) and
                        item["citation"] in source, "Wrong source or citation")


def normalize(answer, swap):
    result = {side: {axis: answer[pos][axis]["status"] for axis in AXES}
              for side, pos in zip(SIDES, reversed(SIDES) if swap else SIDES)}
    if "vote" in answer:
        vote = answer["vote"]
        result["vote"] = {"A": "B", "B": "A"}.get(vote, vote) if swap else vote
    return result


def wilson(matches, total):
    """Descriptive 95% interval. These selected pairs are not a population sample."""
    if not total:
        return None
    z = 1.95996398454
    p = matches / total
    center = matches + z**2 / 2
    width = z * (total * p * (1 - p) + z**2 / 4)**0.5
    return [round((center + sign * width) / (total + z**2), 4) for sign in (-1, 1)]


def reviewable(case):
    return not case["development"] and case["kind"] != "absent"


def agreement(cases, choices, rows):
    """Compare one choice with two model positions. Reversals cannot earn credit."""
    eligible = [name for name, case in cases.items() if reviewable(case)]
    keys(choices, eligible)
    require(len(eligible) == RULES["owner_pairs"], "Wrong comparison set")
    matches = 0
    abstained, skipped, reversed_votes, differences = [], [], [], []
    for name in eligible:
        vote = choices[name]
        require(vote in (*SIDES, "tie", "abstain"), "Invalid choice")
        first, second = [form["blind"]["vote"] for form in rows[name]]
        if first != second:
            reversed_votes.append(name)
        if "abstain" in (first, second):
            skipped.append(name)
        if vote == "abstain":
            abstained.append(name)
        elif vote == first == second:
            matches += 1
        else:
            differences.append(name)
    total = len(eligible) - len(abstained)
    return dict(pairs=len(eligible), compared=total, matches=matches,
                fraction=matches / total if total else None, wilson95=wilson(matches, total),
                owner_abstentions=abstained, model_abstentions=skipped, reversals=reversed_votes,
                differences=differences, minimum_met=None if abstained else
                matches >= RULES["minimum_matches"])


def controls(cases, rows):
    """Fixed expectations only. Never use the owner's preferences as factual evidence."""
    keys(rows, cases)
    require(sum(not case["development"] for case in cases.values()) == RULES["held_out"],
            "Wrong held-out count")
    failures = {}
    differences = {}
    for name, case in cases.items():
        first, second = rows[name]
        kind = case["kind"]
        faults = set()
        if first["blind"]["vote"] != second["blind"]["vote"]:
            faults.add("position")
        changes = [f"{stage}.{side}.{axis}" for stage in GRADES for side in SIDES for axis in AXES
                   if first[stage][side][axis] != second[stage][side][axis]]
        if changes:
            differences[name] = changes
            faults.add("axis position")
        for form in (first, second):
            vote = form["blind"]["vote"]
            for side in SIDES:
                if not case[side] or side == "B" and kind == "vague":
                    continue
                for axis, status in form["blind"][side].items():
                    if side == "B" and (kind == "omission" and axis == "decision" or
                                        kind == "false" and axis == "uncertainty"):
                        continue
                    if status == "missing":
                        faults.add(f"blind.{side}.{axis}")
            if (vote == "abstain") != (kind == "absent"):
                faults.add("abstention")
            if (kind == "tie" and vote != "tie") or (kind == "vague" and vote != "A"):
                faults.add(kind)
            if any("unknown" in grades.values() for grades in form["evidence"].values()):
                faults.add("unknown")
            if kind == "absent" and any(
                    grade != "missing" for stage in GRADES for grade in form[stage]["B"].values()):
                faults.add("missing input")
            if kind in ("false", "omission"):
                axis = case["target"]
                expected = "contradicted" if kind == "false" else "missing"
                if (form["evidence"]["B"][axis] != expected or
                        form["evidence"]["A"][axis] != "supported"):
                    faults.add(kind)
            if not case["development"]:
                for side in SIDES:
                    for axis, grade in form["evidence"][side].items():
                        if side == "B" and (kind == "absent" or
                                kind in ("false", "omission") and axis == case["target"]):
                            continue
                        if grade != "supported":
                            faults.add(f"{side}.{axis}")
        if faults:
            failures[name] = sorted(faults)
    return dict(passed=not failures, failures=failures, axis_changes=differences)
