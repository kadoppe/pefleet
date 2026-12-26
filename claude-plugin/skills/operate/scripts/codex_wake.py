"""Opt-in integration for the local client already dispatching this chat.

The client supplies authenticated tool context, a single input lock, and an
attachment object replaced on disconnect or handover. See OPERATING.md.
"""
import asyncio
from contextlib import suppress
import json
from pathlib import Path
import re


class Unavailable(Exception):
    """Leave the offer for reconciliation in the original chat."""


def require(ok, reason):
    if not ok:
        raise Unavailable(reason)


def identity(path):
    info = path.stat()
    return info.st_dev, info.st_ino


def end_child(process):
    if process.returncode is None:
        with suppress(ProcessLookupError):
            process.kill()


class Watch:
    def __init__(self, host, program, state, thread, env):
        self.host = host
        self.attachment = host.attached
        self.thread = thread
        require(self.attachment is not None and thread and
                env.get("CODEX_THREAD_ID") == thread, "Missing original operator")
        require(Path(program).is_absolute() and Path(state).is_absolute(),
                "Need absolute launcher and STATE")
        self.program = Path(program)
        self.state = Path(state).resolve(strict=True)
        self.cwd = Path.cwd()
        self.env = dict(env)
        self.paths = (self.program, self.state, self.cwd)
        self.identities = tuple(map(identity, self.paths))
        self.epoch = self.task = self.child = self.confirmed = None
        self.batch = self.turn = self.error = None
        self.phase = "new"
        self.tools = asyncio.Lock()
        self.done = asyncio.Event()
        self.renewing = False

    def check(self):
        require(self.host.attached is self.attachment and self.host.thread == self.thread,
                "Original chat detached")
        require(self.phase != "closed" and self.identities == tuple(map(identity, self.paths)),
                "Watch closed or local queue changed")

    async def spawn(self, *args):
        self.check()
        return await asyncio.create_subprocess_exec(
            self.program, "monitor", *args, cwd=self.cwd, env=self.env,
            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.DEVNULL)

    async def command(self, *args):
        process = await self.spawn(*args)
        try:
            data, _ = await asyncio.wait_for(process.communicate(), 10)
        finally:
            if process.returncode is None:
                end_child(process)
                await process.wait()
        self.check()
        require(process.returncode == 0, "Check monitor " + args[0] + " and queue access")
        return data.decode()

    async def binding(self):
        info = json.loads(await self.command("binding", self.state))
        require(Path(info["state"]).resolve(strict=True) == self.state, "Wrong queue")
        epoch = info["epoch"]
        require(re.fullmatch("[0-9a-f]{32}", epoch) and
                self.epoch in (None, epoch), "Monitoring changed")
        return epoch

    async def status(self):
        self.check()
        result = await asyncio.wait_for(self.host.request(
            "thread/read", {"threadId": self.thread, "includeTurns": False}), 10)
        self.check()
        thread = result["thread"]
        require(thread["id"] == self.thread and Path(thread["cwd"]).resolve() == self.cwd,
                "Wrong thread or directory")
        state = thread["status"]["type"]
        require(state in ("idle", "active"), "Original chat unavailable")
        return state

    async def arm(self):
        async with self.host.dispatch:
            require(self.phase == "new", "Watch already armed")
            await self.status()
            self.epoch = await self.binding()
            self.env["PEFLEET_HOME"] = str(self.state)
            self.child = await self.spawn("watch")
            try:
                self.check()
            except BaseException:
                await self.stop()
                raise
            self.phase = "listening"
            self.task = asyncio.create_task(self.listen())

    async def renew(self):
        # A deadline belongs to this child alone. Only the reader replaces it.
        require(self.phase == "listening" and not self.renewing, "Busy watch")
        self.check()
        self.renewing = True
        end_child(self.child)

    async def listen(self):
        try:
            while True:
                try:
                    line = await asyncio.wait_for(self.child.stdout.readline(), 5)
                except asyncio.TimeoutError:
                    await self.binding()
                    continue
                if not line or self.renewing:
                    await asyncio.wait_for(self.child.wait(), 10)
                    await self.binding()
                    require(self.renewing, "Watch ended. Check listener ownership")
                    self.child = await self.spawn("watch")
                    self.renewing = False
                    continue
                match = re.fullmatch(rb"pefleet batch ([0-9a-f]{32})\n", line)
                require(match, "Incomplete watch notice")
                self.batch = match[1].decode()
                self.phase = "waiting"
                self.done.clear()
                await self.dispatch()
                await asyncio.wait_for(self.done.wait(), 600)
                require(self.phase == "completed", "Turn ended without confirmation")
                self.batch = self.turn = None
                self.phase = "listening"
        except Unavailable as error:
            self.error = str(error)
        except Exception:
            self.error = "Delivery unknown. Check the original chat and monitor status"
        finally:
            await self.stop()

    async def dispatch(self):
        while True:
            await self.binding()
            async with self.host.dispatch:
                if await self.status() == "idle" and self.host.ready:
                    await self.pending()
                    if self.host.ready:
                        self.phase = "starting"
                        result = await asyncio.wait_for(self.host.request("turn/start", {
                            "threadId": self.thread,
                            "input": [{"type": "text", "text":
                                       "Automated notice only. No permission granted. "
                                       "Follow operate/events.md for batch " + self.batch}],
                        }), 10)
                        self.check()
                        self.turn = result["turn"]["id"]
                        require(isinstance(self.turn, str) and self.turn, "Missing turn")
                        self.phase = "started"
                        return
            await asyncio.sleep(1)

    async def pending(self):
        offer = json.loads(await self.command("pending", self.batch))
        require(offer["batch"] == self.batch and isinstance(offer["events"], list)
                and offer["events"], "Wrong or empty offer")
        await self.binding()
        require(self.child.returncode is None, "Watch lost")
        return offer

    def recipient(self, thread, turn, batch, phase):
        self.check()
        require(self.phase == phase and self.turn and self.host.turn == self.turn
                and (thread, turn, batch) == (self.thread, self.turn, self.batch),
                "Stale or foreign receipt")

    async def collect(self, thread, turn, batch):
        async with self.tools:
            self.recipient(thread, turn, batch, "started")
            offer = await self.pending()
            self.recipient(thread, turn, batch, "started")
            self.phase = "read"
            return offer

    async def finish(self, thread, turn, batch):
        async with self.tools:
            self.recipient(thread, turn, batch, "read")
            await self.pending()
            self.recipient(thread, turn, batch, "read")
            self.phase = "confirming"
            result = await self.command("ack", batch, "--if-on", self.epoch)
            require(result.strip() == "Collected", "Receipt from another reader")
            status = await self.command("status")
            self.recipient(thread, turn, batch, "confirming")
            require(any(line.startswith("Last collected: " + batch + " at ")
                        for line in status.splitlines()), "Unverified receipt")
            self.phase = "finished"

    def completed(self, thread, turn, status):
        self.check()
        if self.turn and (thread, turn) == (self.thread, self.turn):
            if self.phase == "finished" and status == "completed":
                self.confirmed = (thread, turn, self.batch)
                self.phase = "completed"
            self.done.set()

    async def stop(self):
        self.phase = "closed"
        if self.child:
            end_child(self.child)
            await self.child.wait()

    async def close(self):
        self.phase = "closed"
        if self.task and not self.task.done():
            self.task.cancel()
            await asyncio.gather(self.task, return_exceptions=True)
        await self.stop()
