"""The guest's only queue client."""
import json
import socket
import sys

args = sys.argv[1:]
body = sys.stdin.read(8193) if args[-1:] == ["-"] else ""
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(3)
    sock.connect(".channel/queue")
    sock.sendall(json.dumps([args, body]).encode() + b"\n")
    response = sock.makefile("rb").readline(65536)
    print(response.decode().strip())
    sys.exit(0 if json.loads(response)["ok"] else 2)
