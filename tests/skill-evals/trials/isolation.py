"""Read-only prerequisites. No provider commands or Docker contexts."""
import os
from pathlib import Path
import platform
import shutil
import socket
import sys

from collect import BWRAP, PROFILE


def host():
    tools = {name: shutil.which(name) is not None
             for name in ("orb", "orbctl", "docker", "qemu-system-aarch64")}
    return dict(platform=sys.platform, machine=platform.machine(), tools=tools,
                status="unsupported" if sys.platform != "linux" else "unchecked",
                reason="requires_linux" if sys.platform != "linux" else "requires_plan",
                execution="not_run")


def dedicated(mounts, interfaces):
    if set(interfaces) != {"lo"}:
        return False
    root = str(PROFILE / "root")
    found = 0
    for line in mounts.splitlines():
        fields, device = line.split(" - ", 1)
        path, flags = fields.split()[4:6]
        kind, source = device.split()[:2]
        if path.startswith(root + "/") or kind in ("9p", "virtiofs", "nfs", "nfs4", "cifs"):
            return False
        if path == root:
            if ("ro" not in flags.split(",") or fields.split()[3] != "/"
                    or kind != "squashfs" or source != "/dev/vdb"):
                return False
            found += 1
    return found == 1


def limits():
    # Require a direct cgroup v2 budget. Do not guess at inherited limits.
    entry = Path("/proc/self/cgroup").read_text().strip()
    if not entry.startswith("0::/") or "\n" in entry or ".." in entry:
        return False
    group = Path("/sys/fs/cgroup") / entry[4:]
    cpu, period = (group / "cpu.max").read_text().split()
    return (cpu.isdecimal() and 0 < int(cpu) <= 4 * int(period)
            and 0 < int((group / "memory.max").read_text()) <= 12 * 1024**3
            and 0 < int((group / "pids.max").read_text()) <= 256)


def blocker(cli):
    if sys.platform != "linux":
        return "requires_linux"
    if os.geteuid() == 0:
        return "requires_unprivileged_user"
    if not BWRAP.is_file():
        return "missing_bwrap"
    try:
        if not dedicated(Path("/proc/self/mountinfo").read_text(),
                         [name for _, name in socket.if_nameindex()]):
            return "network_or_mount"
        if not limits():
            return "resource_limits"
    except (OSError, ValueError, IndexError):
        return "unverified_isolation"
    if not (PROFILE / (cli + ".json")).is_file():
        return "missing_attestation"
    return None
