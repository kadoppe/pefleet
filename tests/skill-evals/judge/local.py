"""A supervised local child generates JSON. Promptfoo checks a saved response."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from scoring import GRADES, RULES, SIDES, blank, require, unique, validate
from workflows import HERE, ROOT, digest

SCRATCH = ROOT / "target/scratch"


def checked(output, shape, work, env):
    (work / "response.json").write_text(output, encoding="utf-8")
    schema = dict(type="object", required=list(shape))
    suite = dict(prompts=["trial"], providers=["file://provider.py"],
                 tests=[{"assert": [{"type": "is-json", "value": schema}]}])
    (work / "suite.json").write_text(json.dumps(suite))
    subprocess.run(["promptfoo", "eval", "-c", "suite.json", "-o", "result.json",
                    "--no-share", "--no-write", "--no-cache", "-j", "1"],
                   cwd=work, env=env, capture_output=True, check=True, timeout=30)
    row, = json.loads((work / "result.json").read_text())["results"]["results"]
    require(not row.get("error") and row["success"] is True and (work / "called").is_file()
            and row["response"]["output"] == output, "Promptfoo replay mismatch")


def ask(prompt, shape, model, settings, env, trace, adapter):
    with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
        work = Path(tmp)
        (work / "provider.py").write_bytes(adapter)
        local = dict(env, HOME=tmp)
        run = subprocess.run([sys.executable, "-IB", "provider.py"], cwd=work, env=local,
            input=json.dumps(dict(prompt=prompt, provider="llama-cpp", model=str(model))),
            capture_output=True, text=True, timeout=60, check=True)
        result = json.loads(run.stdout)
        require(result["finish"] == "stop", "Truncated response")
        require(settings.setdefault("llama_cpp", result["version"]) == result["version"],
                "Provider changed")
        output = result["output"]
        if settings["promptfoo"] is not None:
            checked(output, shape, work, local)
        trace.append(dict(prompt=digest(prompt), output=digest(output), finish=result["finish"],
                          tokens=result["tokens"]))
        return json.loads(output, object_pairs_hook=unique)


def prompts(stage, case, language):
    base = dict(language=language, axes=RULES["axes"], instructions=RULES[stage],
                pair=case, response="Fill only the requested JSON object. Keep reasons brief. "
                "Use the requested language for reasons. Copy quotes exactly.")
    for side in SIDES:
        yield side, dict(base, task="Grade only side " + side, shape=blank(stage))
    if stage == "blind":
        yield None, dict(base, task="Give only the vote and reason.", shape=dict(vote=None, reason=None))


def identity(model):
    stat = model.stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns


def checksum(model):
    sha = hashlib.sha256()
    with model.open("rb") as f:
        require(f.read(4) == b"GGUF", "Expected GGUF")
        f.seek(0)
        while block := f.read(1 << 20):
            sha.update(block)
    return sha.hexdigest()


def infer(args, manifest, cases, display, save, seal):
    require("CI" not in os.environ and args.provider == "llama-cpp" and args.model.is_file(),
            "Select an existing local GGUF outside CI")
    model = args.model.resolve()
    original = identity(model)
    adapter = (HERE / "provider.py").read_bytes()
    require(hashlib.sha256(adapter).hexdigest() == manifest["files"]["provider.py"],
            "Changed adapter")
    args.sha256 = checksum(model)
    SCRATCH.mkdir(parents=True, exist_ok=True)
    env = dict(PATH=os.environ["PATH"], PROMPTFOO_DISABLE_TELEMETRY="1",
               PROMPTFOO_DISABLE_UPDATE="1", PYTHONNOUSERSITE="1")
    with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
        clean = dict(env, HOME=tmp)
        version = None
        if args.promptfoo:
            version = subprocess.check_output(["promptfoo", "--version"], cwd=tmp, env=clean,
                                               text=True, timeout=10).strip()
        probe = subprocess.run([sys.executable, "-IB", "-c", "import llama_cpp"], cwd=tmp,
                               env=clean, timeout=10, capture_output=True)
        require(probe.returncode == 0, "Local llama-cpp-python is unavailable")
    settings = dict(model=args.sha256, python=sys.version.split()[0], promptfoo=version,
                    seed=17, temperature=0, context=32768, limit=512, timeout=60, template="chatml")
    return measure(args, manifest, cases, display, save, seal, model, original, adapter, env, settings)


def measure(args, manifest, cases, display, save, seal, model, original, adapter, env, settings):
    record = dict(manifest=args.manifest, settings=settings, provider=args.provider, trace={})
    # Exclusive creation leaves a visible incomplete attempt on interruption.
    save(args.out / "started.json", dict(settings=settings, manifest=args.manifest))
    for stage in GRADES:
        packets = record[stage] = []
        for mapping in manifest["mapping"]:
            questions = {}
            packets.append(dict(language=args.language, axes=RULES["axes"],
                                instructions=RULES[stage], questions=questions))
            for token, (name, swap) in sorted(mapping.items()):
                case = display(cases[name], swap, stage)
                trace = record["trace"][stage + "/" + token] = []
                answer = {}
                for side, request in prompts(stage, case, args.language):
                    require(identity(model) == original, "Model file changed")
                    result = ask(json.dumps(request, ensure_ascii=False), request["shape"],
                                 model, settings, env, trace, adapter)
                    require(identity(model) == original, "Model file changed")
                    if side:
                        answer[side] = result
                    else:
                        require(type(result) is dict and set(result) == {"vote", "reason"},
                                "Invalid vote")
                        answer.update(result)
                validate(stage, case, answer)
                questions[token] = dict(case, answer=answer)
        if stage == "blind":
            record["freeze"] = save(args.out / "model-blind.json", packets)
    require(record["freeze"] == seal(record["blind"]), "Model reading changed")
    require(checksum(model) == args.sha256, "Changed model")
    return dict(model_receipt=save(args.out / "model.json", record), rank=None)
