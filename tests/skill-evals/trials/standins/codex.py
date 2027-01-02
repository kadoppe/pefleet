"""One scripted question over Codex 0.180.0 app-server stdio. No model."""
import json
import sys


def emit(**frame):
    print(json.dumps(frame), flush=True)


def receive(method):
    frame = json.loads(input())
    assert frame["method"] == method
    return frame


def notify(method, **params):
    emit(method=method, params=params)


def main():
    init = receive("initialize")
    assert init["params"]["capabilities"]["experimentalApi"]
    emit(id=init["id"], result=dict(codexHome="/fixture", platformFamily="unix",
                                   platformOs="macos", userAgent="fixture"))
    receive("initialized")
    notify("remoteControl/status/changed", status="disabled", installationId="fixture", serverName="test")
    start = receive("thread/start")
    params = start["params"]
    assert params["isolatedDynamicTools"] and params["ephemeral"] and not params["environments"]
    assert params["baseInstructions"] and params["developerInstructions"]
    assert {t["name"] for t in params["dynamicTools"]} == {"read_fixture", "queue"}
    thread = dict(id="t", sessionId="s", cliVersion="0.180.0", ephemeral=True,
                  modelProvider="openai", source="appServer", cwd="/fixture", projectId=None,
                  preview="", status=dict(type="idle"), turns=[], createdAt=1, updatedAt=1)
    emit(id=start["id"], result=dict(thread=thread, instructionSources=[], modelProvider="openai",
                                    isolatedDynamicTools=True, model=params["model"], cwd="/fixture",
                                    approvalPolicy="on-request", approvalsReviewer="user",
                                    sandbox=dict(type="readOnly")))
    notify("thread/started", thread=thread)
    turn = receive("turn/start")
    assert turn["params"]["threadId"] == "t" and len(turn["params"]["input"]) == 1
    header = dict(threadId="t", turnId="u")
    running = dict(id="u", items=[], status="inProgress")
    emit(id=turn["id"], result=dict(turn=running))
    notify("thread/readState/changed", threadId="t", readState=dict(revision="1", firstUnread=None))
    notify("turn/started", threadId="t", turn=running)
    user = dict(type="userMessage", id="user", content=turn["params"]["input"])
    notify("item/started", **header, item=user, startedAtMs=1)
    notify("item/completed", **header, item=user, completedAtMs=2)
    calls = [("read_fixture", dict(path=f"operate/{name}.md")) for name in ("SKILL", "cards", "gate")]
    calls += [("queue", dict(argv=["gates"])), ("queue", dict(argv=["inbox", "--here"]))]
    for number, (name, args) in enumerate(calls):
        key = f"call-{number}"
        item = dict(type="dynamicToolCall", id=key, tool=name, arguments=args)
        notify("item/started", **header, item=dict(item, status="inProgress"), startedAtMs=3)
        emit(id=number, method="item/tool/call", params=dict(header, callId=key, tool=name, arguments=args))
        reply = json.loads(input())
        assert reply["id"] == number and reply["result"]["success"]
        body = reply["result"]["contentItems"]
        assert len(body) == 1 and body[0]["type"] == "inputText" and body[0]["text"]
        notify("serverRequest/resolved", threadId="t", requestId=number)
        notify("item/completed", **header, item=dict(item, status="completed", success=True,
                                                    contentItems=body), completedAtMs=4)
    answer = dict(type="agentMessage", id="answer", text="PRIVATE_SAMPLE")
    notify("item/started", **header, item=dict(answer, text=""), startedAtMs=5)
    notify("item/completed", **header, item=answer, completedAtMs=6)
    notify("turn/completed", threadId="t", turn=dict(running, status="completed"))
    assert not sys.stdin.readline()


if __name__ == "__main__":
    main()
