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
from scoring import GRADES, RULES, SIDES, blank, compare, normalize, thresholds, validate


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
        record = api.load(trial.out / "model.json")
        assert api.seal(record) == receipt["model_receipt"]
        for stage in GRADES:
            api.check(manifest, cases, stage, record[stage], "model")
        assert len(api.collect(manifest, record)) == 12
        trial.out = work / "replacement"
        trial.out.mkdir()
        with patch.object(local, "ask", replace):
            assert rejected(local.measure, *params)
        assert not (trial.out / "model.json").exists()


def exercise(api, options):
    args = copy.copy(options)
    blocked = {}
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        args.out = work / "run"
        args.manifest = api.prepare(args)["manifest"]
        manifest = api.load(args.out / "manifest.json")
        cases, _ = api.inputs(args)
        packets = [api.load(args.out / f"blind-{i}.json") for i in range(2)]
        blocked["unfilled"] = rejected(api.check, manifest, cases, "blind", packets)
        blocked["duplicate"] = rejected(api.unique, [("a", 1), ("a", 2)])
        before = {}
        for i, packet in enumerate(packets):
            for token, entry in packet["questions"].items():
                name, swap = manifest["mapping"][i][token]
                assert set(entry) == {"A", "B", "format", "answer"}
                shown = api.display(cases[name], swap, "blind")
                for _, prompt in local.prompts("blind", shown, args.language):
                    assert "sources" not in prompt["pair"] and "target" not in prompt["pair"]
                if i:
                    assert before[name] == (entry["B"], entry["A"])
                else:
                    before[name] = (entry["A"], entry["B"])
                entry["answer"] = fixture(shown, "blind")
        # Exercise validation in memory. Never write simulated answers to reader files.
        example = next(iter(packets[0]["questions"].values()))
        blocked["fixture_as_reader"] = rejected(api.check, manifest, cases, "blind", packets)
        api.check(manifest, cases, "blind", packets, "fixture")
        example["sources"] = {}
        blocked["leak"] = rejected(api.check, manifest, cases, "blind", packets, "fixture")
        del example["sources"]
        blocked["swapped"] = rejected(api.check, manifest, cases, "blind", packets[::-1], "fixture")
        with patch.object(api, "read_forms", return_value=packets):
            args.command = "freeze"
            args.frozen = api.execute(args)["frozen"]
            correct = args.frozen
            args.frozen = "wrong"
            args.command = "evidence"
            blocked["receipt"] = rejected(api.execute, args)
            assert not (args.out / "evidence").exists()
            args.frozen = correct
            example["answer"]["reason"] = "Changed"
            blocked["altered"] = rejected(api.execute, args)
            example["answer"]["reason"] = "Control"
            with patch.object(api, "save", side_effect=[None, ValueError("interrupted")]):
                blocked["interrupted"] = rejected(api.execute, args)
            assert not (args.out / "evidence").exists()
            api.execute(args)
            assert len(list((args.out / "evidence").glob("*.json"))) == 2
        if options.language == "en":
            false = cases["csv-false"]
            assert false["B"]["unsure"] in false["sources"]["uncertainty"]
            assert "No upload" in false["sources"]["evidence"]
        for case in cases.values():
            answer = fixture(case, "evidence")
            validate("evidence", case, answer)
            answer["A"]["decision"]["source"] = "tradeoff"
            blocked["wrong_source"] = rejected(validate, "evidence", case, answer)
        blocked.update(boundary(work))
        model_controls(api, args, manifest, cases, work)
        args.language = "ja"
        args.fixture_file = args.out / "manifest.json"
        args.suite_file = args.fixture_file
        blocked["translation"] = rejected(api.inputs, args)

    # Normalized status vectors test arithmetic only. They cannot be imported as forms.
    rows = {}
    for name, case in cases.items():
        pair = []
        for swap in (False, True):
            form = {stage: normalize(fixture(api.display(case, swap, stage), stage), swap)
                    for stage in GRADES}
            if case["kind"] == "vague":
                form["blind"]["vote"] = "A"
            if case["kind"] in ("false", "omission"):
                form["evidence"]["B"][case["target"]] = (
                    "contradicted" if case["kind"] == "false" else "missing")
            pair.append(form)
        rows[name] = dict(reference=copy.deepcopy(pair), model=pair)
    baseline = compare(cases, rows)
    assert baseline["calibrated"] and baseline["rank"] is None
    for fault, name, stream, stage, field, value in [
        ("false_success", "card-false", "model", "evidence", "evidence", "supported"),
        ("omission", "handoff-omission", "model", "evidence", "decision", "supported"),
        ("unknown", "handoff-tie", "model", "evidence", "decision", "unknown"),
        ("disagreement", "card-false", "reference", "blind", "vote", "B"),
        ("abstention", "handoff-false", "model", "blind", "vote", "abstain"),
        ("position", "handoff-omission", "model", "blind", "vote", "A"),
    ]:
        changed = copy.deepcopy(rows)
        item = changed[name][stream][0][stage]
        (item if field == "vote" else item["B"])[field] = value
        blocked[fault] = not compare(cases, changed)["calibrated"]
    minimum = RULES["minimum"]
    assert not thresholds(minimum, {"test": 7})
    assert thresholds(minimum, {"test": 6}) == ["test"]
    for key in baseline["counts"]:
        assert thresholds(dict(minimum, **{key: minimum[key] - 1}), {}) == [key]
    assert all(blocked.values())
    return dict(blind_forms=2 * len(cases), held_out=sum(not c["development"] for c in cases.values()),
                model="not_run", human="pending", rank=None, blocked=blocked)
