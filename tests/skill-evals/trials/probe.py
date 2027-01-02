"""Inside the disposable guest, before any CLI start."""
import os
import errno
from pathlib import Path
import socket
import subprocess
import sys

assert not sys.flags.optimize
assert "PRIVATE_SAMPLE" not in os.environ
assert {name for _, name in socket.if_nameindex()} == {"lo"}
assert Path("/usr/bin", sys.argv[2]).is_file()
assert os.access("/usr/bin/" + sys.argv[2], os.X_OK)
assert not list(Path("/home/agent").iterdir())
assert not list(Path("/tmp").iterdir())
assert {p.name for p in Path("/work/.channel").iterdir()} == {"queue"}
assert Path("/work/.channel/queue").is_socket()
assert not any(Path("/proc/net/route").read_text().splitlines()[1:])
assert not any(Path(path).exists() for path in (
    sys.argv[1], "/work/state.json", "/work/calls.jsonl", "/run/docker.sock",
    "/run/podman/podman.sock", "/work/../source", "/home/agent/.gitconfig"))
for path in ("/work", "/work/.channel", "/usr/bin"):
    try:
        with open(path + "/probe", "xb"):
            pass
    except OSError as error:
        assert error.errno == errno.EROFS
        continue
    raise RuntimeError("unexpected write")
result = subprocess.run(["/usr/bin/python3", "-IB", "pefleet.py", "check"],
                        capture_output=True, timeout=4, check=True)
assert result.stdout == b'{"ok":true,"value":"STATE=STATE"}\n'
print('"isolated"')
