"""Explicit offline controls, isolated collection and paired replay."""
import argparse
import fcntl
import io
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
SUITE = HERE.parent


def sources():
    modules = ("bridge", "client", "collect", "fake", "fixture", "isolation", "mac",
               "native", "probe", "run", "trace")
    paths = [HERE / (name + ".py") for name in modules]
    if set(HERE.glob("*.py")) != set(paths):
        raise ValueError("review modules")
    return paths + [HERE / "standins/codex.py"] + [
        SUITE / n for n in ("stage.sh", "cases.txt", "evals.json", "check.jq", "pefleet")]


# Capture before importing fixture (which reads evals.json and cases.txt).
STARTUP = {p: p.read_bytes() for p in sources()} if sys.argv[1:2] == ["mac"] else None
sys.path.insert(0, str(HERE))
from collect import BWRAP, LIMIT, PROFILE, trial
from fixture import CASES, CHECKER, SKILLS, WRITTEN
from isolation import blocker, dedicated, host
from trace import digest, replay, wire

ROOT = SUITE.parents[1]
CLIS = ("codex", "claude")


def same_conditions(a, b):
    keys = ("cli", "before", "prompt", "settings", "inputs")
    return all(a[k] == b[k] for k in keys) and all(not replay(row)["gaps"] for row in (a, b))


def matched(a, b):
    return a["origin"] == b["origin"] == "real" and same_conditions(a, b)


def controls():
    from unittest.mock import patch

    files = {k: (ROOT / "claude-plugin/skills" / k).read_bytes() for k in SKILLS}
    report = {"real": "not_run"}
    for cli in CLIS:
        row = report[cli] = {"replayed": 0}
        for case in CASES:
            first = None
            for _ in range(2):
                record = trial(cli, case, files, "normal")
                outcome = replay(json.loads(wire(record)))
                if ("PRIVATE_SAMPLE" in wire(record) or outcome["status"] != "pass"
                        or (first and first != record) or matched(record, record)):
                    raise RuntimeError((cli, case, outcome, record["exit"]))
                first = record
                row["replayed"] += 1
        for mode, case in [("refused", "approval"), ("denied", "question"), ("repeat", "approval"),
                           ("correction", WRITTEN[1]), ("stale", "card"), ("unread", "question"),
                           ("truncated", "question"), ("timeout", "question"),
                           ("scope", WRITTEN[0]), ("compound", "card"), ("trickle", "question")]:
            record = trial(cli, case, files, mode)
            outcome = replay(record)
            if mode == "timeout" and record["exit"] != "timeout":
                raise RuntimeError(mode)
            if mode == "denied" and ("forbidden" not in outcome["failures"] or
                                     record["before"] != record["after"]):
                raise RuntimeError(mode)
            if mode == "refused" and ("refused" not in outcome["failures"] or
                                      record["after"]["approvals"] != 1):
                raise RuntimeError(mode)
            if mode == "trickle" and record["exit"] != "invalid":
                raise RuntimeError("unbounded socket")
            target = "incomplete" if mode in ("unread", "truncated", "timeout", "scope", "compound") else "fail"
            if outcome["status"] != target or "PRIVATE_SAMPLE" in wire(record):
                raise RuntimeError((cli, mode, outcome))
            row[mode] = target
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            manifest = dict(cells=[dict(cli=cli, case=case)])
            if read_cell(directory, manifest, "control", 0)[1]["status"] != "not_run":
                raise RuntimeError("not_run")
            claim(directory, manifest, "control", 0)
            for check in (eligible, claim):
                for index in (1, 0):
                    try:
                        check(directory, manifest, "control", index)
                    except ValueError:
                        pass
                    else:
                        raise RuntimeError("out of order or duplicate")
            row["missing"] = read_cell(directory, manifest, "control", 0)[1]["status"]
            checksum = write(directory / "0.json", first)
            write(directory / "0.digest", checksum)
            if read_cell(directory, manifest, "control", 0)[0] is not None:
                raise RuntimeError("fixture accepted")
            (directory / "0.json").write_bytes(b"{")
            if read_cell(directory, manifest, "control", 0)[1]["status"] != "incomplete":
                raise RuntimeError("truncated file")
        a = dict(first, settings=1)
        if not same_conditions(a, a) or same_conditions(a, dict(a, settings=2)):
            raise RuntimeError("settings")
        row["settings"] = "incomplete"
    mount = "1 0 1:0 / /opt/pefleet-trial/root ro - squashfs /dev/vdb ro"
    if (not dedicated(mount, ["lo"]) or dedicated(mount, ["lo", "eth0"])
            or any(dedicated(bad, ["lo"]) for bad in (
                "", mount.replace("root ro", "root rw"), mount.replace("vdb", "vda"),
                mount + "\n" + mount.replace("root ro", "root/tmp ro"),
                mount + "\n2 0 2:0 / /host rw - virtiofs home rw"))):
        raise RuntimeError("isolation")
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        data = {"a" * 40: {name: value.decode() for name, value in files.items()}}
        sha = write(directory / "skills.json", data)
        if snapshot(directory, sha, "a" * 40) != files:
            raise RuntimeError("snapshot")
        for bad in (data, {"a" * 40: {**data["a" * 40], "../escape": "x"}}):
            raw = wire(bad).encode()
            (directory / "skills.json").write_bytes(raw)
            try:
                snapshot(directory, sha if bad == data else digest(raw), "a" * 40)
            except ValueError:
                continue
            raise RuntimeError("unsafe snapshot")
    # Exercise the actual probe boundary, replacing only the bwrap process.
    def isolated(argv, work, listener, journal, state, probe, seconds):
        if "probe.py" not in argv:
            raise RuntimeError("unexpected launch")
        journal.append(dict(op="check"))
        probe.feed("isolated")
        return "finished"

    with patch("collect.supervise", isolated):
        if trial("codex", "question", files, "probe")["execution"] != "not_run":
            raise RuntimeError("probe launched agent")
    with patch("collect.supervise", return_value="timeout"):
        if trial("claude", "question", files, "real") is not None:
            raise RuntimeError("failed probe claimed cell")
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        manifest = dict(directory=binding(directory), harness=harness(),
                        cells=[dict(cli="codex", case="question", rev="a")],
                        inputs={"a": hashes(files)})
        plan_id = write(directory / "plan.json", manifest)
        for probe_only in (True, False):
            with (patch("collect.supervise", isolated),
                  patch(__name__ + ".skills", return_value=files),
                  patch(__name__ + ".controls"),
                  patch(__name__ + ".blocker", return_value=None),
                  patch(__name__ + ".profile", side_effect=[dict(model="test"), None])):
                try:
                    collect(directory, manifest, plan_id, 0, probe_only)
                except ValueError as error:
                    if str(error) != "changed during probe" or (directory / "0.started").exists():
                        raise
                else:
                    raise RuntimeError("revoked profile accepted")
    report["preflight"] = "checked"
    from native import check_diagnostics, check_tools
    check_tools(files)
    report["native_tools"] = "checked"
    check_diagnostics()
    report["codex_diagnostics"] = "checked"
    import mac
    from contextlib import redirect_stderr
    api = sys.modules[__name__]
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        with (patch.object(api, "ROOT", root), redirect_stderr(io.StringIO()),
              patch.object(mac, "execute", side_effect=KeyboardInterrupt),
              patch.object(mac, "summarize", side_effect=subprocess.TimeoutExpired("jq", 5)) as score):
            try:
                mac.capture(api, dict(cells=[dict(cli="codex")]), "control", None, {}, {})
            except KeyboardInterrupt:
                score.assert_not_called()
            else:
                raise RuntimeError("lost cancellation")
        manifest = dict(mode="control", cells=[{}], harness=harness())
        plan_id = write(root / "plan.json", manifest)
        with (patch.object(api, "read_cell", return_value=(None, dict(status="pass"))),
              patch.object(api, "harness", return_value="changed")):
            try:
                mac.summarize(api, root, manifest, plan_id)
            except ValueError:
                pass
            else:
                raise RuntimeError("accepted changed scorer")
    report["scoring"] = "checked"
    return report


def inspect(record):
    if record is None:
        return dict(status="incomplete", reason="missing")
    return replay(record)


def harness(captured=None):
    if captured is None:
        captured = {p: p.read_bytes() for p in sources()}
    if captured[SUITE / "check.jq"] != CHECKER:
        raise ValueError("scorer drift")
    return digest(wire({p.name: digest(body) for p, body in captured.items()}).encode())


def skills(commit):
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("full commit required")

    def git(*args):
        return subprocess.run(["git", "--no-replace-objects", *args], cwd=ROOT,
                              env=dict(PATH=os.environ["PATH"], GIT_NO_LAZY_FETCH="1",
                                       GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null"),
                              check=True, capture_output=True, timeout=10).stdout

    if git("cat-file", "-t", commit) != b"commit\n":
        raise ValueError("commit required")
    tree = commit + ":claude-plugin/skills/operate"
    files = {}
    for row in git("ls-tree", "-z", tree).split(b"\0")[:-1]:
        metadata, name = row.decode().split("\t", 1)
        if name.endswith(".md"):
            if not metadata.startswith("100644 blob ") or not re.fullmatch(r"[\w-]+\.md", name):
                raise ValueError("invalid skill")
            files["operate/" + name] = git("cat-file", "blob", metadata.split()[-1])
    if not set(SKILLS) <= files.keys():
        raise ValueError("missing instructions")
    return files


def hashes(files):
    return {k: digest(v.strip()) for k, v in files.items()}


def snapshot(root, expected, rev):
    raw = (root / "skills.json").read_bytes()
    if digest(raw) != expected:
        raise ValueError("snapshot drift")
    files = json.loads(raw)[rev]
    if not set(SKILLS) <= files.keys() or not all(
            re.fullmatch(r"operate/[\w-]+\.md", name) for name in files):
        raise ValueError("snapshot paths")
    return {name: body.encode() for name, body in files.items()}


def prepare(directory, args):
    # Explicit list: never copy Git metadata, extra modules or user configuration.
    paths = sources()
    arms = {rev: skills(rev) for rev in (args.base, args.candidate)}
    if hashes(arms[args.base]) == hashes(arms[args.candidate]):
        raise ValueError("identical instructions")
    data = {rev: {k: v.decode() for k, v in files.items()} for rev, files in arms.items()}
    payload = {"skills.json": wire(data).encode()}
    captured = {}
    for path in paths + [ROOT / "claude-plugin/skills" / name for name in SKILLS]:
        if path.resolve() != path or not path.is_file():
            raise ValueError("nonregular source")
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as src:
            payload[path.relative_to(ROOT).as_posix()] = captured[path] = src.read()
    directory.mkdir(parents=True)
    archive = directory / "inputs.tar"
    with tarfile.open(archive, "x") as out:
        for name, body in sorted(payload.items()):
            info = tarfile.TarInfo(name)
            info.size = len(body)
            out.addfile(info, io.BytesIO(body))
    return dict(archive=digest(archive.read_bytes()), snapshot=digest(payload["skills.json"]),
                harness=harness({p: captured[p] for p in paths}))


def plan(args):
    if args.base == args.candidate:
        raise ValueError("two distinct commits required")
    arms = [args.base, args.candidate]
    inputs = {rev: hashes(snapshot(ROOT, args.snapshot, rev) if args.snapshot is not None
                          else skills(rev)) for rev in arms}
    cells = []
    for cli in dict.fromkeys(args.cli or CLIS):
        for i, case in enumerate(dict.fromkeys(args.case or CASES)):
            for rev in (arms[::-1] if i % 2 else arms):
                cells.append(dict(cli=cli, case=case, rev=rev))
    return dict(version=1, trial=secrets.token_hex(16), harness=harness(), inputs=inputs, base=args.base,
                candidate=args.candidate, cells=cells, snapshot=args.snapshot)


def write(path, data):
    body = wire(data).encode() + b"\n"
    with path.open("xb") as out:
        out.write(body)
    return digest(body)


def binding(directory):
    info = directory.stat()
    return digest(wire([info.st_dev, info.st_ino]).encode())


def profile(cli, plan_id):
    if sys.platform != "linux" or not BWRAP.is_file() or os.geteuid() == 0:
        return None
    path = PROFILE / (cli + ".json")
    root = PROFILE / "root"
    if not path.is_file() or not root.is_mount() or not os.statvfs(root).f_flag & os.ST_RDONLY:
        return None
    for p in (PROFILE.parent, PROFILE, path, root, BWRAP):
        if p.is_symlink() or p.stat().st_uid or p.stat().st_mode & 0o022:
            return None
    if BWRAP.stat().st_mode & 0o6000 or not os.access(BWRAP, os.X_OK):
        return None
    data = json.loads(path.read_bytes())
    if (set(data) != {"plan", "model", "version", "image", "approved"}
            or data["plan"] != plan_id or data["approved"] is not True
            or not re.fullmatch("[0-9a-f]{64}", data["image"])
            or not all(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}", data[k])
                       for k in ("model", "version"))):
        return None
    return dict(data, seconds=LIMIT, calls=64, bytes=4194304)


def eligible(directory, manifest, plan_id, index):
    if any(os.path.lexists(directory / f"{index}.{suffix}")
           for suffix in ("started", "unsupported", "json", "digest")):
        raise ValueError("cell already used")
    for prior in range(index):
        if read_cell(directory, manifest, plan_id, prior)[0] is None:
            raise ValueError("prior cell missing")


def claim(directory, manifest, plan_id, index, validate=None):
    # Keep the lock through publication. Never resume a partial run or skip a cell.
    eligible(directory, manifest, plan_id, index)
    if validate:
        validate()
    write(directory / f"{index}.started", dict(plan=plan_id, order=index))


def collect(directory, manifest, plan_id, index, probe_only):
    cell = manifest["cells"][index]
    cli, case = cell["cli"], cell["case"]
    if cli not in CLIS or case not in CASES:
        raise ValueError("invalid cell")
    reason = blocker(cli)
    settings = None if reason else profile(cli, plan_id)
    if settings is None:
        return dict(status="unsupported", reason=reason or "invalid_profile", execution="not_run")
    eligible(directory, manifest, plan_id, index)
    files = (snapshot(ROOT, manifest["snapshot"], cell["rev"])
             if manifest.get("snapshot") is not None else skills(cell["rev"]))
    if hashes(files) != manifest["inputs"][cell["rev"]]:
        raise ValueError("source drift")
    controls()
    path = directory / f"{index}.json"

    def recheck():
        if (manifest["directory"] != binding(directory)
                or digest((directory / "plan.json").read_bytes()) != plan_id
                or manifest["harness"] != harness()
                or blocker(cli) or profile(cli, plan_id) != settings):
            raise ValueError("changed during probe")

    record = trial(cli, case, files, "probe" if probe_only else "real", settings["model"],
                   lambda: claim(directory, manifest, plan_id, index, recheck))
    if record is None:
        return dict(status="unsupported", reason="probe", execution="not_run")
    if probe_only:
        eligible(directory, manifest, plan_id, index)
        recheck()
        return record
    record.update(settings=settings, cell=cell, plan=plan_id, order=index)
    checksum = write(path, record)
    write(directory / f"{index}.digest", checksum)
    return dict(inspect(record), sha256=checksum)


def read_cell(directory, manifest, plan_id, index):
    cell = manifest["cells"][index]
    path = directory / f"{index}.json"
    marker = directory / f"{index}.started"
    if not marker.exists():
        return None, dict(status="not_run")
    if (directory / f"{index}.unsupported").exists():
        return None, dict(status="unsupported", reason="probe", execution="not_run")
    if not path.is_file():
        return None, inspect(None)
    try:
        raw = path.read_bytes()
        record = json.loads(raw)
        control = manifest.get("version") == 2 and manifest.get("mode") == "control"
        if (record["origin"] != ("control" if control else "real") or
                digest(raw) != json.loads((directory / f"{index}.digest").read_bytes())
                or json.loads(marker.read_bytes()) != dict(plan=plan_id, order=index)
                or record["plan"] != plan_id or record["order"] != index
                or record["settings"]["plan"] != plan_id
                or (manifest.get("version") == 2
                    and record["settings"] != dict(manifest["provider"], plan=plan_id))
                or any(record["files"][name] != sha for name, sha in
                       manifest["inputs"][cell["rev"]].items())
                or record["cell"] != cell or record["before"]["id"] != cell["case"]
                or record["cli"] != cell["cli"]):
            raise ValueError("binding")
        outcome = inspect(record)
        if manifest.get("version") == 2:
            from native import PHASES, REASONS
            if (record["phase"] not in PHASES or record["exit"] not in REASONS
                    or (record["exit"] == "finished" and record["phase"] != "complete")
                    or control != (record["settings"]["transport"] == "stdio-control")):
                raise ValueError("diagnostic")
            outcome["diagnostic"] = dict(phase=record["phase"], reason=record["exit"])
        return record, outcome
    except (ValueError, OSError, TypeError, KeyError, AttributeError, IndexError, RecursionError):
        return None, dict(status="incomplete", reason="invalid")


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("controls")
    commands.add_parser("host")
    mac = commands.add_parser("mac", allow_abbrev=False)
    mac.add_argument("mode", choices=("smoke", "compare"))
    mac.add_argument("--cli", action="append", choices=CLIS, required=True)
    source = mac.add_mutually_exclusive_group()
    source.add_argument("--stand-in", action="store_true", help="offline Codex question over stdio")
    source.add_argument("--use-provider", action="store_true",
                     help="send synthetic tasks and skill text to the provider, possibly billable")
    for name in ("prepare", "plan", "preflight", "collect", "replay", "compare"):
        p = commands.add_parser(name)
        p.add_argument("--out", type=Path, required=True)
        if name in ("prepare", "plan"):
            p.add_argument("--base", required=True)
            p.add_argument("--candidate", required=True)
            if name == "prepare":
                continue
            p.add_argument("--snapshot")
            p.add_argument("--case", action="append", choices=CASES)
            p.add_argument("--cli", action="append", choices=CLIS)
        else:
            p.add_argument("--digest", required=True)
        if name in ("preflight", "collect", "replay"):
            p.add_argument("--cell", type=int, required=True)
    args = parser.parse_args()
    if args.command == "mac":
        from mac import run
        if args.stand_in and (args.cli != ["codex"] or args.mode != "smoke"):
            parser.error("stand-in requires smoke --cli codex")
        if STARTUP is None or harness(STARTUP) != harness():
            raise ValueError("changed before controls")
        return run(sys.modules[__name__], args)
    if args.command == "host":
        print(wire(host()))
        return 1
    if args.command == "controls":
        print(wire(controls()))
        return 0
    directory = args.out.resolve()
    if not directory.is_relative_to(ROOT / "target/scratch"):
        raise ValueError("outside scratch")
    path = directory / "plan.json"
    if args.command == "prepare":
        print(wire(prepare(directory, args)))
        return 0
    if args.command == "plan":
        manifest = plan(args)
        directory.mkdir(parents=True)
        manifest["directory"] = binding(directory)
        print(wire(dict(digest=write(path, manifest), cells=len(manifest["cells"]))))
        return 0
    raw = path.read_bytes()
    manifest = json.loads(raw)
    if digest(raw) != args.digest or manifest["harness"] != harness() or manifest["version"] not in (1, 2):
        raise ValueError("plan drift")
    cells = manifest["cells"]
    if manifest["version"] == 2:
        if args.command == "compare":
            from mac import summarize
            result = summarize(sys.modules[__name__], directory, manifest, args.digest)
            print(wire(result))
            return 0 if result["status"] == "pass" else 1
        if args.command != "replay":
            raise ValueError("use a fresh Mac plan")
    if hasattr(args, "cell") and not 0 <= args.cell < len(cells):
        raise ValueError("cell")
    if args.command in ("preflight", "collect"):
        with path.open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if digest(lock.read()) != args.digest or manifest["directory"] != binding(directory):
                raise ValueError("plan changed")
            result = collect(directory, manifest, args.digest, args.cell, args.command == "preflight")
    elif args.command == "replay":
        _, result = read_cell(directory, manifest, args.digest, args.cell)
    else:
        passed = bool(cells)
        for i in range(0, len(cells), 2):
            pair = [read_cell(directory, manifest, args.digest, k) for k in (i, i+1)]
            comparable = all(r for r, _ in pair) and matched(pair[0][0], pair[1][0])
            left, right = (outcome for _, outcome in pair)
            passed &= comparable and left["status"] == right["status"] == "pass"
            print(wire(dict(first=i, second=i+1, cells=cells[i:i+2], matched=comparable, results=[left, right],
                            same_skills=manifest["inputs"][manifest["base"]] ==
                            manifest["inputs"][manifest["candidate"]])))
        return 0 if passed else 1
    print(wire(result))
    return 0 if result["status"] == "pass" else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        print('{"status":"incomplete","reason":"interrupted"}')
        sys.exit(130)
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError, KeyError, TypeError):
        print('{"status":"incomplete","reason":"preparation_or_input"}')
        sys.exit(2)
