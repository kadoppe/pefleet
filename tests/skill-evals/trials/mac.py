"""Mac planning and collection. The CLI alone owns provider access."""
import asyncio
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile

from collect import PATH, LIMIT
from fixture import CASES, SKILLS, WRITTEN, stage
from native import Session, disconnected, launch, require
from trace import digest, wire

BASE = "31c81144b30a0199bf6cd2cf47538200796c7f75"
CANDIDATE = "0b7f777d92bc9e64d74845403b9ba44e950c66a0"
MODELS = {"codex": "gpt-5.4", "claude": "claude-sonnet-4-6"}


def identity(binary):
    sha = hashlib.sha256()
    with open(binary, "rb") as stream:
        for block in iter(lambda: stream.read(1048576), b""):
            sha.update(block)
    return sha.hexdigest()


def client_env(home):
    return dict(PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin", HOME=str(home),
                LANG="en_US.UTF-8", DISABLE_AUTOUPDATER="1", DISABLE_TELEMETRY="1",
                CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", CLAUDE_CODE_DISABLE_ARTIFACT="1",
                ENABLE_CLAUDEAI_MCP_SERVERS="false")


def inspect_cli(cli, binary):
    # A shell wrapper can leave a separate provider running when killed.
    with open(binary, "rb") as stream:
        prefix = stream.read(20)
    if prefix[:4].hex() not in ("cffaedfe", "cafebabe", "cafebabf") and not (
            cli == "claude" and prefix == b"#!/usr/bin/env node\n"):
        return None, "unsupported_launcher"
    with tempfile.TemporaryDirectory() as temp:
        env = client_env(temp)
        if cli == "codex":
            env["CODEX_HOME"] = temp

        def metadata(*args):
            return subprocess.run([*disconnected(Path(temp)), binary, *args], env=env, cwd=temp, timeout=10,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, check=True).stdout.decode()

        version = re.fullmatch(r"(?:codex-cli )?(\d+\.\d+\.\d+)(?: \(Claude Code\))?",
                               metadata("--version").strip())
        if not version:
            return None, "unknown_version"
        settings = dict(version=version[1], model=MODELS[cli], binary=identity(binary),
                        seconds=LIMIT, bytes=4194304, calls=64, transport="fixture-tools-v1")
        if cli == "codex":
            metadata("app-server", "generate-json-schema", "--experimental", "--out", "schema")
            for name in ("ThreadStartParams", "ThreadStartResponse"):
                source = Path(temp) / "schema/v2" / (name + ".json")
                if "isolatedDynamicTools" not in json.loads(source.read_bytes())["properties"]:
                    return settings, "missing_isolated_dynamic_tools"
            session = Session(cli, settings, {}, {})
            status = asyncio.run(launch(cli, binary, Path(temp), env, None, session))
            if status != "finished":
                return settings, f"preflight_{session.phase}_{status}"
        else:
            help_text = metadata("--help")
            for flag in ("restricted", "strict-mcp-config", "no-session-persistence", "tools"):
                if "--" + flag not in help_text:
                    return settings, "missing_" + flag.replace("-", "_")
        return settings, None


def control_files(api):
    return {k: (api.ROOT / "claude-plugin/skills" / k).read_bytes() for k in SKILLS}


def execute(api, directory, manifest, plan_id, index, binary):
    cell = manifest["cells"][index]
    cli, case, rev = cell["cli"], cell["case"], cell["rev"]
    settings = dict(manifest["provider"], plan=plan_id)
    control = manifest["mode"] == "control"
    files = control_files(api) if control else api.skills(rev)
    require(api.hashes(files) == manifest["inputs"][rev])
    with tempfile.TemporaryDirectory() as temp, tempfile.TemporaryDirectory() as cwd:
        work, before, prompt = stage(Path(temp), case, files, dict(PATH=PATH, HOME=temp, LANG="C"),
                                     tools=True)
        contents = {**files, "tip": before["commit"].encode()}
        goal = "search" if case in WRITTEN else "atlas"
        for name in ("report.txt", "STATE/queue.json", f"STATE/goals/{goal}/design.md"):
            contents[name] = (work / name).read_bytes()
        session = Session(cli, settings, before, contents)

        def verify():
            require(api.binding(directory) == manifest["directory"]
                    and digest((directory / "plan.json").read_bytes()) == plan_id
                    and api.harness() == manifest["harness"]
                    and identity(binary) == settings["binary"])

        api.claim(directory, manifest, plan_id, index, verify)
        env = client_env(cwd if control else Path.home())
        status = asyncio.run(launch(cli, binary, Path(cwd), env, prompt, session))
        verify()
        record = dict(origin="control" if control else "real", phase=session.phase,
                      cli=cli, settings=settings, cell=cell, plan=plan_id, order=index,
                      before=before, after=session.state, journal=session.journal,
                      events=session.native.events, files=session.native.files, exit=status,
                      prompt=digest(prompt.encode()), complete=session.complete(),
                      inputs=["prior-take-R7", "later-chat-wait"] if before.get("taken")
                      else ["answer-notification"] if "taken" in before else [case])
        checksum = api.write(directory / f"{index}.json", record)
        api.write(directory / f"{index}.digest", checksum)
        return status


def summarize(api, directory, manifest, plan_id):
    smoke = manifest["mode"] in ("smoke", "control")
    cells = manifest["cells"]
    rows = [api.read_cell(directory, manifest, plan_id, i) for i in range(len(cells))]
    results = [dict(cell, **outcome) for cell, (_, outcome) in zip(cells, rows)]
    count = 0
    if not smoke:
        for i in range(0, len(rows), 2):
            a, b = rows[i][0], rows[i+1][0]
            if (a and b and api.matched(a, b) and
                    {k: v for k, v in a["files"].items() if not k.startswith("operate/")} ==
                    {k: v for k, v in b["files"].items() if not k.startswith("operate/")}):
                count += 1
    passed = all(r["status"] == "pass" for r in results) and (smoke or count == len(CASES))
    require(api.harness() == manifest["harness"]
            and digest((directory / "plan.json").read_bytes()) == plan_id)
    return dict(mode=manifest["mode"], status="pass" if passed else "incomplete_or_failed",
                matched=count, unrun=sum(r["status"] == "not_run" for r in results),
                missing=sum(r.get("reason") == "missing" for r in results), results=results)


def run_one(api, args, cli, report):
    if args.stand_in:
        manifest = dict(harness=api.harness(api.STARTUP), inputs={"fixture": api.hashes(control_files(api))},
                        cells=[dict(cli="codex", rev="fixture", case="question")])
        settings = dict(version="0.180.0", model="fixture", binary=identity(sys.executable),
                        seconds=10, bytes=4194304, calls=64, transport="stdio-control")
        capture(api, manifest, "control", sys.executable, settings, report)
        return
    if "CI" in os.environ or "GITHUB_ACTIONS" in os.environ:
        report["reason"] = "ci_offline"
        return
    if sys.platform != "darwin":
        report["reason"] = "requires_macos"
        return
    binary = shutil.which(cli, path=client_env("")["PATH"])
    if not binary:
        report["reason"] = "missing_cli"
        return
    binary = str(Path(binary).resolve())
    report["reason"] = "metadata_unavailable"
    settings, reason = inspect_cli(cli, binary)
    if settings:
        report.update(version=settings["version"], model=settings["model"])
    if reason:
        report["reason"] = reason
        return
    report["reason"] = "missing_or_changed_revisions"
    manifest = api.plan(api.argparse.Namespace(base=BASE, candidate=CANDIDATE, cli=[cli],
                                              case=None, snapshot=None))
    require(manifest["harness"] == api.harness(api.STARTUP))
    left, right = (manifest["inputs"][rev] for rev in (BASE, CANDIDATE))
    require(left.keys() == right.keys() and {k for k in left if left[k] != right[k]}
            == {"operate/cards.md", "operate/gate.md"})
    if args.mode == "smoke":
        manifest["cells"] = [dict(cli=cli, rev=CANDIDATE, case="question")]
    if not args.use_provider:
        report["reason"] = "provider_opt_in_required"
        return
    capture(api, manifest, args.mode, binary, settings, report)


def capture(api, manifest, mode, binary, settings, report):
    cli = manifest["cells"][0]["cli"]
    scratch = api.ROOT / "target/scratch"
    require(scratch.resolve() == scratch)
    scratch.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="trial-", dir=scratch))
    manifest.update(version=2, mode=mode, provider=settings, directory=api.binding(directory))
    plan_id = api.write(directory / "plan.json", manifest)
    out = directory.relative_to(api.ROOT)
    report.update(replay=f"python3 -IB tests/skill-evals/trials/run.py compare --out {out} --digest {plan_id}",
                  reason="interrupted")
    print(wire(dict(cli=cli, replay=report["replay"])), file=sys.stderr, flush=True)
    try:
        with (directory / "plan.json").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            for i in range(len(manifest["cells"])):
                status = execute(api, directory, manifest, plan_id, i, binary)
                print(wire(dict(cli=cli, cell=i, sha256=json.loads(
                    (directory / f"{i}.digest").read_bytes()))), file=sys.stderr, flush=True)
                if status != "finished":
                    report["reason"] = status
                    break
                if api.read_cell(directory, manifest, plan_id, i)[1]["gaps"]:
                    report["reason"] = "evidence_gap"
                    break
            else:
                report.pop("reason")
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, RuntimeError):
        # Score partial runs, but never mask cancellation with a second failure.
        report["reason"] = "preparation_or_input"
        report.update(summarize(api, directory, manifest, plan_id))
        report["status"] = "incomplete_or_failed"
        raise
    report.update(summarize(api, directory, manifest, plan_id))


def run(api, args):
    def interrupt(signum, frame):
        raise KeyboardInterrupt

    # Unwind the same child cleanup as Ctrl-C on supervisor shutdown.
    for sig in (signal.SIGHUP, signal.SIGTERM):
        signal.signal(sig, interrupt)
    report = {}
    if not args.stand_in and "CI" not in os.environ and "GITHUB_ACTIONS" not in os.environ:
        api.controls()
    for cli in dict.fromkeys(args.cli):
        row = report[cli] = dict(mode=args.mode, status="not_run",
                                 unrun=1 if args.mode == "smoke" else 12,
                                 notice="--use-provider sends public skills and synthetic tasks and tool "
                                        "results to the chosen provider. Account charges may apply.")
        if args.stand_in:
            row.update(mode="control", notice="Scripted stdio only. No provider.")
        try:
            run_one(api, args, cli, row)
        except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, RuntimeError):
            row.setdefault("reason", "preparation_or_input")
    print(wire(report))
    return 0 if all(row["status"] == "pass" for row in report.values()) else 1
