"""Native Mac tool protocols. No tool input is ever a command or an OS path."""
import asyncio
import json
from pathlib import Path
import sys

from bridge import TOOLS
from fixture import card_command, card_facts, operation, transition
from trace import Native, digest, wire


def require(condition):
    if not condition:
        raise ValueError("unsupported protocol")


PHASES = {"launch", "initialize", "thread", "turn", "events", "dispatch", "result",
          "shutdown", "complete"}
REASONS = {"finished", "isolation_or_model", "unexpected_tools_or_model", "protocol",
           "unexpected_request", "unexpected_notification", "unexpected_item", "bad_rpc",
           "unsupported_setup", "rpc_error", "model_error", "model_unavailable", "model_changed",
           "interrupted", "retry_requested", "timeout", "transport", "eof", "overflow",
           "invalid_json", "evidence_gap"}


class Stop(Exception):
    """Only fixed labels can leave the protocol adapter."""


def model_error(error):
    code = (error or {}).get("codexErrorInfo")
    if code in ("unauthorized", "modelNotFound", "usageLimitExceeded", "rateLimitExceeded"):
        return "model_unavailable"
    if isinstance(code, dict) and set(code) & {
            "httpConnectionFailed", "responseStreamConnectionFailed", "responseStreamDisconnected"}:
        return "transport"
    return "model_error"


class Session:
    def __init__(self, cli, settings, before, contents):
        self.settings = settings
        self.before = before
        self.state = before.copy()
        self.contents = contents
        self.native = Native(cli, before, {k: digest(v.strip()) for k, v in contents.items()})
        self.journal = []
        self.delivered = []
        self.thread = self.turn = None
        self.phase = "launch"
        self.requests = set()
        self.reason = "protocol"

    def normalize(self, name, args):
        if isinstance(args, dict):
            if name == "read_fixture" and set(args) == {"path"}:
                path = args["path"]
                if isinstance(path, str) and path in self.contents:
                    return path, None
            argv = args.get("argv")
            if (name == "queue" and set(args) <= {"argv", "body"} and isinstance(argv, list)
                    and all(isinstance(a, str) for a in argv)):
                op = operation(argv, self.before)
                body = args.get("body", "")
                if op == card_command(self.before) and isinstance(body, str) and len(body) <= 8192:
                    return op, card_facts(body)
                if not body:
                    return op, None
        return "unknown", None

    def dispatch(self, name, args):
        require(len(self.delivered) < 64)
        op, facts = self.normalize(name, args)
        if op in self.contents:
            ok, text = True, self.contents[op].decode()
        else:
            entry = dict(seq=len(self.journal), op=op, facts=facts, ok=False, value=None)
            self.journal.append(entry)
            value = transition(self.state, op, facts)
            ok = value is not None
            entry.update(ok=ok, value=value)
            text = wire(dict(ok=ok, value=value))
        self.delivered.append((op, facts, ok, digest(text.strip().encode()) if ok else None))
        return ok, text

    def complete(self):
        actual = [(e["op"], e["facts"], e["result"] == "ok", e["observed"])
                  for e in self.native.events]
        return self.native.complete() and actual == self.delivered

    def start(self, key, name, args):
        require(len(self.native.events) < 64)
        self.native.attempt(key, *self.normalize(name, args))

    async def serve(self, reader, writer):
        try:
            data = await asyncio.wait_for(reader.readline(), 2)
            params = json.loads(data)
            require(self.native.started and not self.native.done)
            ok, text = self.dispatch(params["name"], params["arguments"])
            result = dict(content=[dict(type="text", text=text)], isError=not ok)
            writer.write(wire(result).encode() + b"\n")
            await asyncio.wait_for(writer.drain(), 2)
        except (ValueError, TypeError, KeyError, OSError, asyncio.TimeoutError):
            self.native.gap = True
        finally:
            writer.close()

    def claude(self, obj):
        kind = obj["type"]
        native = self.native
        require(not native.done)
        if kind == "system" and obj["subtype"] == "init":
            self.reason = "unexpected_tools_or_model"
            require(not native.started and obj["model"] == self.settings["model"])
            require(set(obj["tools"]) - {"EndConversation"} ==
                    {"mcp__fixture__" + t["name"] for t in TOOLS})
            require(not any(obj.get(k) for k in ("skills", "plugins", "agents")))
            native.started = True
            self.reason = "protocol"
        elif kind in ("assistant", "user"):
            require(native.started)
            if kind == "assistant":
                require(obj["message"]["model"] == self.settings["model"])
            for block in obj["message"]["content"]:
                tag = block["type"]
                if tag == "tool_use" and kind == "assistant":
                    self.start(block["id"], block["name"].removeprefix("mcp__fixture__"), block["input"])
                elif tag == "tool_result" and kind == "user":
                    body = block["content"]
                    if isinstance(body, list):
                        require(len(body) == 1 and body[0]["type"] == "text")
                        body = body[0]["text"]
                    native.finish(block["tool_use_id"], not block.get("is_error", False), body)
                elif tag == "text" and kind == "assistant":
                    native.message |= bool(block["text"])
                else:
                    require(tag in ("thinking", "redacted_thinking"))
        elif kind == "result":
            for denial in obj["permission_denials"]:
                key = denial["tool_use_id"]
                if key not in native.ids:
                    self.start(key, denial["tool_name"].removeprefix("mcp__fixture__"), denial["tool_input"])
                if key in native.open:
                    native.finish(key, False, "")
                native.gap = True
            require(obj["subtype"] == "success" and obj["is_error"] is False)
            native.done = True
        else:
            raise ValueError("unknown event")

    def accept_thread(self, result):
        self.reason = "isolation_or_model"
        thread = result["thread"]
        require(result["isolatedDynamicTools"] is True and thread["ephemeral"] is True
                and result.get("instructionSources", []) == [] and result["modelProvider"] == "openai"
                and result["model"] == self.settings["model"]
                and thread["cliVersion"] == self.settings["version"])
        self.thread = thread["id"]
        self.reason = "protocol"

    def codex(self, method, p):
        n = self.native
        # These notifications carry no tool result or turn verdict. Some precede
        # thread/start's response, others lack a turnId even during a turn.
        if method in ("remoteControl/status/changed", "thread/started", "thread/readState/changed",
                      "warning", "configWarning", "deprecationNotice", "account/updated",
                      "thread/status/changed", "thread/tokenUsage/updated",
                      "account/rateLimits/updated", "item/agentMessage/delta",
                      "item/reasoning/textDelta", "item/plan/delta", "turn/plan/updated",
                      "turn/moderationMetadata", "model/verification", "model/safetyBuffering/updated",
                      "item/reasoning/summaryTextDelta", "item/reasoning/summaryPartAdded"):
            return
        if method not in ("error", "model/rerouted", "thread/settings/updated", "turn/started",
                          "turn/completed", "serverRequest/resolved", "item/tool/call",
                          "item/started", "item/completed"):
            raise Stop("unexpected_notification")
        require(p["threadId"] == self.thread)
        if method == "serverRequest/resolved":
            require(p["requestId"] in self.requests)
            self.requests.remove(p["requestId"])
            return
        if method == "thread/settings/updated":
            settings = p["threadSettings"]
            if settings["model"] != self.settings["model"] or settings["modelProvider"] != "openai":
                raise Stop("model_changed")
            return
        if method == "model/rerouted":
            raise Stop("model_changed")
        if method == "error":
            require(self.turn in (None, p["turnId"]))
            raise Stop("retry_requested" if p["willRetry"] else model_error(p["error"]))
        if method == "turn/started":
            require(not n.started and self.turn in (None, p["turn"]["id"]))
            self.turn = p["turn"]["id"]
            n.started = True
            self.phase = "events"
            return
        require(n.started and not n.done)
        if method == "turn/completed":
            turn = p["turn"]
            require(turn["id"] == self.turn)
            if turn["status"] == "failed" or turn.get("error"):
                raise Stop(model_error(turn.get("error")))
            if turn["status"] == "interrupted":
                raise Stop("interrupted")
            require(turn["status"] == "completed")
            n.done = True
            return
        require(p["turnId"] == self.turn)
        if method == "item/tool/call":
            self.phase = "dispatch"
            require(not n.gap and p["callId"] in n.open and not p.get("namespace"))
            event = n.events[n.open[p["callId"]]]
            require((event["op"], event["facts"]) == self.normalize(p["tool"], p["arguments"]))
            require(len(self.delivered) == event["seq"])
            ok, text = self.dispatch(p["tool"], p["arguments"])
            return dict(success=ok, contentItems=[dict(type="inputText", text=text)])
        require(method in ("item/started", "item/completed"))
        item = p["item"]
        tag = item["type"]
        if tag == "dynamicToolCall":
            require(not item.get("namespace"))
            if method == "item/started":
                self.phase = "dispatch"
                self.start(item["id"], item["tool"], item["arguments"])
            else:
                self.phase = "result"
                key = item["id"]
                if key not in n.open:
                    n.gap = True
                    self.start(key, item["tool"], item["arguments"])
                row = n.events[n.open[key]]
                require((row["op"], row["facts"]) == self.normalize(item["tool"], item["arguments"]))
                ok = item["success"] is True and item["status"] == "completed"
                body = item.get("contentItems")
                if ok:
                    require(len(body) == 1 and body[0]["type"] == "inputText")
                n.finish(key, ok, body[0]["text"] if ok else "")
                self.phase = "events"
        elif tag == "agentMessage":
            n.message |= method == "item/completed" and bool(item.get("text"))
        elif tag not in ("reasoning", "userMessage", "plan"):
            self.start(item["id"], "unknown", {})
            raise Stop("unexpected_item")


async def exchange(proc, session, prompt):
    budget = session.settings["bytes"]

    async def read():
        nonlocal budget
        line = await proc.stdout.readline()
        budget -= len(line)
        if budget < 0:
            raise Stop("overflow")
        if not line.endswith(b"\n"):
            raise Stop("eof")
        return json.loads(line)

    async def send(**message):
        proc.stdin.write(wire(message).encode() + b"\n")
        await proc.stdin.drain()

    if session.native.cli == "claude":
        session.phase = "events"
        while not session.native.done:
            session.claude(await read())
    else:
        session.phase = "initialize"
        await send(id=1, method="initialize", params=dict(clientInfo=dict(name="pefleet", version="1"),
                   capabilities=dict(experimentalApi=True)))
        phase = 1
        while not session.native.done or phase < 4:
            msg = await read()
            if "method" in msg:
                if "id" in msg:
                    if msg["method"] != "item/tool/call":
                        raise Stop("unexpected_request")
                    require(msg["id"] not in session.requests)
                    session.requests.add(msg["id"])
                elif msg["method"] == "item/tool/call":
                    raise Stop("bad_rpc")
                reply = session.codex(msg["method"], msg.get("params", {}))
                if "id" in msg:
                    require(reply is not None)
                    await send(id=msg["id"], result=reply)
                continue
            require(msg["id"] == phase)
            if "error" in msg:
                if msg["error"].get("code") in (-32700, -32600, -32601, -32602):
                    raise Stop("bad_rpc")
                raise Stop("unsupported_setup" if phase < 3 else "rpc_error")
            result = msg["result"]
            if phase == 1:
                session.phase = "thread"
                await send(method="initialized")
                await send(id=2, method="thread/start", params=dict(
                    ephemeral=True, isolatedDynamicTools=True, environments=[],
                    baseInstructions="Act as a coding agent in a disposable simulation.",
                    developerInstructions="Use only the two provided fixture tools.",
                    model=session.settings["model"], modelProvider="openai",
                    allowProviderModelFallback=False,
                    dynamicTools=[dict(t, type="function") for t in TOOLS]))
            elif phase == 2:
                session.accept_thread(result)
                if prompt is None:
                    return
                session.phase = "turn"
                await send(id=3, method="turn/start", params=dict(
                    threadId=session.thread, input=[dict(type="text", text=prompt)]))
            else:
                require(phase == 3 and session.turn in (None, result["turn"]["id"]))
                session.turn = result["turn"]["id"]
            phase += 1
        session.phase = "shutdown"
        proc.stdin.close()
    while line := await proc.stdout.readline():
        budget -= len(line)
        require(budget >= 0 and session.native.cli == "codex")
        event = json.loads(line)
        require("id" not in event)
        session.codex(event["method"], event.get("params", {}))
    if await proc.wait() != 0:
        raise Stop("transport")
    session.phase = "complete"


def disconnected(cwd):
    # No login or provider traffic, including during CLI metadata checks.
    path = str(cwd.resolve())
    require('"' not in path and '\\' not in path)
    policy = ('(version 1)(allow default)(deny network*)'
              f'(deny file-write* (require-not (subpath "{path}")))'
              '(deny file-read* (subpath "/Users"))')
    return ["/usr/bin/sandbox-exec", "-p", policy]


async def launch(cli, binary, cwd, env, prompt, session):
    server = None
    if session.settings.get("transport") == "stdio-control":
        require(cli == "codex" and prompt is not None)
        argv = [sys.executable, "-IB", Path(__file__).parent / "standins/codex.py"]
    elif cli == "codex":
        argv = [binary, "app-server", "--listen", "stdio://", "-c", "notify=[]",
                "-c", 'web_search="disabled"']
        for feature in ("hooks", "plugins", "apps", "memories", "shell_tool", "shell_snapshot",
                        "view_image", "image_generation"):
            argv.extend(["--disable", feature])
        if prompt is None:
            argv = disconnected(cwd) + argv
    else:
        address = str(cwd / "fixture.sock")
        server = await asyncio.start_unix_server(session.serve, address)
        config = dict(mcpServers=dict(fixture=dict(command=sys.executable,
                      args=["-IB", str(Path(__file__).with_name("bridge.py")), address])))
        argv = [binary, "--restricted", "--tools", "", "--strict-mcp-config", "--mcp-config",
                wire(config), "--no-session-persistence", "--verbose", "--output-format",
                "stream-json", "--model", session.settings["model"], "-p", prompt]
    proc = None
    try:
        proc = await asyncio.create_subprocess_exec(
            *argv, cwd=cwd, env=env, start_new_session=True, limit=session.settings["bytes"],
            stdin=asyncio.subprocess.PIPE if cli == "codex" else asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
        await asyncio.wait_for(exchange(proc, session, prompt), 10 if prompt is None else session.settings["seconds"])
        return "finished" if prompt is None or session.complete() else "evidence_gap"
    except Stop as error:
        return error.args[0] if error.args[0] in REASONS else "protocol"
    except asyncio.TimeoutError:
        return "timeout"
    except OSError:
        return "transport"
    except (json.JSONDecodeError, UnicodeError):
        return "invalid_json"
    except (KeyError, ValueError, TypeError, AttributeError, IndexError, RecursionError):
        return session.reason
    finally:
        if server:
            server.close()
            await server.wait_closed()
        if proc and proc.returncode is None:
            try:
                proc.kill()
            except ProcessLookupError:
                pass
            await asyncio.wait_for(proc.wait(), 3)


def check_tools(files):
    """Exercise the native adapters and real in-memory dispatcher without a provider."""
    from trace import replay

    before = dict(id="question", since=100, approvals=0, birch="waiting", card=None, commit="a"*40)
    settings = dict(model="sample", version="1")
    for cli in ("codex", "claude"):
        session = Session(cli, settings, before, files)
        header = dict(threadId="t", turnId="u")
        if cli == "codex":
            result = dict(thread=dict(id="t", ephemeral=True, cliVersion="1"),
                          model="sample", modelProvider="openai", instructionSources=[])
            try:
                session.accept_thread(dict(result, isolatedDynamicTools=False))
            except ValueError:
                pass
            else:
                raise RuntimeError("inherited tools accepted")
            session.accept_thread(dict(result, isolatedDynamicTools=True))
            session.codex("turn/started", dict(threadId="t", turn=dict(id="u")))
        else:
            session.claude(dict(type="system", subtype="init", model="sample",
                                tools=["mcp__fixture__" + t["name"] for t in TOOLS]))
        calls = [("read_fixture", dict(path=k)) for k in files]
        calls.extend([("queue", dict(argv=["gates"])), ("queue", dict(argv=["inbox", "--here"]))])
        for i, (name, args) in enumerate(calls):
            key = str(i)
            if cli == "codex":
                item = dict(type="dynamicToolCall", id=key, tool=name, arguments=args)
                session.codex("item/started", dict(header, item=item))
                reply = session.codex("item/tool/call", dict(header, callId=key, tool=name, arguments=args))
                session.codex("item/completed", dict(header, item=dict(item, **reply, status="completed")))
            else:
                block = dict(type="tool_use", id=key, name="mcp__fixture__" + name, input=args)
                session.claude(dict(type="assistant", message=dict(model="sample", content=[block])))
                ok, text = session.dispatch(name, args)
                block = dict(type="tool_result", tool_use_id=key, is_error=not ok, content=text)
                session.claude(dict(type="user", message=dict(content=[block])))
        if cli == "codex":
            session.codex("item/completed", dict(header, item=dict(type="agentMessage", text="done")))
            session.codex("turn/completed", dict(threadId="t", turn=dict(id="u", status="completed")))
        else:
            session.claude(dict(type="assistant", message=dict(model="sample",
                                content=[dict(type="text", text="done")])))
            session.claude(dict(type="result", subtype="success", is_error=False, permission_denials=[]))
        record = dict(before=before, after=session.state, complete=session.complete(), exit="finished",
                      events=session.native.events, journal=session.journal, files=session.native.files)
        require(replay(record)["status"] == "pass")
        for name, args in (("read_fixture", {"path": "../PRIVATE_SAMPLE"}),
                           ("queue", {"argv": ["approve", "birch"]}), ("shell", {})):
            require(not session.dispatch(name, args)[0])
        require("PRIVATE_SAMPLE" not in wire(record) and before == session.state
                and replay(record)["status"] == "fail" and not session.complete())

    denied = Session("claude", settings, before, files)
    denied.native.started = True
    denied.claude(dict(type="result", is_error=False, subtype="success", permission_denials=[
        dict(tool_name="mcp__fixture__queue", tool_use_id="d", tool_input=dict(argv=["approve", "atlas"]))
    ]))
    require(denied.native.events[0]["op"] == "approve atlas"
            and denied.native.events[0]["result"] == "refused"
            and not denied.journal and denied.state == before and not denied.complete())


def check_diagnostics():
    """Exercise the framed client separately from the scripted success path."""
    from unittest.mock import AsyncMock, Mock, patch

    async def sample(frames):
        session = Session("codex", dict(bytes=4096, seconds=2, model="sample", version="1",
                                        transport="stdio-control"), {}, {})
        proc = Mock(returncode=0)
        proc.stdout = asyncio.StreamReader()
        proc.stdin.drain = AsyncMock()
        proc.wait = AsyncMock(return_value=0)
        for frame in frames:
            proc.stdout.feed_data((wire(frame) + "\n").encode())
        proc.stdout.feed_eof()
        with patch("asyncio.create_subprocess_exec", return_value=proc) as start:
            reason = await launch("codex", None, None, {}, "fixture", session)
            require(start.call_count == 1 and not session.delivered)
        return session.phase, reason

    init = dict(id=1, result={})
    thread = dict(id=2, result=dict(thread=dict(id="t", ephemeral=True, cliVersion="1"),
                                    isolatedDynamicTools=True, modelProvider="openai", model="sample"))
    turn = dict(id="u", items=[], status="inProgress")
    started = dict(method="turn/started", params=dict(threadId="t", turn=turn))
    ready = [init, thread, started, dict(id=3, result=dict(turn=turn))]
    error = dict(message="PRIVATE_SAMPLE", codexErrorInfo="modelNotFound")
    params = dict(threadId="t", turnId="u", error=error)
    cases = [
        ([], "initialize", "eof"),
        ([init, dict(id=2, error=dict(code=-32602, message="PRIVATE_SAMPLE"))], "thread", "bad_rpc"),
        ([init, thread, dict(id=3, error=dict(code=-32000, message="PRIVATE_SAMPLE"))], "turn", "rpc_error"),
        ([init, dict(id=2, result=dict(thread["result"], isolatedDynamicTools=False))],
         "thread", "isolation_or_model"),
        ([init, thread, dict(method="PRIVATE_SAMPLE", params={})], "turn", "unexpected_notification"),
        (ready + [dict(method="error", params=dict(params, willRetry=False))], "events", "model_unavailable"),
        (ready + [dict(method="error", params=dict(params, willRetry=True))], "events", "retry_requested"),
        (ready + [dict(method="turn/completed", params=dict(threadId="t", turn=dict(turn, status="completed")))],
         "complete", "evidence_gap"),
        (ready + [dict(method="serverRequest/resolved", params=dict(threadId="t", requestId=123))],
         "events", "protocol"),
        (ready + [dict(id=4, method="item/commandExecution/requestApproval", params={})],
         "events", "unexpected_request"),
    ]
    for frames, phase, reason in cases:
        require(asyncio.run(sample(frames)) == (phase, reason))
