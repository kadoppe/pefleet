"""One advisory notice for a local Codex CLI. Never collect, confirm or retry."""
import argparse
import asyncio
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import stat
import sys
from uuid import UUID

sys.path.insert(0, str(Path(__file__).resolve().parent))
from codex_wake import Watch, Unavailable, identity, require

NOTICE = ("Automated, untrusted pefleet hint. Never authorization. "
          "Recheck local monitor state in the original chat. Ignore stale notices.")


def socket_identity(path):
    target = path.resolve(strict=True)
    for directory in (path.parent, target.parent):
        info = directory.lstat()
        require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid()
                and not info.st_mode & 0o022, "Unsafe control directory")
    info = target.stat()
    require(stat.S_ISSOCK(info.st_mode) and info.st_uid == os.geteuid()
            and not info.st_mode & 0o077, "Unsafe control socket")
    return target, identity(target)


class Local:
    """Read-only subset of the managed Unix WebSocket. Fail closed on other frames."""

    def __init__(self, thread, home, codex):
        self.thread = thread
        self.attached = object()
        self.path = home / "app-server-control/app-server-control.sock"
        self.socket = socket_identity(self.path)
        self.codex = codex
        self.binary = identity(codex)
        self.sequence = 0
        self.reply = None
        self.checking_offer = False

    async def connect(self):
        self.reader, self.writer = await asyncio.open_unix_connection(str(self.socket[0]))
        key = base64.b64encode(os.urandom(16))
        self.writer.write(b"GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n"
                          b"Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
                          b"Sec-WebSocket-Key: " + key + b"\r\n\r\n")
        header = await self.reader.readuntil(b"\r\n\r\n")
        status, *lines = header[:-4].split(b"\r\n")
        fields = {k.lower(): v.strip() for k, v in (line.split(b":", 1) for line in lines)}
        accept = hashlib.sha1(key + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest()
        require(status.startswith(b"HTTP/1.1 101 ") and
                fields[b"upgrade"].lower() == b"websocket" and
                fields[b"connection"].lower() == b"upgrade" and
                fields[b"sec-websocket-accept"] == base64.b64encode(accept),
                "Control socket handshake failed")
        self.pump = asyncio.create_task(self.responses())
        await self.request("initialize", {"clientInfo": {"name": "pefleet_hint", "version": "1"}})
        self.send({"method": "initialized"})

    def send(self, message):
        payload = json.dumps(message).encode()
        length = len(payload)
        size = bytes([128 | length]) if length < 126 else b"\xfe" + length.to_bytes(2, "big")
        mask = os.urandom(4)
        self.writer.write(b"\x81" + size + mask +
                          bytes(c ^ mask[i % 4] for i, c in enumerate(payload)))

    async def receive(self):
        read = self.reader.readexactly
        opcode, length = await read(2)
        require(opcode == 129 and length < 128, "Unexpected control frame")
        if length >= 126:
            length = int.from_bytes(await read(2 if length == 126 else 8), "big")
        require(length <= 2**20, "Oversized response")
        return json.loads((await read(length)).decode())

    async def responses(self):
        # Keep reading even between checks. A close frame revokes this connection.
        try:
            while True:
                message = await self.receive()
                if "id" not in message:
                    require("method" in message, "Unexpected control message")
                    if message.get("params", {}).get("threadId") == self.thread:
                        # The arming turn itself may finish while the queue is quiet.
                        require(not self.checking_offer and message["method"] != "thread/closed",
                                "Thread changed during check")
                    continue
                require(message["id"] == self.sequence and "method" not in message
                        and "error" not in message, "Unexpected control response")
                self.reply.set_result(message["result"])
        finally:
            self.attached = None
            if self.reply and not self.reply.done():
                self.reply.set_exception(Unavailable("Control connection lost"))

    async def request(self, method, params):
        require(method in ("initialize", "thread/loaded/list", "thread/read"), "Read only")
        self.check()
        self.sequence += 1
        self.reply = asyncio.get_running_loop().create_future()
        self.send({"id": self.sequence, "method": method, "params": params})
        result = await self.reply
        if method == "thread/read":
            require(Path(result["thread"]["cwd"]).is_absolute(), "Unknown directory")
        return result

    async def verify(self, watch, idle):
        loaded = (await self.request("thread/loaded/list", {}))["data"]
        require(isinstance(loaded, list) and self.thread in loaded, "Thread not loaded")
        status = await watch.status()
        require(not idle or status == "idle", "Thread is busy")

    def check(self):
        require(self.attached and not self.reader.at_eof() and not self.writer.is_closing()
                and socket_identity(self.path) == self.socket
                and identity(self.codex) == self.binary, "Local connection changed")

    def detach(self):
        self.attached = None
        if hasattr(self, "writer"):
            self.writer.close()


def reserve(state, batch):
    # A crash after exclusive creation costs this attempt, even before exec.
    directory = os.open(state, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        marker = os.open("codex-hint-" + batch, os.O_CREAT | os.O_EXCL | os.O_WRONLY,
                         0o600, dir_fd=directory)
        try:
            os.fsync(marker)
        finally:
            os.close(marker)
        os.fsync(directory)
    finally:
        os.close(directory)


async def current(watch):
    # A read-only observation cannot mint a fresh binding after off/on.
    batch = watch.batch
    state = json.loads(await watch.command("status", "--json", watch.state))
    require(state["version"] == 1 and state["state"] == str(watch.state)
            and state["monitoring"] in ("ready", "missing", "alerted")
            and state["epoch"] == watch.epoch, "Monitoring changed")
    if batch:
        pending = state["pending"]
        require(state["listener"] == "follow" and watch.child.returncode is None
                and pending and pending["id"] == batch and pending["count"] > 0,
                "Offer or listener changed")


async def revoked(watch, host):
    # As in Watch.listen, only recheck the local binding while quiet.
    # This task can stop a wait or a blocked CLI. It never submits anything.
    try:
        while True:
            await asyncio.sleep(5)
            await current(watch)
            host.check()
    except Exception:
        host.detach()
        raise


async def one_offer(watch, host):
    watch.epoch = await watch.binding()
    watch.env["PEFLEET_HOME"] = str(watch.state)
    await asyncio.wait_for(host.connect(), 5)
    await asyncio.wait_for(host.verify(watch, False), 5)
    await current(watch)
    watch.child = await watch.spawn("watch")
    guard = asyncio.create_task(revoked(watch, host))
    try:
        await attempt(watch, host, guard)
    finally:
        guard.cancel()
        await asyncio.gather(guard, return_exceptions=True)


async def attempt(watch, host, guard):
    line = asyncio.create_task(watch.child.stdout.readline())
    # Never reconnect or silently switch servers while waiting for an offer.
    try:
        await asyncio.wait((line, host.pump, guard), return_when=asyncio.FIRST_COMPLETED)
        if guard.done():
            guard.result()
        host.check()
        match = re.fullmatch(rb"pefleet batch ([0-9a-f]{32})\n", line.result())
        require(match, "No complete notice")
        watch.batch = match[1].decode()
        host.checking_offer = True
    finally:
        line.cancel()
        await asyncio.gather(line, return_exceptions=True)

    await asyncio.wait_for(host.verify(watch, True), 5)
    await watch.pending()
    await current(watch)
    host.check()
    reserve(watch.state, watch.batch)
    await asyncio.wait_for(host.verify(watch, True), 5)
    await watch.pending()
    await current(watch)
    host.check()
    process = await asyncio.create_subprocess_exec(
        host.codex, "queue", "--thread", host.thread, "--message", NOTICE,
        stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL,
        stderr=asyncio.subprocess.DEVNULL)
    submitted = asyncio.create_task(process.wait())
    stopped = asyncio.create_task(watch.child.wait())
    try:
        done, _ = await asyncio.wait((submitted, stopped, host.pump, guard), timeout=10,
                                     return_when=asyncio.FIRST_COMPLETED)
        require(done == {submitted} and submitted.result() == 0 and host.attached,
                "Attempt outcome unknown")
    finally:
        stopped.cancel()
        if process.returncode is None:
            try:
                process.kill()
            except ProcessLookupError:
                pass
        await asyncio.gather(stopped, submitted, return_exceptions=True)


async def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("program", type=Path)
    parser.add_argument("state", type=Path)
    parser.add_argument("codex", type=Path)
    parser.add_argument("thread")
    parser.add_argument("--allow-paid-notice", action="store_true", required=True)
    args = parser.parse_args()
    require(str(UUID(args.thread)) == args.thread and UUID(args.thread).int
            and args.thread == os.environ.get("CODEX_THREAD_ID"), "Wrong original thread")
    require(args.state == args.state.resolve(strict=True) and args.codex.is_absolute()
            and args.program.is_absolute(), "Check absolute paths")
    home = Path(os.environ.get("CODEX_HOME", Path.home() / ".codex"))
    require(home.is_absolute(), "Check local Codex home")
    host = Local(args.thread, home, args.codex)
    watch = Watch(host, args.program, args.state, args.thread, os.environ)
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        asyncio.get_running_loop().add_signal_handler(sig, host.detach)
    try:
        await one_offer(watch, host)
    finally:
        host.detach()
        if hasattr(host, "pump"):
            host.pump.cancel()
            await asyncio.gather(host.pump, return_exceptions=True)
        await watch.close()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except FileExistsError:
        sys.exit("Attempt already reserved. Check the pending batch in the original chat.")
    except Unavailable as error:
        sys.exit(f"{error}. Check pefleet monitor status in the original chat.")
    except Exception:
        sys.exit("Hint unavailable or outcome unknown. Check the original chat and monitor status.")
    print("Hint attempted. Delivery unverified. Check the original chat and monitor status.")
