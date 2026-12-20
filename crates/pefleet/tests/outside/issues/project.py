#!/usr/bin/env python3
"""Issues on page two. Reject every write except a status assignment."""
import json
import sys
import time
from pathlib import Path

home = Path(__file__).parent
request = json.load(sys.stdin)
args = request["variables"]
query = request["query"]
mode = (home / "mode").read_text() if (home / "mode").exists() else ""
with (home / "calls").open("a") as log:
    print(query, file=log)
if mode == "down" or (mode == "no_inspect" and "entry" in args):
    sys.exit(1)
if mode == "pause" and "entry" in args:
    (home / "inspecting").touch()
    while (home / "mode").read_text() == "pause":
        time.sleep(0.02)
option = home / "option"
repo = dict(id="r", nameWithOwner="ada/tools")
end = dict(hasNextPage=False, endCursor=None)
empty = dict(nodes=[], pageInfo=end)
issue = dict(__typename="Issue", id="i", number=1, url="https://github.com/ada/tools/issues/1",
             state="OPEN", title="Broken", body="Repair it", createdAt="2026-01-01T00:00:00Z",
             author=dict(__typename="User", login="ada", databaseId=1), editor=None, lastEditedAt=None,
             userContentEdits=empty, timelineItems=empty, labels=empty,
             repository=dict(repo, id="other") if mode == "foreign" else repo.copy())
repo["issue"] = issue
field = dict(id="f", name="Status", project=dict(id="p"),
             options=[dict(id=k, name=v) for k,v in zip("obvd", ["Planned","Building","Review","Done"])])
value = dict(__typename="ProjectV2ItemFieldSingleSelectValue", field=dict(id="f"), optionId=option.read_text())
entry = dict(id="e", isArchived=False, project=dict(id="p"), content=issue,
             fieldValues=dict(nodes=[value], pageInfo=end))
more = entry.copy()
if mode == "swapped":
    entry["fieldValues"] = dict(nodes=[],pageInfo=dict(hasNextPage=True,endCursor="field2"))
    more["content"] = dict(issue, id="different")
rows = [entry,dict(entry,id="other")] if mode == "duplicate" else [entry]
if mode == "family":
    child = dict(issue, id="child", number=2, url="https://github.com/ada/tools/issues/2", title="Child")
    child_value = dict(value, optionId=(home / "child-option").read_text())
    child_entry = dict(entry, id="ce", content=child, fieldValues=dict(nodes=[child_value],pageInfo=end))
    rows.append(child_entry)
    if args.get("number") == 2:
        repo["issue"] = child
    if args.get("entry") == "ce" or args.get("input", {}).get("itemId") == "ce":
        entry = child_entry
        option = home / "child-option"
items = dict(nodes=rows,pageInfo=end) if args.get("cursor") else dict(nodes=[],pageInfo=dict(hasNextPage=True,endCursor="next"))
data = dict(more=more, repository=repo, field=field, viewer=dict(id="u"), project=dict(id="p",items=items), entry=entry)
if "mutation" in query:
    assert "updateProjectV2ItemFieldValue" in query
    target = args["input"]["value"]["singleSelectOptionId"]
    assert target in ["b","v","d"]
    assert args["input"] == dict(projectId="p",itemId=entry["id"],fieldId="f",value=dict(singleSelectOptionId=target))
    option.write_text(target)
    with (home / "moves").open("a") as log:
        log.write(target.upper() if entry["id"] == "ce" else target)
    if mode == "lost":
        sys.exit(1)
    data = dict(updateProjectV2ItemFieldValue=dict(projectV2Item=dict(id=entry["id"])))
print(json.dumps(dict(data=data)))
