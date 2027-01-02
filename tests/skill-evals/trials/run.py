"""Explicit offline controls, isolated collection and paired replay."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from collect import BWRAP, LIMIT, PROFILE, trial
from fixture import CASES, SKILLS, SUITE, WRITTEN
from trace import digest, replay, wire

ROOT = SUITE.parents[1]
CLIS = ("codex", "claude")


def same_conditions(a, b):
    keys = ("cli", "before", "prompt", "settings", "inputs")
    return all(a[k] == b[k] for k in keys) and all(not replay(row)["gaps"] for row in (a, b))


def matched(a, b):
    return a["origin"] == b["origin"] == "real" and same_conditions(a, b)


def controls():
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
            for index in (1, 0):
                try:
                    claim(directory, manifest, "control", index)
                except (ValueError, FileExistsError):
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
    return report


def inspect(record):
    if record is None:
        return dict(status="incomplete", reason="missing")
    return replay(record)


def harness():
    inputs = [*sorted(HERE.glob("*.py")), *(SUITE / n for n in
              ("stage.sh", "cases.txt", "evals.json", "check.jq", "pefleet"))]
    return digest(wire({p.name: digest(p.read_bytes()) for p in inputs}).encode())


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


def plan(args):
    if args.base == args.candidate:
        raise ValueError("two distinct commits required")
    arms = [args.base, args.candidate]
    inputs = {rev: hashes(skills(rev)) for rev in arms}
    cells = []
    for cli in dict.fromkeys(args.cli or CLIS):
        for i, case in enumerate(dict.fromkeys(args.case or CASES)):
            for rev in (arms[::-1] if i % 2 else arms):
                cells.append(dict(cli=cli, case=case, rev=rev))
    return dict(version=1, trial=secrets.token_hex(16), harness=harness(), inputs=inputs, base=args.base,
                candidate=args.candidate, cells=cells)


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
    for p in (PROFILE, path, root, BWRAP):
        if p.is_symlink() or p.stat().st_uid or p.stat().st_mode & 0o022:
            return None
    data = json.loads(path.read_bytes())
    if (set(data) != {"plan", "model", "version", "image", "approved"}
            or data["plan"] != plan_id or data["approved"] is not True
            or not re.fullmatch("[0-9a-f]{64}", data["image"])
            or not all(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}", data[k])
                       for k in ("model", "version"))):
        return None
    return dict(data, seconds=LIMIT, calls=64, bytes=4194304)


def claim(directory, manifest, plan_id, index):
    # Keep the lock through publication. Never resume a partial run or skip a cell.
    for prior in range(index):
        if read_cell(directory, manifest, plan_id, prior)[0] is None:
            raise ValueError("prior cell missing")
    write(directory / f"{index}.started", dict(plan=plan_id, order=index))


def collect(directory, manifest, plan_id, index):
    cell = manifest["cells"][index]
    cli, case = cell["cli"], cell["case"]
    settings = profile(cli, plan_id)
    if settings is None:
        reason = "isolation_or_authorization"
        if sys.platform != "linux":
            reason = "requires_linux"
        elif not BWRAP.is_file():
            reason = "missing_bwrap"
        return dict(status="unsupported", reason=reason, execution="not_run")
    files = skills(cell["rev"])
    if hashes(files) != manifest["inputs"][cell["rev"]]:
        raise ValueError("source drift")
    controls()
    path = directory / f"{index}.json"
    claim(directory, manifest, plan_id, index)
    try:
        record = trial(cli, case, files, "real", settings["model"])
    except RuntimeError:
        write(directory / f"{index}.unsupported", plan_id)
        return dict(status="unsupported", reason="probe", execution="not_run")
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
        if (record["origin"] != "real" or
                digest(raw) != json.loads((directory / f"{index}.digest").read_bytes())
                or json.loads(marker.read_bytes()) != dict(plan=plan_id, order=index)
                or record["plan"] != plan_id or record["order"] != index
                or record["settings"]["plan"] != plan_id
                or any(record["files"][name] != sha for name, sha in
                       manifest["inputs"][cell["rev"]].items())
                or record["cell"] != cell or record["before"]["id"] != cell["case"]
                or record["cli"] != cell["cli"]):
            raise ValueError("binding")
        return record, inspect(record)
    except (ValueError, OSError, TypeError, KeyError, AttributeError, IndexError, RecursionError):
        return None, dict(status="incomplete", reason="invalid")


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("controls")
    for name in ("plan", "collect", "replay", "compare"):
        p = commands.add_parser(name)
        p.add_argument("--out", type=Path, required=True)
        if name == "plan":
            p.add_argument("--base", required=True)
            p.add_argument("--candidate", required=True)
            p.add_argument("--case", action="append", choices=CASES)
            p.add_argument("--cli", action="append", choices=CLIS)
        else:
            p.add_argument("--digest", required=True)
        if name in ("collect", "replay"):
            p.add_argument("--cell", type=int, required=True)
    args = parser.parse_args()
    if args.command == "controls":
        print(wire(controls()))
        return 0
    directory = args.out.resolve()
    if not directory.is_relative_to(ROOT / "target/scratch"):
        raise ValueError("outside scratch")
    path = directory / "plan.json"
    if args.command == "plan":
        manifest = plan(args)
        directory.mkdir(parents=True)
        manifest["directory"] = binding(directory)
        print(wire(dict(digest=write(path, manifest), cells=len(manifest["cells"]))))
        return 0
    raw = path.read_bytes()
    manifest = json.loads(raw)
    if digest(raw) != args.digest or manifest["harness"] != harness() or manifest["version"] != 1:
        raise ValueError("plan drift")
    cells = manifest["cells"]
    if hasattr(args, "cell") and not 0 <= args.cell < len(cells):
        raise ValueError("cell")
    if args.command == "collect":
        with path.open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if digest(lock.read()) != args.digest or manifest["directory"] != binding(directory):
                raise ValueError("plan changed")
            result = collect(directory, manifest, args.digest, args.cell)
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
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError, KeyError, TypeError):
        print('{"status":"incomplete","reason":"preparation_or_input"}')
        sys.exit(2)
