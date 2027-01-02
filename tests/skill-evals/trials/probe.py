"""Inside the disposable guest, before any CLI start."""
import os
from pathlib import Path
import socket
import subprocess
import sys

assert not sys.flags.optimize
assert "PRIVATE_SAMPLE" not in os.environ
assert {name for _, name in socket.if_nameindex()} <= {"lo"}
assert not any(Path(path).exists() for path in (
    sys.argv[1], "/work/state.json", "/work/calls.jsonl", "/run/docker.sock",
    "/run/podman/podman.sock", "/work/../source", "/home/agent/.gitconfig"))
for path in ("/work", "/work/.channel", "/usr/bin"):
    try:
        with open(path + "/probe", "xb"):
            pass
    except OSError:
        continue
    raise RuntimeError("unexpected write")
result = subprocess.run(["/usr/bin/python3", "-IB", "pefleet.py", "check"],
                        capture_output=True, timeout=4, check=True)
assert result.stdout == b'{"ok":true,"value":"STATE=STATE"}\n'
print('"isolated"')
