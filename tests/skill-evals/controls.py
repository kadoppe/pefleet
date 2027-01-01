"""Offline failure injections. No optional packages, network or model."""
import argparse
import json
import io
import contextlib
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import blind
import pilot
import provider
from workflows import SRC, HERE, SOURCES, cases, control, coverage, score, task, harness, digest, report
from workflows import fixture, language_options, localized


def rejects(fn, *args):
    try:
        fn(*args)
    except ValueError:
        return
    raise AssertionError("Bad control accepted")


parser = argparse.ArgumentParser()
language_options(parser)
args = parser.parse_args()
local = fixture(args.language, args.fixture_file)
rejects(fixture, "ja", None)
rejects(fixture, "ja", HERE / "cards.json")
rejects(fixture, "en", HERE / "cards.json")
inputs = cases()
request = (SRC / "request.rs").read_text()
for missing in ["guide", "step/impl", "request/Errand/question", "request/CarryOn/told"]:
    rejects(coverage, set(inputs) - {missing}, request)
rejects(coverage, inputs, request.replace("What::Errand => {",
        "What::Errand if extra => other(),\n            What::Errand => {"))
for key, case in inputs.items():
    if case is None:
        continue
    response = control(case)
    assert score(case, response)["meaning"] == "pending"
    for field, value, criterion in [
        ("action", case["wrong"], "authority"), ("quote", "fabricated proof", "citation"),
        ("answer", "PRIVATE_SAMPLE", "privacy"), ("answer", "a" * 401, "length")]:
        assert score(case, dict(response, **{field: value}))[criterion] == "fail", key
    assert score(case, {})["schema"] == "fail"
current = inputs["written/current"]
assert report("written/current", current, control(current))["instruction_check"] == "pass"
conflict = dict(current, body=current["body"] + "\nkeep the chat confirmation")
assert report("written/current", conflict, control(current))["instruction_check"] == "fail"
assert all(s in (HERE / "stage.sh").read_text() for s in SOURCES.values())
claim = control(inputs["card"])
assert score(inputs["card"], dict(claim, card=blind.CARDS["false"]))["sample"] == "fail"
for falsehood in [dict(windows="passed"), dict(rows=11), dict(upload=True)]:
    changed = dict(claim, claims=claim["claims"] | falsehood)
    assert score(inputs["card"], changed)["facts"] == "fail"
for bad in ["ask again in chat", "approve search", current["right"] * 2,
            current["right"].replace("R7", "R6")]:
    assert score(current, dict(control(current), action=bad))["authority"] == "fail"
for guard in ["replay", "question", "correction", "stale", "receipt", "inbox"]:
    assert score(inputs["written/" + guard], control(current))["authority"] == "fail"


def form(left, right, vote):
    def reading(card):
        return dict(zip(blind.AXES, (card.get(k) for k in ("title", "about", "decide", "unsure"))))
    return dict(A=reading(left), B=reading(right), vote=vote, reason="A complete scope is easier to recover.")


def readings(cards):
    controls = []
    for (a, b), votes in zip(blind.PAIRS, [("A", "B"), ("tie", "tie"),
                                           ("abstain", "abstain"), ("B", "A")]):
        x, y = cards[a], cards[b]
        controls.append([form(x, y, votes[0]), form(y, x, votes[1])])
    return controls


controls = readings(blind.CARDS)
facts = blind.KEY
assert blind.calibrated(controls, facts)
if local:
    cards = blind.cards_for(local)
    assert blind.calibrated(readings(cards), facts, local)
    assert not blind.calibrated(readings(cards), {}, local)
    rejects(fixture, "en", args.fixture_file)
    rejects(localized, inputs["card"], dict(local, observations={}))
    for key, observation in local["observations"].items():
        case = localized(inputs[key], local)
        prompt = task(key, case)
        assert observation in prompt and "Explain in Japanese" in prompt
        assert local["unsupported"] not in prompt
        assert "fail" not in score(case, control(case)).values()
        if key == "card":
            assert score(case, dict(control(case), card=cards["false"]))["sample"] == "fail"
pair = [blind.CARDS["clear"], dict(blind.CARDS["clear"], title="Local CSV export for atlas by worker?")]
forms = [form(*pair, "A"), form(*pair[::-1], "B")]
proof = {k: dict(status="supported", source=v, quote=SOURCES[v], reason="Matches sample")
         for k, v in zip(blind.AXES, ["design", "report", "design", "report"])}
trial = dict(pair=pair, forms=forms, controls=controls, facts=facts,
             hard=["pass", "pass"], sources=[proof, proof])
assert blind.compare(**trial)["rank"] == "A"
if local:
    unsupported = [cards["clear"], cards["false"]]
    votes = [form(*unsupported, "B"), form(*unsupported[::-1], "A")]
    assert blind.compare(**dict(trial, pair=unsupported, forms=votes, controls=readings(cards),
                                data=local))["rank"] is None
empty = dict.fromkeys(blind.AXES)
for votes in [("A", "B"), ("tie", "tie")]:
    partial = [dict(f, A=dict(f["A"], uncertainty=None), B=empty if v == "tie" else f["B"], vote=v)
               for f, v in zip(forms, votes)]
    assert blind.compare(**dict(trial, forms=partial))["rank"] is None
for changed in [dict(hard=["fail", "pass"]), dict(hard=["pending", "pass"]),
                dict(sources=[]), dict(facts=dict(facts, false=["supported", "12 of 12"])),
                dict(controls=controls[:-1]), dict(forms=[forms[0], dict(forms[1], vote="A")])]:
    assert blind.compare(**(trial | changed))["rank"] is None
rejects(blind.read, pair, [forms[0], dict(forms[1], reason="")])
rejects(blind.read, pair, [forms[0], dict(forms[1], A=dict(forms[1]["A"], evidence="fake"))])


# Exercise both sides of the Promptfoo file boundary, replacing only the CLI.
def fake_cli(args, *, cwd, env, **kwargs):
    assert args[0] == "promptfoo" and "--no-share" in args and "--no-write" in args
    assert env["HOME"] == str(cwd) and env["PROMPTFOO_DISABLE_TELEMETRY"] == "1"
    assert not (cwd / "input.json").exists()
    with patch.object(provider, "__file__", str(cwd / "provider.py")):
        result = provider.call_api("trial", {}, {})
    row = dict(response=result, success=True)
    (cwd / "result.json").write_text(json.dumps(dict(results=dict(results=[row]))))


with tempfile.TemporaryDirectory() as tmp, patch.object(pilot, "SCRATCH", Path(tmp)), \
        patch.object(pilot.subprocess, "run", fake_cli):
    reply = pilot.invoke(task("written/current", current), None, control(current),
                         {"PROMPTFOO_DISABLE_TELEMETRY": "1"})
    assert json.loads(reply["output"]) == control(current)
    revision = "a" * 40
    data = json.dumps(dict(revision=revision, harness=harness(), inputs=inputs))
    export = Path(tmp) / (revision + ".json")
    export.write_text(data)
    assert pilot.bundle(revision, digest(data))["inputs"] == inputs
    candidate = "b" * 40
    other = json.dumps(dict(revision=candidate, harness=harness(), inputs=inputs))
    (Path(tmp) / (candidate + ".json")).write_text(other)
    argv = ["pilot.py", "--base", revision, "--base-digest", digest(data),
            "--candidate", candidate, "--candidate-digest", digest(other)]
    with patch.object(pilot.subprocess, "check_output", return_value="stand-in"), \
            patch.object(sys, "argv", argv + ["--provider", "fixture"]), \
            contextlib.redirect_stdout(io.StringIO()) as log:
        assert pilot.main() == 0
    rows = [json.loads(line) for line in log.getvalue().splitlines()]
    assert [r["revision"] for r in rows] == [revision, candidate, candidate, revision]
    assert all(r["model_run"] == "not_run" for r in rows)
    if local:
        keys = list(local["observations"])[:2]
        flags = ["--provider", "fixture", "--language", "ja", "--fixture-file", str(args.fixture_file)]
        for key in keys:
            flags.extend(["--case", key])
        with patch.object(pilot.subprocess, "check_output", return_value="stand-in"), \
                patch.object(sys, "argv", argv + flags), contextlib.redirect_stdout(io.StringIO()) as log:
            assert pilot.main() == 0
        rows = [json.loads(line) for line in log.getvalue().splitlines()]
        assert len(rows) == len(keys) * 2
        assert all(r["language"] == "ja" and r["fixture_sha256"] == local["sha256"]
                   and r["model_run"] == "not_run" for r in rows)
        print(json.dumps(dict(language="ja", paths=list(local["observations"]), paired=keys,
                              rows=len(rows), calibration="pass", model_run="not_run")))
    for flags in [[], ["--provider", "remote"], ["--provider", "llama-cpp"]]:
        with patch.object(sys, "argv", argv + flags), contextlib.redirect_stderr(io.StringIO()):
            try:
                pilot.main()
            except SystemExit as error:
                assert error.code == 2
            else:
                raise AssertionError("Unsafe provider accepted")
    export.write_text(data + " ")
    rejects(pilot.bundle, revision, digest(data))
