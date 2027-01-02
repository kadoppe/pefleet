"""Compare exported synthetic inputs only. The provider never sees a reference answer."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from workflows import HERE, ROOT, control, digest, report, task, harness, language_options, fixture, localized

SCRATCH = ROOT / "target/scratch"
DEFAULT = ["approval", "question"]


def bundle(revision, expected):
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("Use full commit IDs")
    raw = (SCRATCH / (revision + ".json")).read_text()
    data = json.loads(raw)
    if digest(raw) != expected or data["revision"] != revision or data["harness"] != harness():
        raise ValueError("Wrong export, digest or harness")
    return data


def invoke(prompt, model, fixture, env):
    with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
        work = Path(tmp)
        shutil.copyfile(HERE / "provider.py", work / "provider.py")
        local = dict(env, HOME=tmp)
        if model:
            # A direct child. subprocess.run kills and reaps it on timeout or interruption.
            run = subprocess.run([sys.executable, "-IB", "provider.py"], cwd=work, env=local,
                input=json.dumps(dict(prompt=prompt, provider="llama-cpp", model=model)),
                capture_output=True, text=True, timeout=60, check=True)
            result = json.loads(run.stdout)
        else:
            result = dict(output=json.dumps(fixture), finish="fixture", tokens=None)
        (work / "response.json").write_text(result["output"])
        schema = dict(type="object", required=["action", "quote", "answer"],
                      properties={key: dict(type="string", minLength=1)
                                  for key in ("action", "quote", "answer")})
        config = dict(prompts=["trial"], providers=["file://provider.py"],
                      tests=[{"assert": [{"type": "is-json", "value": schema}]}])
        (work / "suite.json").write_text(json.dumps(config))
        subprocess.run(["promptfoo", "eval", "-c", "suite.json", "-o", "result.json",
                        "--no-share", "--no-write", "--no-cache", "-j", "1"], cwd=work,
                       env=local, timeout=30, capture_output=True, check=True)
        rows = json.loads((work / "result.json").read_text())["results"]["results"]
        row, = rows
        if row.get("error") or not row["success"] or not (work / "called").exists():
            raise ValueError("Invalid provider output")
        if row["response"]["output"] != result["output"]:
            raise ValueError("Changed response")
        return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--provider", required=True, choices=["fixture", "llama-cpp"])
    parser.add_argument("--base", required=True)
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--base-digest", required=True)
    parser.add_argument("--candidate-digest", required=True)
    parser.add_argument("--model", type=Path)
    parser.add_argument("--sha256")
    parser.add_argument("--case", action="append")
    language_options(parser)
    args = parser.parse_args()
    data = fixture(args.language, args.fixture_file)
    env = dict(PATH=os.environ["PATH"], PROMPTFOO_DISABLE_TELEMETRY="1",
               PROMPTFOO_DISABLE_UPDATE="1", PYTHONNOUSERSITE="1")
    info = dict(provider=args.provider, harness=harness(), seed=17, temperature=0, context=32768, template="chatml",
                limit=512, timeout=60, cached_tokens=None, python=sys.version.split()[0],
                scorer=digest((HERE / "workflows.py").read_text()),
                adapter=digest((HERE / "provider.py").read_text()))
    model = None
    if data:
        info["fixture_sha256"] = data["sha256"]
    if args.provider == "llama-cpp":
        if "CI" in os.environ or not args.model or not args.sha256 or not args.model.is_file():
            parser.error("Requires a local GGUF, digest and non-CI environment")
        model = str(args.model.resolve())
        with open(model, "rb") as f:
            if f.read(4) != b"GGUF":
                parser.error("Expected a local GGUF")
            f.seek(0)
            if hashlib.file_digest(f, "sha256").hexdigest() != args.sha256:
                parser.error("Digest mismatch")
        info["model"] = args.sha256
    elif args.model or args.sha256:
        parser.error("Fixture takes no model")
    if args.base == args.candidate:
        parser.error("Choose two revisions")
    pair = [bundle(args.base, args.base_digest), bundle(args.candidate, args.candidate_digest)]
    keys = args.case or DEFAULT
    if len(keys) > 2 or len(set(keys)) != len(keys):
        parser.error("One or two distinct paths per pilot")
    for key in keys:
        a, b = (arm["inputs"][key] for arm in pair)
        for field in ["situation", "right", "wrong", "source"]:
            if a[field] != b[field]:
                parser.error(f"Different {field} in {key}")
        for arm in pair:
            arm["inputs"][key] = localized(arm["inputs"][key], data)
    with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
        info["promptfoo"] = subprocess.check_output(["promptfoo", "--version"], cwd=tmp,
            env=dict(env, HOME=tmp), text=True, timeout=10).strip()
    failed = False
    versions = set()
    for n, key in enumerate(keys):
        for arm in pair[::1 if n == 0 else -1]:
            case = arm["inputs"][key]
            row = dict(info, revision=arm["revision"], path=key, model_run="not_run",
                       bytes=len(task(key, case).encode()), sha256=digest(task(key, case)))
            try:
                result = invoke(task(key, case), model, control(case), env)
                if model:
                    row["model_run"] = "proposal"
                    row["llama_cpp"] = result["version"]
                    versions.add(result["version"])
                    if len(versions) > 1:
                        raise ValueError("Provider changed")
                row.update(finish=result["finish"], input_tokens=result["tokens"])
                if result["finish"] != ("stop" if model else "fixture"):
                    raise ValueError("Truncation")
                row.update(report(key, case, json.loads(result["output"])))
                failed |= "fail" in row["criteria"].values() or row["instruction_check"] == "fail"
            except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
                failed = True
                row.update(invalid=type(error).__name__, model_run="unknown" if model else "not_run")
            print(json.dumps(row, ensure_ascii=False), flush=True)
            if "invalid" in row:
                return 1
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
