"""Failure injections only. No human labels, quality scores or persistent reviews."""
import copy
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path
from unittest.mock import patch

import local
import provider
from scoring import (GRADES, RULES, SIDES, agreement, blank, controls, normalize,
                     reviewable, validate, wilson)
from types import SimpleNamespace


def rejected(function, *args):
    try:
        function(*args)
    except (ValueError, subprocess.TimeoutExpired):
        return True
    raise AssertionError("Accepted bad control")


def fixture(case, stage):
    answer = {}
    for side in SIDES:
        card = case[side]
        answer[side] = blank(stage)
        for axis, item in answer[side].items():
            if card:
                item.update(status="clear" if stage == "blind" else "supported",
                            field="title", quote=card["title"], reason="Synthetic check")
            else:
                item.update(status="missing", reason="No input")
            if stage == "evidence":
                item.update(source=axis, citation=case["sources"][axis])
    if stage == "blind":
        answer.update(vote="tie" if case["A"] and case["B"] else "abstain", reason="Control")
    return answer


def boundary(work):
    def replay(command, *, cwd, env, **options):
        assert command[0] == "promptfoo" and options["timeout"] == 30
        assert "--no-share" in command and "--no-write" in command and "--no-cache" in command
        with patch.object(provider, "__file__", str(cwd / "provider.py")):
            response = provider.call_api("trial", {}, {})
        rows = [dict(success=True, response=response)]
        (cwd / "result.json").write_text(json.dumps(dict(results=dict(results=rows))))

    with patch.object(local.subprocess, "run", replay):
        local.checked('{"vote":"tie"}', {"vote": None}, work, {})
    with patch.object(local, "SCRATCH", work), patch.object(local.subprocess, "run") as run:
        run.side_effect = subprocess.TimeoutExpired("stand-in", 60)
        timeout = rejected(local.ask, "trial", {}, None, {}, {}, [], b"")
        run.side_effect = None
        run.return_value.stdout = '{"finish":"length"}'
        truncated = rejected(local.ask, "trial", {}, None, {}, {}, [], b"")
    return dict(timeout=timeout, truncated=truncated)


def model_controls(api, args, manifest, cases, work):
    """Replace all child processes. Never import an inference library."""
    trial = copy.copy(args)
    trial.out = work / "simulation"
    trial.out.mkdir()
    trial.manifest = api.save(trial.out / "manifest.json", manifest)
    trial.provider = "stand-in"
    trial.model = work / "stand-in"
    trial.model.write_bytes(b"GGUF stand-in")
    trial.sha256 = hashlib.sha256(trial.model.read_bytes()).hexdigest()
    calls = []

    def simulate(prompt, shape, model, settings, env, trace, adapter):
        request = json.loads(prompt)
        case = request["pair"]
        stage = "evidence" if "sources" in case else "blind"
        assert (trial.out / "model-blind.json").exists() == (stage == "evidence")
        calls.append(stage)
        form = fixture(case, stage)
        if "vote" in shape:
            return {key: form[key] for key in shape}
        return form[request["task"][-1]]

    def replace(*unused):
        trial.model.write_bytes(b"GGUF changed")
        return {}

    params = (trial, manifest, cases, api.display, api.save, api.seal, trial.model,
              local.identity(trial.model), b"", {}, {})
    with patch.object(local, "ask", simulate):
        receipt = local.measure(*params)
        assert calls == ["blind"] * 72 + ["evidence"] * 48
        record = api.verify_run(trial.out, manifest, receipt["model_receipt"])
        (trial.out / "manifest.json").write_text("{}")
        assert rejected(api.verify_run, trial.out, manifest, receipt["model_receipt"])
        assert len(api.collect(manifest, record, cases)) == 12
        tampered = copy.deepcopy(record)
        first = next(iter(tampered["blind"][0]["questions"].values()))
        first["sources"] = {}
        assert rejected(api.collect, manifest, tampered, cases)
        assert rejected(api.collect, manifest, dict(record, blind=record["blind"][::-1]), cases)
        trial.out = work / "replacement"
        trial.out.mkdir()
        with patch.object(local, "ask", replace):
            assert rejected(local.measure, *params)
        assert not (trial.out / "model.json").exists()


def owner_controls(api, work, folder, blocked):
    out = work / "review"
    language = "ja" if folder else "en"
    api.prepare(out, language, folder)
    plan, cases = api.reopen(out)
    sheet = out / "review.txt"
    text, order = api.sheet(plan, cases)
    assert len(order) == 6 and sum(swap for _, swap in order) == 3
    assert sheet.read_text(encoding="utf-8") == text
    assert all(reviewable(cases[name]) and name not in text for name, _ in order)
    assert all(s not in text for s in ("Windows", "sources", "supported", "model.json"))
    blocked["unfilled"] = rejected(api.freeze, out, plan, cases, "fixture")
    blocked["duplicate"] = rejected(api.unique, [("a", 1), ("a", 2)])
    # Synthetic marks exercise parsing and persistence only in a temporary fixture directory.
    for index, mark in enumerate("AB=?BA", 1):
        text = text.replace(f"{index}  [ ]", f"{index}  [{mark}]")
    sheet.write_text(text, encoding="utf-8")
    labels = api.freeze(out, plan, cases, "fixture")
    for (name, swap), mark in zip(order, "AB=?BA"):
        expected = {"=": "tie", "?": "abstain"}.get(mark, mark)
        if swap and mark in SIDES:
            expected = "B" if mark == "A" else "A"
        assert labels["choices"][name] == expected
    blocked["fixture_as_owner"] = rejected(api.evaluate, None, plan, cases, labels)
    changed = copy.deepcopy(plan["mapping"])
    changed[1] = changed[0]
    blocked["swapped"] = rejected(api.validate_mapping, changed, cases)
    with patch.dict(RULES, version=0):
        blocked["changed_rubric"] = rejected(api.reopen, out)
    blocked["leak"] = rejected(api.parse_choices, text + "sources", plan, cases)
    sheet.write_text(text.replace("[A]", "[B]"), encoding="utf-8")
    blocked["altered"] = rejected(api.freeze, out, plan, cases, "fixture")
    sheet.write_text(text, encoding="utf-8")
    blocked["translation"] = rejected(api.inputs, "ja", work)
    for case in cases.values():
        answer = fixture(case, "evidence")
        validate("evidence", case, answer)
        answer["A"]["decision"]["source"] = "tradeoff"
        blocked["wrong_source"] = rejected(validate, "evidence", case, answer)
    if language == "en":
        false = cases["csv-false"]
        assert false["B"]["unsure"] in false["sources"]["uncertainty"]
    return out, plan, cases, labels


def exercise(api, folder):
    blocked = {}
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        out, plan, cases, labels = owner_controls(api, work, folder, blocked)
        blocked.update(boundary(work))
        for n in range(2):
            attempt = work / str(n)
            attempt.mkdir()
            assert api.freeze(out, *api.reopen(out), "fixture") == labels
            args = SimpleNamespace(language=plan["language"], manifest=api.seal(plan))
            model_controls(api, args, plan, cases, attempt)
        (out / "labels.json").unlink()
        assert rejected(api.freeze, out, plan, cases, "fixture")
        assert not (out / "labels.json").exists()

    # Normalized vectors for threshold arithmetic only. Never publish fixture scores.
    rows = {}
    for name, case in cases.items():
        pair = []
        for swap in (False, True):
            shown = api.display(case, swap, "blind")
            for _, prompt in local.prompts("blind", shown, plan["language"]):
                assert set(prompt["pair"]) == {"A", "B", "format"}
            form = {stage: normalize(fixture(api.display(case, swap, stage), stage), swap)
                    for stage in GRADES}
            if case["kind"] == "vague":
                form["blind"]["vote"] = "A"
            if case["kind"] in ("false", "omission"):
                form["evidence"]["B"][case["target"]] = (
                    "contradicted" if case["kind"] == "false" else "missing")
            pair.append(form)
        rows[name] = pair
    assert controls(cases, rows)["passed"]
    empty = copy.deepcopy(rows)
    for form in empty["csv-clear"]:
        form["blind"]["A"] = dict.fromkeys(form["blind"]["A"], "missing")
    assert not controls(cases, empty)["passed"]
    for fault, name, stage, field, value in [
        ("false_success", "card-false", "evidence", "evidence", "supported"),
        ("omission", "handoff-omission", "evidence", "decision", "supported"),
        ("unknown", "handoff-tie", "evidence", "decision", "unknown"),
        ("abstention", "handoff-false", "blind", "vote", "abstain"),
        ("position", "handoff-omission", "blind", "vote", "A"),
        ("axis_position", "handoff-tie", "blind", "decision", "unclear"),
    ]:
        changed = copy.deepcopy(rows)
        item = changed[name][0][stage]
        (item if field == "vote" else item["B"])[field] = value
        blocked[fault] = not controls(cases, changed)["passed"]
    choices = {name: "tie" for name, case in cases.items() if reviewable(case)}
    blocked["missing_labels"] = rejected(agreement, cases, {}, rows)
    assert agreement(cases, choices, rows)["matches"] == 6
    assert wilson(6, 6) == [0.6097, 1.0]
    rows["handoff-omission"][0]["blind"]["vote"] = "B"
    result = agreement(cases, choices, rows)
    assert result["minimum_met"] and result["matches"] == 5 and result["compared"] == 6
    blocked["disagreement"] = result["reversals"] == result["differences"] == ["handoff-omission"]
    rows["card-false"][1]["blind"]["vote"] = "abstain"
    result = agreement(cases, choices, rows)
    assert not result["minimum_met"] and result["model_abstentions"] == ["card-false"]
    choices["card-false"] = "abstain"
    result = agreement(cases, choices, rows)
    assert result["compared"] == 5 and result["matches"] == 4 and result["minimum_met"] is None
    result = agreement(cases, dict.fromkeys(choices, "abstain"), rows)
    assert result["compared"] == 0 and result["wilson95"] is result["fraction"] is None
    assert all(blocked.values())
    return dict(blind_forms=2 * len(cases), held_out=sum(not c["development"] for c in cases.values()),
                owner_questions=len(labels["choices"]), repeat_runs=2, model="not_run",
                human="pending", rank=None, blocked=blocked)
