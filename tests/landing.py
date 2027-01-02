"""One supervised local landing experiment. See CONTRIBUTING.md before use."""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def git(directory, *args):
    return sp.check_output(
        ["git", "--no-replace-objects", "-c", "core.hooksPath=/dev/null", *args],
        cwd=directory, timeout=30,
    ).decode().removesuffix("\n")


def tip(directory, ref="HEAD"):
    return git(directory, "rev-parse", "--verify", ref + "^{commit}")


def clean(directory, ref, expected):
    require(git(directory, "rev-parse", "--symbolic-full-name", "HEAD") == ref
            and tip(directory) == expected, "wrong branch or stale commit")
    require(not git(directory, "status", "--porcelain", "--untracked-files=all",
                    "--ignore-submodules=none"), "dirty checkout")
    own = Path(git(directory, "rev-parse", "--absolute-git-dir"))
    for name in ("MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "BISECT_START",
                 "rebase-merge", "rebase-apply", "sequencer", "index.lock"):
        require(not (own / name).exists(), "Git operation in progress")


def candidate(directory):
    base, work = tip(directory, "refs/heads/main"), tip(directory)
    require(git(directory, "show", "-s", "--format=%P", work) == base,
            "need one direct child of current main")
    require(git(directory, "rev-parse", "--is-shallow-repository") == "false"
            and not git(directory, "replace", "-l"), "ambiguous history")
    delta = git(directory, "diff", "--raw", "-z", "--no-renames", "--no-ext-diff",
                "--ignore-submodules=none", base, work, "--")
    require(re.fullmatch(r":100644 100644 [a-f0-9]+ [a-f0-9]+ M\0docs/PATTERN\.md\0", delta),
            "only docs/PATTERN.md qualifies")

    # Accept one plain paragraph in the introduction, before any Markdown blocks.
    def paragraphs(commit):
        # Keep the final newline in the comparison.
        text = sp.check_output(["git", "--no-replace-objects", "cat-file", "blob",
                                commit + ":docs/PATTERN.md"], cwd=directory).decode()
        require(text.endswith("\n"), "no final newline")
        return text[:-1].split("\n\n")

    old, new = paragraphs(base), paragraphs(work)
    require(len(old) == len(new) and old[0].startswith("# "), "changed structure")
    changed = [i for i, pair in enumerate(zip(old, new)) if pair[0] != pair[1]]
    require(len(changed) == 1 and changed[0] > 0, "need one changed paragraph")
    i = changed[0]
    for para in old[1:i + 1] + [new[i]]:
        require(all(re.fullmatch(r"[A-Za-z][A-Za-z0-9 ,.'()-]*", line)
                    and line == line.strip() and "  " not in line
                    for line in para.split("\n")), "not plain prose")
    require(old[i].replace("\n", " ") == new[i].replace("\n", " ")
            and old[i].count("\n") + new[i].count("\n") < 39, "not a small reflow")
    return base, work


def scratch(directory):
    path = directory / "target/scratch"
    require(path.resolve() == path, "linked scratch directory")
    path.mkdir(exist_ok=True, parents=True)
    return Path(tempfile.mkdtemp(prefix="landing-", dir=path))


def environment(directory):
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("PEFLEET_", "GIT_", "CARGO_TARGET_DIR"))}
    env.update(CARGO_TARGET_DIR=str(directory / "target/scratch/build"),
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null", PWD=str(directory))
    return env


def quick(directory, base, work, out):
    started = time.monotonic()
    print("Quick checks only:", base, work, out, flush=True)
    git(directory, "diff", "--check", base, work, "--")
    for args in ("fmt --check", "clippy --workspace --all-targets --locked -- -D warnings",
                 "build --locked", "test --locked -p pefleet --test parts documents::"):
        name = args.split()[0]
        with (out / name).open("x") as log:
            sp.run(["cargo", *args.split()], cwd=directory, env=environment(directory),
                   stdout=log, stderr=sp.STDOUT, check=True, timeout=600)
    output = (out / "test").read_text()
    for name in ("links_lead_somewhere", "a_page_has_each_anchor_once"):
        require(f"test documents::{name} ... ok" in output.splitlines(), "missing " + name)
    require(re.search(r"^test result: ok\. [1-9]\d* passed; 0 failed; 0 ignored;", output, re.M),
            "incomplete affected tests")
    print(f"Quick checks took {time.monotonic() - started:.2f} s", flush=True)


def fingerprint(program):
    require(program.is_absolute() and program.is_file() and os.access(program, os.X_OK),
            "need absolute executable")
    return hashlib.sha256(program.read_bytes()).hexdigest()


def lock(path, wait=False):
    file = os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW, 0o600), "a")
    fcntl.flock(file, fcntl.LOCK_EX if wait else fcntl.LOCK_EX | fcntl.LOCK_NB)
    return file


def active(path):
    try:
        lock(path).close()
        return False
    except BlockingIOError:
        return True


def programs(directory):
    metadata = sp.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=directory, env=environment(directory), timeout=60)
    expected = sorted(target["name"] + " " + target["kind"][0]
                      for package in json.loads(metadata)["packages"]
                      for target in package["targets"] if target["test"])
    require("parts test" in expected and "outside test" in expected, "missing test targets")
    return expected


class Pilot:
    def __init__(self):
        self.cwd = Path.cwd()
        require(not any(os.environ.get(k) for k in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE",
                    "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY")), "unexpected Git override")
        require(git(self.cwd, "rev-parse", "--show-toplevel") == str(self.cwd),
                "run from worktree root")
        common = Path(git(self.cwd, "rev-parse", "--path-format=absolute", "--git-common-dir"))
        self.main = common.parent
        require(common == self.main / ".git" and common.resolve() == common,
                "need an ordinary primary checkout")
        self.home = common / "landing-pilot"
        self.home.mkdir(mode=0o700, exist_ok=True)
        require(not self.home.is_symlink() and self.home.stat().st_uid == os.getuid()
                and not self.home.stat().st_mode & 0o077, "unsafe state directory")
        self.record = self.home / "current"
        self.mutex = self.home / "move"
        self.runner = self.home / "runner"

    def read(self):
        require(not self.record.is_symlink(), "linked pilot state")
        state = json.loads(self.record.read_text())
        require(state["repository"] == str(self.main)
                and state["phase"] in ("pending", "failed", "passed")
                and re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", state["commit"]),
                "invalid pilot record")
        if "ready" in state:
            require(re.fullmatch(r"landing-[a-z0-9_]+", state["ready"]), "bad reservation")
        for key in ("clone", "output"):
            path = Path(state[key])
            require(path.resolve() == path and path.is_relative_to(self.main / "target/scratch"),
                    "unsafe evidence path")
        return state

    def save(self, state):
        state.update(repository=str(self.main), updated=int(time.time()))
        with tempfile.NamedTemporaryFile(dir=self.home, mode="w", delete=False) as file:
            json.dump(state, file)
            file.flush()
            os.fsync(file.fileno())
        os.replace(file.name, self.record)
        fd = os.open(self.home, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
        self.show(state)

    def show(self, state):
        phase = state["phase"]
        if phase == "pending" and not active(self.runner):
            phase += " (interrupted, inspect and resume)"
        if phase == "passed" and state.get("ready") and active(self.home / state["ready"]):
            phase += " ready " + state["candidate"]
        print(phase, state["commit"], "owner", state["owner"], state["output"],
              state.get("seconds", "-"), "s", flush=True)
        if state["phase"] == "failed":
            print("Hold new work. Repair under full review or inspect the inverse diff:",
                  "git diff", state["commit"], state["base"], flush=True)

    def guard(self):
        state = self.read()
        require(state["phase"] == "passed" and state["commit"] == tip(self.main, "refs/heads/main"),
                "main has no current full pass")
        self.evidence(state)
        return state

    def checkout(self, base):
        clean(self.main, "refs/heads/main", base)
        require(git(self.main, "worktree", "list", "--porcelain").splitlines().count(
            "branch refs/heads/main") == 1, "ambiguous main checkout")

    def clone(self, commit):
        clone = scratch(self.main) / "copy"
        git(self.main, "clone", "--no-local", "--no-checkout", "--quiet", "--",
            str(self.main), str(clone))
        git(clone, "checkout", "--quiet", "--detach", commit)
        clean(clone, "HEAD", commit)
        return clone

    def watch(self, branch, suite, public, held):
        base = self.guard()["commit"]
        self.checkout(base)
        work = tip(self.main, "refs/heads/" + branch)
        clone = self.clone(work)
        require(candidate(clone) == (base, work), "candidate changed")
        require(programs(clone) == self.read()["programs"], "test targets changed")
        token = clone.parent.name
        with lock(self.home / token) as pulse:
            with lock(self.mutex):
                state = self.guard()
                require(state["commit"] == base and state["suite"] == fingerprint(suite),
                        "base or suite changed")
                state.update(ready=token, candidate=work, branch=branch, clone=str(clone),
                             runner=str(suite), public=fingerprint(public))
                self.save(state)
            deadline = time.monotonic() + 1800
            while time.monotonic() < deadline:
                time.sleep(.25)
                state = self.read()
                require(state.get("ready") == token, "reservation lost")
                if state["phase"] == "pending":
                    # Intent is visible before Git finishes. Wait for the mover.
                    with lock(self.mutex, wait=True):
                        require(self.read() == state, "landing changed")
                    self.full(state, suite, held)
                    return
                os.utime(pulse.fileno())
            raise ValueError("no landing in 30 minutes")

    def land(self, public):
        env = os.environ
        goal, branch = env["PEFLEET_GOAL_ID"], env["PEFLEET_GOAL_BRANCH"]
        base, work = candidate(self.cwd)
        require(goal and branch == "pefleet/" + goal and env["PEFLEET_GOAL_TARGET"] == "main"
                and env["PEFLEET_GOAL_BASE"] == base and env["PEFLEET_STEP_COMMIT"] == work
                and env["PEFLEET_STEP_APPROVED_BY"] == "person"
                and not env["PEFLEET_GOAL_REJECTED_BASES"], "need exact personal approval")
        state = self.guard()
        require(state.get("candidate") == work and state["branch"] == branch
                and active(self.home / state["ready"]), "verifier not ready")
        self.checkout(base)
        clean(self.cwd, "refs/heads/" + branch, work)
        report = scratch(self.main)
        quick(self.cwd, base, work, report)
        require(fingerprint(public) == state["public"], "history check changed")
        with (report / "history").open("x") as log:
            sp.run([public], stdout=log, stderr=sp.STDOUT, check=True, timeout=60)
        pulse = self.home / state["ready"]
        before = pulse.stat().st_mtime_ns
        deadline = time.monotonic() + 3
        while pulse.stat().st_mtime_ns == before:
            require(time.monotonic() < deadline, "verifier did not answer")
            time.sleep(.05)
        with lock(self.mutex):
            require(self.guard() == state and candidate(self.cwd) == (base, work),
                    "stale quick checks")
            clean(self.cwd, "refs/heads/" + branch, work)
            clean(Path(state["clone"]), "HEAD", work)
            self.checkout(base)
            require(fingerprint(public) == state["public"], "history check changed")
            require(fingerprint(Path(state["runner"])) == state["suite"], "suite changed")
            require(active(pulse), "verifier stopped")
            state.update(phase="pending", base=base, commit=work, owner=goal,
                         output=str(report), quick=str(report))
            state.pop("seconds", None)
            (report / "quick.json").write_text(json.dumps(state))
            self.save(state)
            git(self.main, "merge", "--ff-only", "--no-squash", "--no-autostash",
                "--no-overwrite-ignore", work)
            self.checkout(work)
            print("Landed", work, "full verification pending")

    @staticmethod
    def evidence(state):
        out = Path(state["output"])
        rows = (out / "results").read_text().splitlines()
        require(len(rows) == 4 and all(re.fullmatch(name + r" 0 \d+", row)
                for name, row in zip(("fmt", "clippy", "build", "cargo"), rows)),
                "invalid suite results")
        cargo = (out / "cargo.txt").read_text()
        ran = sorted(name + " " + kind for name, kind in
                     re.findall(r"^ok (\S+) \((\w+)\), \d+ s$", cargo, re.M))
        totals = re.findall(r"^test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; "
                            r"0 measured; 0 filtered out;", cargo, re.M)
        count = sum(int(passed) for passed, _ in totals)
        # Only the optional integration with a separate disposable peer is
        # ignored by the ordinary local suite. Never count it as a pass.
        ignored = re.findall(r"^test (\S+) \.\.\. ignored", cargo, re.M)
        optional = {"inbox::pehq::local::rust_peer", "inbox::pehq::local::rust_inbox"}
        require(sum(int(skipped) for _, skipped in totals) == len(ignored) == len(set(ignored))
                and set(ignored) <= optional, "unexpected ignored test")
        require(ran == state["programs"] and len(totals) >= len(ran) and count > 0
                and len(totals) == len(re.findall("^test result:", cargo, re.M))
                and not re.search(r"^FAILED| \.\.\. FAILED$", cargo, re.M)
                and re.search(r"all test programs passed, \d+ s\n\Z", cargo),
                "missing, partial or conflicting workspace test output")
        summary = (out / "summary.md").read_text()
        require("FAILED" not in summary
                and re.findall(r"^Commit (\w+), \d+ s in all\.", summary, re.M) == [state["commit"]]
                and re.findall(r"^\| cargo \| ok (\d+) passed, 0 failed \|", summary, re.M)
                == [str(count)],
                "missing full pass for this commit")

    def full(self, state, suite, held):
        commit = state["commit"]
        require(state["suite"] == fingerprint(suite), "suite changed")
        clone = Path(state["clone"])
        clean(clone, "HEAD", commit)
        out = scratch(clone)
        state.update(output=str(out))
        self.save(state)
        started = time.monotonic()
        try:
            with (out / "log").open("x") as log:
                expected = programs(clone)
                require(state.get("programs", expected) == expected, "test targets changed")
                state["programs"] = expected
                # Keep the inherited lock until the actual suite exits, even on
                # timeout. Never start a second suite under a surviving process.
                child = sp.Popen([suite, out], cwd=clone, env=environment(clone), stdout=log,
                                 stderr=sp.STDOUT, pass_fds=(held.fileno(),))
                require(child.wait(timeout=3 * 3600) == 0, "suite failed")
            clean(clone, "HEAD", commit)
            self.evidence(state)
            require(state["suite"] == fingerprint(suite), "suite changed")
            # After a crash even a possibly landed revision merits a full run.
            # A missing transition holds admission for manual reconciliation.
            git(self.main, "merge-base", "--is-ancestor", commit, "refs/heads/main")
        except Exception:
            state["phase"] = "failed"
            raise
        else:
            state["phase"] = "passed"
        finally:
            state.pop("ready", None)
            state["seconds"] = round(time.monotonic() - started, 2)
            self.save(state)

    def verify(self, suite, held):
        with lock(self.mutex):
            if self.record.exists():
                require(self.read()["phase"] != "pending", "resume outstanding work first")
            commit = tip(self.main, "refs/heads/main")
            self.checkout(commit)
            clone = self.clone(commit)
            state = dict(phase="pending", owner="maintainer", base=commit, commit=commit,
                         suite=fingerprint(suite), clone=str(clone), output=str(clone.parent))
            self.save(state)
        self.full(state, suite, held)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    ops = parser.add_subparsers(dest="op", required=True)
    for name in ("guard", "status", "quick"):
        ops.add_parser(name)
    ops.add_parser("land").add_argument("public", type=Path)
    for name in ("watch", "verify", "resume"):
        command = ops.add_parser(name)
        if name == "watch":
            command.add_argument("branch")
        command.add_argument("suite", type=Path)
        if name == "watch":
            command.add_argument("public", type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    pilot = Pilot()
    if args.op == "status":
        state = pilot.read()
        if state["phase"] == "passed":
            pilot.evidence(state)
        pilot.show(state)
    elif args.op == "guard":
        with lock(pilot.mutex):
            require(pilot.guard()["commit"] == tip(pilot.cwd), "worktree is on another base")
    elif args.op == "quick":
        base, work = candidate(pilot.cwd)
        ref = git(pilot.cwd, "symbolic-ref", "HEAD")
        clean(pilot.cwd, ref, work)
        quick(pilot.cwd, base, work, scratch(pilot.main))
        clean(pilot.cwd, ref, work)
        require(candidate(pilot.cwd) == (base, work), "stale result")
    elif args.op == "land":
        pilot.land(args.public)
    else:
        require(pilot.cwd == pilot.main, "run verifier in the primary checkout")
        with lock(pilot.runner) as held:
            if args.op == "watch":
                pilot.watch(args.branch, args.suite, args.public, held)
            elif args.op == "verify":
                pilot.verify(args.suite, held)
            else:
                state = pilot.read()
                require(state["phase"] == "pending" and not active(pilot.mutex),
                        "no interrupted verification")
                # Do not trust a partial build or depend on a surviving scratch copy.
                state["clone"] = str(pilot.clone(state["commit"]))
                pilot.full(state, args.suite, held)


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError, OSError, sp.SubprocessError) as error:
        sys.exit(f"Hold landing and inspect status. Use the strict procedure: {error}")
