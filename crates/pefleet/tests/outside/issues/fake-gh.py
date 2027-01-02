"""GraphQL stand-in installed as the only gh on PATH."""
import json
import os
from pathlib import Path
import sys

(Path.home() / "started").write_text(sys.argv[0])
assert sys.argv[1:] == ["api", "--hostname", "github.com", "graphql", "--input", "-"]
assert "GH_TOKEN" not in os.environ
home = Path.home()
mode = (home / "mode").read_text() if (home / "mode").exists() else ""
request = json.load(sys.stdin)
query = request["query"]
args = request["variables"]
repo = dict(id="R_1", nameWithOwner="ada/tools", visibility="PRIVATE" if mode == "private" else "PUBLIC",
            hasIssuesEnabled=True)
user = dict(databaseId=1)
with (home / "queries").open("a") as log:
    print(json.dumps(request), file=log)


def issue(data):
    return dict(title=data["title"], body=data["body"], author=user, number=7,
                url="https://github.com/ada/tools/issues/7", repository=repo.copy())


if "createIssue" in query:
    with (home / "posts").open("a") as log:
        print(json.dumps(args["input"]), file=log)
    if mode == "lost":
        sys.exit(1)
    result = dict(createIssue=dict(issue=issue(args["input"])))
else:
    assert args["owner"] == "ada" and args["name"] == "tools"
    if "issues(" in query:
        if mode == "revoke":
            (home / ".config/pefleet/issue-filing/grant.json").unlink()
        if mode == "switch":
            (home / "mode").write_text("switched")
        nodes = []
        if mode == "visible":
            nodes.append(issue(json.loads((home / "posts").read_text())))
        if mode == "closed":
            nodes.append(issue(dict(title="Repair search", body="Older")))
        repo["issues"] = dict(nodes=nodes, pageInfo=dict(hasNextPage=mode == "incomplete", endCursor=None))
    if mode == "switched":
        user["databaseId"] = 2
    result = dict(viewer=user, repository=repo.copy())
print(json.dumps(dict(data=result)))
