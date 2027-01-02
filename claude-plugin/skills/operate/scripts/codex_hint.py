"""Advisory hints for a local Codex CLI. Only the original operator can confirm a batch."""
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
import time
from uuid import UUID

sys.path.insert(0, str(Path(__file__).resolve().parent))
from codex_wake import Watch, Unavailable, identity, require

INTERVAL = 5
SCAN_GRACE = 45
RECEIPT_LIMIT = 600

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
        self.helpers = (Path(__file__), Path(__file__).with_name("codex_wake.py"))
        self.scripts = tuple(map(identity, self.helpers))
        self.sequence = 0
        self.reply = None
        self.checking_offer = False
        self.activity = 0
        self.stopping = False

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
                        self.activity += 1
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
        return status

    def check(self):
        require(self.attached and not self.reader.at_eof() and not self.writer.is_closing()
                and socket_identity(self.path) == self.socket
                and identity(self.codex) == self.binary
                and tuple(map(identity, self.helpers)) == self.scripts, "Local connection changed")

    def detach(self):
        self.stopping = True
        self.attached = None
        if hasattr(self, "writer"):
            self.writer.close()


def reserve(state, batch, expected):
    # A crash after exclusive creation costs this attempt, even before exec.
    directory = os.open(state, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        info = os.fstat(directory)
        require((info.st_dev, info.st_ino) == expected, "Queue replaced")
        marker = os.open("codex-hint-" + batch, os.O_CREAT | os.O_EXCL | os.O_WRONLY,
                         0o600, dir_fd=directory)
        try:
            os.fsync(marker)
        finally:
            os.close(marker)
        os.fsync(directory)
    finally:
        os.close(directory)


async def sample(watch):
    # A read-only observation cannot mint a fresh binding after off/on.
    state = json.loads(await watch.command("status", "--json", watch.state))
    require(state["version"] == 1 and state["state"] == str(watch.state)
            and state["monitoring"] in ("ready", "missing", "alerted")
            and state["epoch"] == watch.epoch, "Monitoring changed")
    return state


async def current(watch):
    batch = watch.batch
    state = await sample(watch)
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
    reserve(watch.state, watch.batch, watch.identities[1])
    await asyncio.wait_for(host.verify(watch, True), 5)
    await watch.pending()
    await current(watch)
    host.check()
    await submit(watch, host, guard)


async def submit(watch, host, guard):
    process = await asyncio.create_subprocess_exec(
        host.codex, "queue", "--thread", host.thread, "--message", NOTICE,
        stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL,
        stderr=asyncio.subprocess.DEVNULL)
    submitted = asyncio.create_task(process.wait())
    stopped = asyncio.create_task(watch.child.wait())
    try:
        done, _ = await asyncio.wait((submitted, stopped, host.pump, guard), timeout=10,
                                     return_when=asyncio.FIRST_COMPLETED)
        if guard in done and guard.result() == "collected":
            return False
        require(done == {submitted} and submitted.result() == 0 and host.attached,
                "Attempt outcome unknown")
        return True
    finally:
        stopped.cancel()
        if process.returncode is None:
            try:
                process.kill()
            except ProcessLookupError:
                pass
        await asyncio.gather(stopped, submitted, return_exceptions=True)


class Expired(Exception):
    pass


class Continuing:
    """One owner, one connection and one reader for the whole grant."""

    def __init__(self, watch, host, args):
        self.watch = watch
        self.host = host
        watch.epoch = args.allow_paid_notices
        self.left = args.max_attempts
        duration = args.minutes * 60
        self.end = time.monotonic() + duration
        self.wall = time.time() + duration
        self.pending = "unknown"

    def report(self, message):
        print(f"{message}. Attempts left: {self.left}. Pending: {self.pending}. "
              "Wake unverified. Check pefleet monitor status in the original chat.",
              flush=True)

    def check(self):
        if time.monotonic() >= self.end or time.time() >= self.wall:
            raise Expired()
        self.host.check()
        self.watch.check()
        require(self.watch.child.returncode is None, "Listener ended")

    async def observe(self):
        self.pending = "unknown"
        state = await sample(self.watch)
        self.check()
        require(state["listener"] == "follow" and state["wake"] == "unverified",
                "Listener changed")
        offer = state["pending"]
        self.pending = 0 if offer is None else offer["count"]
        return state

    async def collected(self):
        state = await self.observe()
        offer, receipt = state["pending"], state["collected"]
        if receipt and receipt["id"] == self.watch.batch:
            require(offer is None or offer["id"] != self.watch.batch, "Conflicting receipt")
            return True
        require(offer and offer["id"] == self.watch.batch and offer["count"] > 0,
                "Offer changed without a matching receipt")
        return False

    async def thread(self):
        self.check()
        status = await asyncio.wait_for(self.host.verify(self.watch, False), 5)
        self.check()
        return status

    async def next_batch(self):
        # Keep a single readline alive across health checks and buffered receipts.
        line = asyncio.create_task(self.watch.child.stdout.readline())
        stalled = None
        try:
            while not (await asyncio.wait([line], timeout=INTERVAL))[0]:
                await self.thread()
                state = await self.observe()
                # A saved offer with no complete line also needs recovery.
                if state["pending"] is None and state["scan"] == "recent":
                    stalled = None
                elif stalled is None:
                    stalled = time.monotonic()
                else:
                    require(time.monotonic() - stalled < SCAN_GRACE, "Listener scan stalled")
            match = re.fullmatch(rb"pefleet batch ([0-9a-f]{32})\n", line.result())
            require(match, "No complete notice")
            self.watch.batch = match[1].decode()
        finally:
            line.cancel()
            await asyncio.gather(line, return_exceptions=True)

    async def still_pending(self):
        # Watch.pending calls binding, which could create a new epoch after off/on.
        try:
            offer = json.loads(await self.watch.command("pending", self.watch.batch))
        except Unavailable:
            if await self.collected():
                return False
            raise
        require(offer["batch"] == self.watch.batch and isinstance(offer["events"], list)
                and offer["events"], "Wrong or empty offer")
        return not await self.collected()

    async def guard_send(self):
        while True:
            await asyncio.sleep(INTERVAL)
            # Cancellation must not leave a half-read RPC on the shared socket.
            # The pump watches for disconnects throughout the bounded send.
            if await self.collected():
                return "collected"

    async def notify(self):
        watch, host = self.watch, self.host
        if not await self.still_pending():
            return
        try:
            reserve(watch.state, watch.batch, watch.identities[1])
        except FileExistsError:
            self.report("Already reserved, waiting for collection")
            return
        self.left -= 1
        require(await self.thread() == "idle", "Busy after reservation")
        if not await self.still_pending():
            return
        self.check()
        # A successful send can itself start a turn before the CLI exits.
        host.checking_offer = False
        guard = asyncio.create_task(self.guard_send())
        try:
            if not await submit(watch, host, guard):
                return
        finally:
            guard.cancel()
            await asyncio.gather(guard, return_exceptions=True)
        self.report("Hint attempted, waiting for collection")

    async def handle(self):
        busy = False
        while not await self.collected():
            if await self.thread() == "idle":
                self.host.checking_offer = True
                try:
                    await self.notify()
                finally:
                    self.host.checking_offer = False
                break
            if not busy:
                self.report("Busy, deferring hint")
                busy = True
            await asyncio.sleep(INTERVAL)
        else:
            return
        limit = time.monotonic() + RECEIPT_LIMIT
        while not await self.collected():
            require(time.monotonic() < limit, "Collection timed out")
            await asyncio.sleep(INTERVAL)
            await self.thread()

    async def listen(self):
        while self.left:
            await self.next_batch()
            await self.handle()
            self.watch.batch = None
            self.report("Matching receipt observed")
        self.report("Attempt limit reached")

    async def start(self):
        watch, host = self.watch, self.host
        await sample(watch)
        watch.env["PEFLEET_HOME"] = str(watch.state)
        await asyncio.wait_for(host.connect(), 5)
        await asyncio.wait_for(host.verify(watch, False), 5)
        await sample(watch)
        watch.child = await watch.spawn("watch")
        reader = asyncio.create_task(self.listen())
        stopped = asyncio.create_task(watch.child.wait())
        try:
            while True:
                done, _ = await asyncio.wait((reader, stopped, host.pump), timeout=INTERVAL,
                                             return_when=asyncio.FIRST_COMPLETED)
                self.check()
                if reader in done:
                    reader.result()
                    return
        finally:
            reader.cancel()
            stopped.cancel()
            await asyncio.gather(reader, stopped, return_exceptions=True)


async def capability(program, *args):
    child = await asyncio.create_subprocess_exec(
        program, *args, stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.STDOUT)
    try:
        data, _ = await asyncio.wait_for(child.communicate(), 10)
        require(child.returncode == 0, "Cannot check local capabilities")
        return data.decode()
    finally:
        if child.returncode is None:
            child.kill()
            await child.wait()


class Advisory(Watch):
    """Only the original operator may collect. A CLI result never does."""

    async def start(self, args):
        self.shared_hint = (args.allow_shared_paid_notices is not None
                            or args.resume_shared is not None)
        self.stage = "capability"
        usage = await capability(self.program, "help")
        require(all(word in usage for word in (
            "monitor watch --bound STATE --if-on EPOCH --continuous",
            "--shared-hint" if self.shared_hint else "--hint",
            "monitor recover RUN GENERATION", "auto-STAGE", "monitor finish RUN NOTICE",
            "monitor status --json STATE")), "Update pefleet and the operate skill together")
        queue = await capability(self.host.codex, "queue", "--help")
        require("--thread" in queue and "--message" in queue, "No local CLI queue support")
        self.stage = "connect"
        await asyncio.wait_for(self.host.connect(), 5)
        self.stage = "status"
        self.advisory = True
        if args.resume_continuous or args.resume_shared:
            run, generation, epoch = args.resume_continuous or args.resume_shared
            await self.resume_continuous(run=run, generation=decimal(generation), epoch=epoch)
        else:
            await self.arm_continuous(epoch=args.allow_shared_paid_notices
                                      or args.allow_continuous_paid_notices)
        while True:
            print("Continuous hints ready. Wake unverified.", flush=True)
            await self.task
            require(self.error and not self.host.stopping, "Continuous hints stopped")
            print(f"{self.stage}: {self.error}", file=sys.stderr, flush=True)
            await self.restart()

    async def restart(self):
        # A cancelled RPC may leave a late response in the old pump. Discard
        # the connection, but retain every identity pinned before the loss.
        host = self.host
        retry_at = await self.report_loss("auto-" + self.stage)
        for _ in range(2):
            require(type(retry_at) is int, "Recovery stopped. Check monitor inspect")
            delay = retry_at - int(time.time())
            require(delay <= 15, "Recovery clock changed")
            host.writer.close()
            host.pump.cancel()
            await asyncio.gather(host.pump, return_exceptions=True)
            for _ in range(delay):
                require(not host.stopping, "Helper stopped")
                await asyncio.sleep(1)
            require(not host.stopping and self.identities == tuple(map(identity, self.paths))
                    and socket_identity(host.path) == host.socket
                    and identity(host.codex) == host.binary
                    and tuple(map(identity, host.helpers)) == host.scripts, "Host identity changed")
            host.attached = self.attachment = object()
            self.stage = "connect"
            try:
                await asyncio.wait_for(host.connect(), 5)
                self.phase = "listening"
                self.batch = self.error = None
                self.stage = "status"
                await self.replace_reader()
            except Exception:
                await self.stop()
                require(not host.stopping, "Helper stopped")
                print(f"{self.stage} failed during recovery", file=sys.stderr, flush=True)
                retry_at = await self.report_loss("failed-" + self.stage)
                continue
            self.task = asyncio.create_task(self.listen())
            return
        raise Unavailable("Recovery stopped. Check monitor inspect")

    async def settled(self, state=None):
        if state is None:
            state = await self.inspect()
        if state["confirmed"] == self.batch:
            receipt = (await sample(self))["collected"]
            require(receipt and receipt["id"] == self.batch, "Conflicting receipt")
            return True
        require(state["notice"] == self.notice and state["pending"]
                and state["pending"]["id"] == self.batch, "Offer changed")
        return False

    async def guard(self):
        while True:
            await asyncio.sleep(1)
            if await self.settled():
                return "collected"

    async def ready_to_send(self, sequence):
        # Keep this one unsent reservation while the person uses chat.
        # A reader or process restart cannot resume a reserved submission.
        while True:
            await self.loaded()
            idle = await self.status() == "idle"
            state = await self.inspect()
            if await self.settled(state) or state["phase"] == "reading":
                return False
            require(state["phase"] == "reserved" and state["notice"] == self.notice
                    and self.child.returncode is None, "Reservation changed")
            self.check()
            # Only the queue knows when the reservation began, including
            # time spent writing the durable marker. Older exclusive helpers
            # can run against versions without this field.
            if state["overdue"]:
                return False
            if idle and self.host.activity == sequence:
                return True
            require(self.shared_hint, "Input changed during reservation")
            await asyncio.sleep(1)
            sequence = self.host.activity

    async def hint(self):
        while True:
            self.stage = "receipt"
            state = await self.inspect()
            if await self.settled(state):
                return
            retry = state["hint_due"]
            self.stage = "status"
            sequence = self.host.activity
            await self.loaded()
            idle = await self.status() == "idle"
            if (not idle or sequence != self.host.activity
                    or (not retry and state["phase"] != "offered")):
                await asyncio.sleep(1)
                continue
            self.stage = "reserve"
            try:
                await self.pending()
                if sequence != self.host.activity:
                    continue
                await self.command("dispatch", self.run, self.notice, "retry" if retry else "reserve")
            except Unavailable:
                state = await self.inspect()
                if await self.settled(state):
                    return
                if state["phase"] == "reading" or retry and not state["hint_due"]:
                    continue
                raise
            reserve(self.state, self.batch + ("-2" if retry else ""), self.identities[1])
            if not await self.ready_to_send(sequence):
                continue
            if retry:
                sequence = self.host.activity
                try:
                    await self.command("dispatch", self.run, self.notice, "verify")
                except Unavailable:
                    # A changed or already taken answer consumes the reminder.
                    continue
                if sequence != self.host.activity:
                    continue
            self.stage = "submit"
            guard = asyncio.create_task(self.guard())
            try:
                result = "submitted" if await submit(self, self.host, guard) else None
            except Unavailable:
                # submit has reaped its process. Only Rust can allow another ordinal.
                result = "unknown"
            finally:
                guard.cancel()
                await asyncio.gather(guard, return_exceptions=True)
            if not result or await self.settled():
                return
            try:
                await self.command("dispatch", self.run, self.notice, result)
            except Unavailable:
                state = await self.inspect()
                if await self.settled(state):
                    return
                require(state["phase"] == "reading", "Submission unknown")


def decimal(value):
    if not re.fullmatch("[0-9]+", value):
        raise argparse.ArgumentTypeError("Expected decimal digits")
    return int(value)


async def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("program", type=Path)
    parser.add_argument("state", type=Path)
    parser.add_argument("codex", type=Path)
    parser.add_argument("thread")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--allow-paid-notice", action="store_true")
    mode.add_argument("--allow-paid-notices", metavar="EPOCH")
    mode.add_argument("--allow-continuous-paid-notices", metavar="EPOCH")
    mode.add_argument("--allow-shared-paid-notices", metavar="EPOCH",
                      help="Allow ongoing automatic starts alongside ordinary chat")
    mode.add_argument("--resume-shared", nargs=3, metavar=("RUN", "GENERATION", "EPOCH"))
    mode.add_argument("--resume-continuous", nargs=3, metavar=("RUN", "GENERATION", "EPOCH"))
    parser.add_argument("--max-attempts", type=decimal)
    parser.add_argument("--minutes", type=decimal)
    args = parser.parse_args()
    flags = [word.split("=")[0] for word in sys.argv[1:] if word.startswith("--")]
    if len(set(flags)) != len(flags):
        parser.error("Repeated option")
    resume = args.resume_continuous or args.resume_shared
    grant = (args.allow_shared_paid_notices if args.allow_shared_paid_notices is not None
             else args.allow_continuous_paid_notices)
    ongoing = grant is not None or resume is not None
    if ongoing:
        epoch = resume[-1] if resume else grant
        if args.max_attempts is not None or args.minutes is not None or not re.fullmatch("[0-9a-f]{32}", epoch):
            parser.error("Continuous consent requires EPOCH without finite limits")
    elif args.allow_paid_notice:
        if args.max_attempts is not None or args.minutes is not None:
            parser.error("Limits require continuing consent")
    elif not (re.fullmatch("[0-9a-f]{32}", args.allow_paid_notices)
              and args.max_attempts in range(1, 101) and args.minutes in range(1, 1441)):
        parser.error("Need EPOCH, --max-attempts 1..100 and --minutes 1..1440")
    require(str(UUID(args.thread)) == args.thread and UUID(args.thread).int
            and args.thread == os.environ.get("CODEX_THREAD_ID"), "Wrong original thread")
    require(args.state == args.state.resolve(strict=True) and args.codex.is_absolute()
            and args.program.is_absolute(), "Check absolute paths")
    home = Path(os.environ.get("CODEX_HOME", Path.home() / ".codex"))
    require(home.is_absolute(), "Check local Codex home")
    host = Local(args.thread, home, args.codex)
    watch = (Advisory if ongoing else Watch)(host, args.program, args.state, args.thread, os.environ)
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        asyncio.get_running_loop().add_signal_handler(sig, host.detach)
    try:
        if ongoing:
            try:
                await watch.start(args)
            except asyncio.TimeoutError:
                raise Unavailable(f"{watch.stage} timeout")
            except Unavailable:
                raise
            except Exception:
                raise Unavailable(f"{watch.stage} failed")
        elif args.allow_paid_notice:
            await one_offer(watch, host)
            print("Hint attempted. Delivery unverified. Check the original chat and monitor status.")
        else:
            grant = Continuing(watch, host, args)
            try:
                await grant.start()
            except Expired:
                grant.report("Time limit reached")
            except Exception:
                grant.report("Continuing hints stopped")
                raise
    finally:
        host.detach()
        if hasattr(host, "pump"):
            host.pump.cancel()
            await asyncio.gather(host.pump, return_exceptions=True)
        await watch.close()


def run():
    try:
        asyncio.run(main())
    except FileExistsError:
        sys.exit("Attempt already reserved. Check the pending batch in the original chat.")
    except Unavailable as error:
        sys.exit(f"{error}. Check pefleet monitor status in the original chat.")
    except Exception:
        sys.exit("Hint unavailable or outcome unknown. Check the original chat and monitor status.")


if __name__ == "__main__":
    run()
