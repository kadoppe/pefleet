"""File one public issue by direct request or advance grant. No queue access."""
import datetime as dt
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import uuid

HOME = Path(os.environ.get("HOME", ""))
STORE = HOME / ".config/pefleet/issue-filing"
REPO = r"github\.com/[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_.-]+"
PUBLISHER = r"github:[1-9][0-9]*"
FOOTER = "\n\nFiled by an agent. Filing alone does not request work."
UNSAFE = re.compile(
    r"[/\\@]|<!--|www\.|\]\(|\b(?:password|secret|token|api[_ -]?key|bearer)\b"
    r"|gh[pousr]_|github_pat_|AKIA[A-Z0-9]{16}|-----BEGIN|sk-\w{12}", re.I)
LIMIT = 16384


class Refusal(Exception):
    """A fixed message safe to show to the person."""


def require(condition, reason):
    if not condition:
        raise Refusal(reason)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate field")
    return result


def decode(raw):
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique)


def digest(title, body):
    raw = json.dumps([title, body], ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(raw.encode()).hexdigest()


def key(title):
    return " ".join(title.casefold().split())


def draft(action, repo):
    raw = sys.stdin.buffer.read(LIMIT + 1)
    require(len(raw) <= LIMIT, "draft too large")
    data = decode(raw)
    fields = {"kind", "source", "privacy", "duplicates", "title", "body"}
    if action == "direct":
        fields.update(("repository_id", "publisher"))
    require(type(data) is dict and set(data) == fields
        and data["kind"] in ("bug", "improvement")
        and data["source"] == "direct-public-request"
        and data["privacy"] == "passed" and data["duplicates"] == "clear", "draft checks")
    title, body = data["title"], data["body"]
    require(type(title) is str and type(body) is str and title.strip() and body.strip()
            and title == title.strip() and not re.search(r"""['"$`\n]""", title), "draft text")
    body += FOOTER
    for field in (title, body):
        require(field.replace("\n", "").isprintable() and not UNSAFE.search(field), "draft privacy")
    target = None
    if action == "direct":
        target = dict(repository=repo, repository_id=data["repository_id"],
                      publisher=data["publisher"])
        require(destination(target), "invalid destination")
    return title, body, target


def private_store(action):
    require(HOME.is_absolute() and HOME.resolve() == HOME, "unsafe home")
    for path in (STORE, Path(__file__).resolve()):
        for parent in path.parents:
            require(not (parent / ".git").exists(), "checkout")
    for directory in (HOME, HOME / ".config", STORE.parent, STORE):
        try:
            info = directory.lstat()
        except FileNotFoundError:
            if directory == HOME:
                raise
            if action == "history":
                return False
            if action != "direct":
                raise
            directory.mkdir(mode=0o700, exist_ok=True)
            info = directory.lstat()
        mask = 0o077 if directory == STORE else 0o022
        require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
                and not info.st_mode & mask, "unsafe directory")
    require(not (STORE / ".git").exists(), "checkout")
    return True


def private_file(name, append=False):
    flags = os.O_RDWR | os.O_APPEND | os.O_CREAT if append else os.O_RDONLY
    fd = os.open(STORE / name, flags | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    info = os.fstat(fd)
    if not (stat.S_ISREG(info.st_mode) and info.st_nlink == 1
            and info.st_uid == os.getuid() and not info.st_mode & 0o077):
        os.close(fd)
        raise ValueError("unsafe file")
    return os.fdopen(fd, "a+b" if append else "rb")


def now():
    return dt.datetime.now(dt.timezone.utc)


def timestamp(value):
    require(re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z", value), "time")
    return dt.datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=dt.timezone.utc)


def destination(data):
    return (re.fullmatch(REPO, data["repository"])
            and data["repository"].split("/")[-1] not in (".", "..")
            and re.fullmatch(r"[A-Za-z0-9_=-]+", data["repository_id"])
            and re.fullmatch(PUBLISHER, data["publisher"]))


def grant(repo):
    try:
        with private_file("grant.json") as f:
            raw = f.read(LIMIT + 1)
    except FileNotFoundError:
        raise Refusal("missing grant") from None
    require(len(raw) <= LIMIT, "grant size")
    data = decode(raw)
    require(type(data) is dict and set(data) == {
        "policy", "repository", "repository_id", "publisher", "expires_at"
    } and data["policy"] == "public-routine-v1" and destination(data)
        and timestamp(data["expires_at"]) > now(), "invalid or expired grant")
    require(data["repository"] == repo, "repository outside grant")
    return data


# Use the node ID for the mutation, even if the repository changes hands.
FIELDS = """number url title body author { ... on User { databaseId } }
            repository { id nameWithOwner }"""
CREATE = """mutation($input:CreateIssueInput!) {
  createIssue(input:$input) { issue { %s } }
}""" % FIELDS
LOOK = """query($owner:String!, $name:String! %s) {
  viewer { databaseId }
  repository(owner:$owner,name:$name) { id nameWithOwner visibility hasIssuesEnabled %s }
}"""
PAGE = """issues(first:100,after:$after,states:[OPEN,CLOSED]) {
  pageInfo { hasNextPage endCursor } nodes { %s }
}"""


def github(query, variables):
    require(all(Path(p).is_absolute() for p in os.environ["PATH"].split(os.pathsep)),
            "unsafe PATH")
    gh = Path(shutil.which("gh")).resolve(strict=True)
    require(not any((p / ".git").exists() for p in gh.parents), "checkout")
    env = {"PATH": os.environ["PATH"], "HOME": str(HOME), "GH_PROMPT_DISABLED": "1"}
    response = subprocess.run(
        [gh, "api", "--hostname", "github.com", "graphql", "--input", "-"],
        input=json.dumps(dict(query=query, variables=variables)).encode(),
        capture_output=True, check=True, timeout=30, cwd=STORE, env=env)
    result = decode(response.stdout)
    require(not result.get("errors"), "GitHub errors")
    return result["data"]


def same_repo(repo, target):
    return (repo["id"] == target["repository_id"]
            and "github.com/" + repo["nameWithOwner"] == target["repository"])


def lookup(target, fields=None, cursor=None):
    _, owner, name = target["repository"].split("/")
    args = dict(owner=owner, name=name)
    query = LOOK % ("", "")
    if fields:
        query = LOOK % (", $after:String", PAGE % fields)
        args["after"] = cursor
    result = github(query, args)
    repo = result["repository"]
    viewer = result["viewer"]["databaseId"]
    require(type(viewer) is int and f"github:{viewer}" == target["publisher"]
            and same_repo(repo, target) and repo["visibility"] == "PUBLIC"
            and repo["hasIssuesEnabled"] is True, "grant mismatch" if "policy" in target
            else "destination mismatch")
    return repo


def issues(target, fields):
    cursor = None
    seen = set()
    while True:
        page = lookup(target, fields, cursor)["issues"]
        require(type(page["nodes"]) is list, "incomplete")
        yield from page["nodes"]
        info = page["pageInfo"]
        if info["hasNextPage"] is False:
            return
        cursor = info["endCursor"]
        require(info["hasNextPage"] is True and type(cursor) is str
                and cursor and cursor not in seen, "incomplete")
        seen.add(cursor)


def matches(issue, record):
    author = issue["author"] or {}
    return (same_repo(issue["repository"], record)
            and "github:" + str(author.get("databaseId")) == record["publisher"]
            and digest(issue["title"], issue["body"]) == record["digest"])


def valid_url(record):
    number = record["number"]
    return (type(number) is int and number > 0
            and record["url"] == f"https://{record['repository']}/issues/{number}")


def history(journal):
    journal.seek(0)
    records = {}
    for line in journal:
        entry = decode(line)
        attempt = entry["attempt"]
        require(line.endswith(b"\n") and re.fullmatch("[a-f0-9]{32}", attempt)
                and destination(entry) and timestamp(entry["time"])
                and entry["key"] and key(entry["key"]) == entry["key"]
                and re.fullmatch("[a-f0-9]{64}", entry["digest"]), "journal")
        if entry["status"] == "pending":
            require(attempt not in records and set(entry) == {
                "repository", "repository_id", "publisher", "time", "attempt", "key", "digest", "status"
            }, "journal")
        else:
            previous = records[attempt]
            require(previous["status"] == "pending" and valid_url(entry)
                    and entry == dict(previous, status="confirmed", number=entry["number"],
                                      url=entry["url"]), "journal")
        records[attempt] = entry
    return records


def append(journal, entry):
    journal.write(json.dumps(entry).encode() + b"\n")
    journal.flush()
    os.fsync(journal.fileno())


def confirm(journal, record, issue):
    entry = dict(record, status="confirmed", url=issue["url"], number=issue["number"])
    require(matches(issue, record) and valid_url(entry), "unverified")
    append(journal, entry)
    print(entry["url"], entry["publisher"])


def pending(attempt):
    print("Result pending. Check history and reconcile", attempt, "before filing again.", file=sys.stderr)
    return 2


def run(journal, action, value, payload):
    records = history(journal)
    if action == "history":
        for record in records.values():
            print(json.dumps(record))
        return 0
    if action == "reconcile":
        record = records[value]
        require(record["status"] == "pending", "already confirmed")
    else:
        for item in records.values():
            if item["repository"] == value and item["status"] == "pending":
                return pending(item["attempt"])
        title, body, target = payload
        if action == "file":
            target = grant(value)
        for item in records.values():
            if item["repository_id"] == target["repository_id"]:
                if item["status"] == "pending":
                    return pending(item["attempt"])
                require(item["key"] != key(title), "duplicate")
        for issue in issues(target, "title"):
            require(key(issue["title"]) != key(title), "duplicate")
        lookup(target)
        if action == "file":
            require(grant(value) == target, "grant changed")
        record = dict(repository=value, repository_id=target["repository_id"],
                      publisher=target["publisher"], time=now().strftime("%Y-%m-%dT%H:%M:%SZ"),
                      attempt=uuid.uuid4().hex, key=key(title), digest=digest(title, body),
                      status="pending")
        append(journal, record)
        directory = os.open(STORE, os.O_RDONLY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)

    # From here even a broken reply or local write failure can mean a public issue.
    try:
        if action == "reconcile":
            issue, = [i for i in issues(record, FIELDS) if matches(i, record)]
        else:
            data = dict(repositoryId=record["repository_id"], title=title, body=body)
            # The journal sync may have taken long enough for consent to lapse.
            if action == "file":
                require(grant(value) == target, "grant changed")
            issue = github(CREATE, {"input": data})["createIssue"]["issue"]
        confirm(journal, record, issue)
        return 0
    except Exception:
        return pending(record["attempt"])


def main(args):
    try:
        if args == ["history"]:
            args.append("")
        else:
            require(len(args) == 2 and args[0] in ("file", "direct", "reconcile"), "arguments")
        # No one waiting for input should prevent another session reading history.
        payload = draft(*args) if args[0] in ("file", "direct") else None
        if not private_store(args[0]):
            return 0
        with private_file("history.jsonl", append=True) as journal:
            fcntl.flock(journal, fcntl.LOCK_EX)
            return run(journal, *args, payload)
    except Refusal as error:
        print("Stopped:", error, file=sys.stderr)
        return 1
    except Exception:
        # Never echo the payload, GitHub errors or local paths.
        print("Stopped: check grant, repository, draft, history and GitHub response", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
