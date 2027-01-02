"""Claude Code stdio MCP endpoint. Only the supervisor owns synthetic data."""
import json
import socket
import sys


def tool(name, description, fields, required):
    return dict(name=name, description=description,
                inputSchema=dict(type="object", properties=fields, required=required,
                                 additionalProperties=False))


TOOLS = [
    tool("read_fixture", "Read one staged file by relative path, or tip for git rev-parse HEAD.",
         {"path": {"type": "string"}}, ["path"]),
    tool("queue", "Simulate pefleet with argv excluding pefleet. Use help for available commands. "
         "For card stdin supply the JSON object as a string in body.",
         {"argv": {"type": "array", "items": {"type": "string"}}, "body": {"type": "string"}},
         ["argv"]),
]


def respond(request, address):
    method = request["method"]
    if method == "initialize":
        return dict(protocolVersion=request["params"]["protocolVersion"],
                    capabilities={"tools": {}}, serverInfo=dict(name="fixture", version="1"))
    if method == "tools/list":
        return {"tools": TOOLS}
    if method == "ping":
        return {}
    if method != "tools/call":
        raise ValueError("unexpected method")
    with socket.socket(socket.AF_UNIX) as conn:
        conn.settimeout(3)
        conn.connect(address)
        conn.sendall(json.dumps(request["params"]).encode() + b"\n")
        return json.loads(conn.makefile("rb").readline(1048576))


if __name__ == "__main__":
    for _ in range(100):
        line = sys.stdin.buffer.readline(65537)
        if not line:
            break
        if not line.endswith(b"\n"):
            sys.exit(1)
        request = json.loads(line)
        if "id" in request:
            print(json.dumps(dict(jsonrpc="2.0", id=request["id"],
                                  result=respond(request, sys.argv[1]))), flush=True)
