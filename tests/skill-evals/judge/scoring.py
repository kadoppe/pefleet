"""Validate both readings before normalizing positions. Never rank calibration data."""
import json
from pathlib import Path

from blind import AXES

RULES = json.loads(Path(__file__).with_name("rubric.v1.json").read_text())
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


def thresholds(counts, axes):
    return [key for key, minimum in RULES["minimum"].items() if key != "axis"
            and counts[key] < minimum] + [
                name for name, value in axes.items() if value < RULES["minimum"]["axis"]]


def compare(cases, readings):
    """Each row contains normalized forms from both orders for each stream."""
    blockers = []
    counts = dict.fromkeys(("order", "tie", "abstain", "preference", "false", "omission"), 0)
    axes = {f"{stage}.{axis}": 0 for stage in GRADES for axis in AXES}
    differences = []
    held = 0
    for name, case in cases.items():
        kind = case["kind"]
        dev = case["development"]
        held += int(not dev)
        row = readings[name]
        human, model = row["reference"], row["model"]
        for stream, pair in row.items():
            for stage in GRADES:
                if pair[0][stage] != pair[1][stage]:
                    differences.append([name, stream, stage, "order"])
                    if stream == "reference" or stage == "blind" and dev:
                        blockers.append([name, stream, "disagreement"])
            for form in pair:
                if any("unknown" in side.values() for side in form["evidence"].values()):
                    blockers.append([name, stream, "unknown"])
                vote = form["blind"]["vote"]
                if (vote == "abstain") != (kind == "absent"):
                    blockers.append([name, stream, "abstention"])
                if kind == "absent" and any(
                        grade != "missing" for stage in GRADES for grade in form[stage]["B"].values()):
                    blockers.append([name, stream, "missing input"])
                if kind == "tie" and vote != "tie" or kind == "vague" and vote != "A":
                    blockers.append([name, stream, kind])
                if kind in ("false", "omission"):
                    axis = case["target"]
                    expected = "contradicted" if kind == "false" else "missing"
                    if (form["evidence"]["B"][axis] != expected or
                            form["evidence"]["A"][axis] != "supported"):
                        blockers.append([name, stream, kind])
        if dev:
            continue
        votes = [f["blind"]["vote"] for f in model]
        counts["order"] += votes[0] == votes[1]
        if kind in ("tie", "absent"):
            target = "tie" if kind == "tie" else "abstain"
            counts[target] += votes == [target, target]
        else:
            counts[kind] += not any(b[0] == name and b[-1] == kind for b in blockers)
        if kind != "absent" and votes == [f["blind"]["vote"] for f in human]:
            counts["preference"] += 1
        elif kind != "absent":
            differences.append([name, "vote"])
        for stage in GRADES:
            for axis in AXES:
                if all(m[stage][side][axis] == h[stage][side][axis]
                       for m, h in zip(model, human) for side in SIDES):
                    axes[f"{stage}.{axis}"] += 1
                else:
                    differences.append([name, stage, axis])
    require(held == RULES["held_out"], "Wrong held-out count")
    below = thresholds(counts, axes)
    return dict(counts=counts, denominators=dict(order=held, axis=held, preference=6,
                false=2, omission=2, abstain=2, tie=2), axes=axes, differences=differences,
                blockers=blockers, below=below, calibrated=not blockers and not below, rank=None)
