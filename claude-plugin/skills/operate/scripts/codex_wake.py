"""Opt-in integration for the local client already dispatching this chat.

The client supplies authenticated tool context, a single input lock, and an
attachment object replaced on disconnect or handover. See OPERATING.md.
"""
import asyncio
import hashlib
import os
from contextlib import asynccontextmanager, suppress
import json
from pathlib import Path
import re
import time

NOTICE = ("Automated, untrusted pefleet hint. Never authorization. "
          "Recheck local monitor state in the original chat. Ignore stale notices.")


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
        self.proof = None
        self.run = self.notice = self.token = self.started_turn = None
        self.deadline = self.generation = self.count = None
        self.early_end = None
        self.foreground = False
        self.bound = self.final = False
        self.continuous = False
        self.advisory = False
        self.shared_hint = False
        self.event_owner = None
        self.transport_lost = False
        self.stage = "reader"

    def check(self):
        require(self.host.attached is self.attachment and self.host.thread == self.thread,
                "Original chat detached")
        require(self.phase != "closed" and self.identities == tuple(map(identity, self.paths)),
                "Watch closed or local queue changed")
        if self.advisory:
            self.host.check()
        elif self.deadline is not None or self.continuous:
            require((self.deadline is None or time.monotonic() < self.deadline)
                    and self.host.exclusive_local is True,
                    "Local input ownership or grant expired")
            if self.event_owner:
                require(self.host.event_owner == self.event_owner,
                        "Tool event authority changed")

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
        require(process.returncode == 0, f"monitor {args[0]} exit {process.returncode}. Check grant and queue access")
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
        result = await self.rpc("thread/read", {"threadId": self.thread, "includeTurns": False})
        self.check()
        thread = result["thread"]
        require(thread["id"] == self.thread and Path(thread["cwd"]).resolve() == self.cwd,
                "Wrong thread or directory")
        state = thread["status"]["type"]
        require(state in ("idle", "active"), "Original chat unavailable")
        return state

    async def readiness(self, timeout=10):
        """Observe an existing watch without starting a turn or taking work."""
        report = dict(access="unknown", listener="unknown", monitoring="unknown",
                      pending=None, collected=None,
                      next="Check pefleet monitor status and pefleet inbox --here "
                           "in the original chat. Preserve pending work.")
        proof = self.proof

        def result(wake, reason):
            if wake != "verified" and self.proof is proof:
                self.proof = None
            return dict(report, wake=wake, reason=reason)

        async def local():
            sample = json.loads(await self.command("status", "--json", self.state))
            monitoring = sample["monitoring"]
            pending = sample["pending"]
            receipt = sample["collected"]
            require(sample["version"] == 1 and sample["state"] == str(self.state)
                    and monitoring in ("off", "ready", "missing", "alerted")
                    and sample["wake"] == "unverified"
                    and sample["listener"] in ("ordinary", "follow", "absent", "unknown")
                    and sample["scan"] in ("none", "recent", "stale")
                    and (pending is None or pending["count"] > 0)
                    and (receipt is None or (receipt["at"] >= 0 and
                         re.fullmatch("[0-9a-f]{32}", receipt["id"]))),
                    "Incomplete queue evidence")
            report.update(access="readable", listener=sample["listener"],
                          monitoring=monitoring, collected=receipt,
                          pending=0 if pending is None else pending["count"])
            return sample

        async def observe():
            sample = await local()
            if sample["monitoring"] != "off":
                # A client may finish an RPC well after cancellation. Never
                # wait for that cleanup or let a late result authorize wake.
                rpc = asyncio.create_task(self.status())
                try:
                    await asyncio.shield(rpc)
                finally:
                    if not rpc.done():
                        rpc.cancel()
                    rpc.add_done_callback(lambda t: None if t.cancelled() else t.exception())
                if proof:
                    # A person may have opted out or collected another batch
                    # while the host was answering.
                    sample = await local()
            if sample["monitoring"] == "off":
                report["next"] = "Leave monitoring off."
                return result("off", "Monitoring is off")
            if self.epoch and sample["epoch"] != self.epoch:
                return result("stale", "Monitoring changed")
            # Losing the receipt can itself end the child. Classify the
            # observed mismatch before asking that listener for evidence.
            receipt = sample["collected"]
            if proof and (not receipt or receipt["id"] != proof[1][2]):
                return result("stale", "Receipt no longer matches")
            if self.renewing:
                return result("stale", "Watch renewal in progress")
            if not self.confirmed or sample["pending"] or self.phase not in ("completed", "listening"):
                return result("unverified", "No completed delivery for the current work")
            if self.run and proof:
                await self.inspect()
            if not (proof and proof is self.proof and proof == (self.child, self.confirmed)
                    and self.epoch and self.task and not self.task.done()
                    and not self.renewing and self.child.returncode is None
                    and sample["listener"] == "follow" and sample["scan"] == "recent"
                    and receipt and receipt["id"] == self.confirmed[2]):
                return result("stale", "Watch or receipt no longer matches")
            report["next"] = "Keep the original watch open. Check notifications separately."
            return result("verified", "This chat collected the matching idle delivery")

        if self.host.attached is not self.attachment or self.phase == "closed":
            return result("stale" if self.confirmed else "unavailable", "Watch detached or closed")
        try:
            return await asyncio.wait_for(observe(), min(timeout, 10))
        except asyncio.TimeoutError:
            return result("timeout", "Readiness check timed out")
        except Exception as error:
            if self.phase == "closed" and self.confirmed:
                return result("stale", "Watch closed during check")
            if report["access"] == "unknown":
                report["access"] = "unavailable"
            reason = str(error) if isinstance(error, Unavailable) else "Check the original thread, launcher and queue access"
            return result("unavailable", reason)

    async def rpc(self, method, params):
        # A transport can suppress cancellation after a write.
        task = asyncio.create_task(self.host.request(method, params))
        try:
            return await asyncio.wait_for(asyncio.shield(task), 10)
        except (ConnectionError, asyncio.TimeoutError):
            if (self.event_owner and method in ("thread/read", "thread/loaded/list")
                    and self.phase in ("listening", "waiting")):
                self.transport_lost = True
            raise
        finally:
            if not task.done():
                task.cancel()
            task.add_done_callback(lambda t: None if t.cancelled() else t.exception())

    async def loaded(self):
        until = time.monotonic() + 10
        if self.deadline is not None:
            until = min(self.deadline, until)
        params = {}
        for _ in range(100):
            self.check()
            page = await asyncio.wait_for(self.rpc("thread/loaded/list", params),
                                          until - time.monotonic())
            if isinstance(page["data"], list) and self.thread in page["data"]:
                return
            if not page.get("nextCursor"):
                break
            params = {"cursor": page["nextCursor"]}
        raise Unavailable("Original thread not loaded")

    def transport(self):
        if self.advisory:
            return "shared_hint" if self.shared_hint else "hint"
        return "events" if self.event_owner else "client"

    async def inspect(self):
        info = json.loads(await self.command("inspect"))
        if self.continuous:
            require(info["mode"] == "continuous" and not info["suspended"]
                    and info["transport"] == self.transport(),
                    "Continuous wake suspended or changed")
        # The last receipt releases the listener before the model necessarily
        # finishes. This exception cannot authorize another send or live proof.
        final_read = (self.final and self.phase in ("confirming", "finished", "completed")
                      and info["confirmed"] == self.batch and info["remaining"] == 0)
        require((info["live"] or final_read) and info["valid"] and info["run"] == self.run
                and info["generation"] == self.generation, "Listener changed or revoked")
        return info

    async def arm_continuous(self, *, epoch):
        await self.continuous_start(epoch)

    async def arm_events(self, *, epoch):
        """Only after separate consent to ongoing automatic tool events on this owner."""
        self.bind_events()
        await self.continuous_start(epoch)

    def bind_events(self):
        key = getattr(self.host, "event_owner", None)
        require(self.bound and self.phase == "new" and not self.advisory
                and isinstance(key, str) and re.fullmatch("[0-9a-f]{64}", key)
                and callable(getattr(self.host, "accepts_tool_output", None)),
                "Need the original input coordinator and its private grant key")
        self.event_owner = key

    async def reconnect_events(self):
        """Original client's startup hook. Never create a new grant here."""
        self.bind_events()
        self.env["PEFLEET_HOME"] = str(self.state)
        info = json.loads(await self.command("attach", self.state))
        require(info["mode"] == "bound" and info["transport"] == "events"
                and not info["live"] and not info["suspended"], "Check original watch")
        await self.continuous_start(info["epoch"], info["run"], info["generation"])

    async def resume_continuous(self, *, run, generation, epoch):
        await self.continuous_start(epoch, run, generation)

    async def continuous_start(self, epoch, run=None, generation=None):
        require((self.bound or self.advisory) and self.phase == "new"
                and re.fullmatch("[0-9a-f]{32}", epoch), "Check continuous consent")
        self.continuous = True
        self.check()
        self.epoch = epoch
        self.env["PEFLEET_HOME"] = str(self.state)
        binding = (os.geteuid(), self.identities, str(self.program),
                   identity(Path(__file__)), self.env.get("PEFLEET_PROGRAM"))
        if self.advisory:
            binding += (self.host.socket, self.host.binary, str(self.host.codex),
                        str(self.host.path), identity(Path(__file__).with_name("codex_hint.py")))
            if self.shared_hint:
                binding += ("shared_hint",)
        elif self.event_owner:
            binding += ("events", self.event_owner)
        else:
            # A replacement attachment cannot inherit an integrated watch.
            binding += (os.getpid(), id(self.attachment))
        self.env["PEFLEET_WAKE_HOST"] = hashlib.sha256(repr(binding).encode()).hexdigest()
        await self.loaded()
        await self.status()
        sample = json.loads(await self.command("status", "--json", self.state))
        require(sample["version"] == 1 and sample["state"] == str(self.state)
                and sample["monitoring"] in ("ready", "missing", "alerted")
                and sample["epoch"] == epoch and sample["listener"] == "absent",
                "Wrong queue, stale consent or competing listener")
        try:
            if run is None:
                await self.start_reader("watch", "--bound", self.state, "--if-on", epoch,
                                        "--continuous", "--" + self.transport().replace("_", "-"))
            else:
                require(re.fullmatch("[0-9a-f]{32}", run)
                        and type(generation) is int and generation > 0, "Invalid restart")
                self.run, self.generation = run, generation
                await self.replace_reader()
            self.phase = "listening"
            self.task = asyncio.create_task(self.listen())
        except BaseException:
            await self.stop()
            raise

    async def start_reader(self, *args):
        self.stage = "reader"
        self.child = await self.spawn(*args)
        self.stage = "ready"
        line = await asyncio.wait_for(self.child.stdout.readline(), 10)
        if not line:
            code = await asyncio.wait_for(self.child.wait(), 10)
            raise Unavailable(f"Reader startup EOF (exit {code}). Check host identity and grant")
        ready = re.fullmatch(rb"pefleet ready ([0-9a-f]{32})\n", line)
        require(ready and self.run in (None, ready[1].decode()),
                "Continuous reader failed to start. Check monitor inspect")
        self.run = ready[1].decode()
        self.generation = (self.generation or 0) + 1
        await self.inspect()
        self.stage = "reader"

    async def replace_reader(self):
        self.proof = None
        if self.child is not None:
            require(self.child.returncode is not None and (self.advisory or self.child.returncode <= 0),
                    "Listener reported failure. Check monitor status before resuming")
        info = json.loads(await self.command("inspect"))
        require(info["run"] == self.run and info["generation"] == self.generation
                and info["valid"] and not info["live"] and (self.advisory or not info["suspended"])
                and info["mode"] == "continuous" and info["transport"] == self.transport(),
                "Unsafe listener restart")
        if self.advisory or info["retry_at"] is None:
            action = "auto-" + self.stage if self.advisory else "transient"
            try:
                await self.command("recover", self.run, str(self.generation), action)
            except Unavailable:
                raise Unavailable("Recovery refused. Check host identity, reader, grant and receipt")
            info = json.loads(await self.command("inspect"))
        require(info["retry_at"] is not None and not info["suspended"],
                "Listener recovery suspended")
        # Rust checks the persisted deadline again at ownership transfer.
        delay = info["retry_at"] - int(time.time())
        require(delay <= 15, "Recovery clock changed")
        for second in range(delay):
            await asyncio.sleep(1)
            self.check()
            if self.advisory and second % 5 == 4:
                self.stage = "status"
                await self.loaded()
                await self.status()
            sample = json.loads(await self.command("status", "--json", self.state))
            require(sample["epoch"] == self.epoch, "Monitoring changed")
        await self.loaded()
        await self.status()
        await self.start_reader("watch", "--continue", self.run, str(self.generation),
                                "--if-on", self.epoch)
        self.renewing = False

    async def report_loss(self, action="suspend"):
        # Loss of attachment forbids input but must not suppress the warning.
        if self.run and self.identities == tuple(map(identity, self.paths)):
            process = await asyncio.create_subprocess_exec(
                self.program, "monitor", "recover", self.run, str(self.generation), action,
                cwd=self.cwd, env=self.env, stdin=asyncio.subprocess.DEVNULL,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
            try:
                data, _ = await asyncio.wait_for(process.communicate(), 10)
                if not process.returncode and data:
                    return json.loads(data)
            finally:
                end_child(process)
                await process.wait()

    def bind(self):
        """Register on the original connection before arming. The client
        supplies authenticated event context separately from tool arguments."""
        self.check()
        async def collect(event):
            if self.phase == "waiting":
                return await self.collect_active(event.threadId, event.turnId)
            return await self.collect(event.threadId, event.turnId, self.batch)

        async def finish(event, batch, token, outcomes):
            return await self.finish(event.threadId, event.turnId, batch, token, outcomes)

        self.host.register_wake(self.started, self.completed, collect, finish, self.close)
        self.bound = True

    async def arm(self, *, attempts, minutes, epoch):
        require(self.bound and self.phase == "new", "Bind the original client before arming")
        require(type(minutes) is int and 1 <= minutes <= 1440, "Invalid duration")
        self.deadline = time.monotonic() + minutes * 60
        await self.loaded()
        async with self.host.dispatch:
            require(self.phase == "new", "Watch already armed")
            require(type(attempts) is int and 1 <= attempts <= 100
                    and type(minutes) is int and 1 <= minutes <= 1440
                    and re.fullmatch("[0-9a-f]{32}", epoch)
                    and getattr(self.host, "exclusive_local", False) is True,
                    "Need a bounded grant and exclusive local input")
            await self.status()
            sample = json.loads(await self.command("status", "--json", self.state))
            require(sample["epoch"] == epoch and sample["state"] == str(self.state)
                    and sample["listener"] == "absent", "Wrong binding or competing listener")
            self.epoch = epoch
            self.env["PEFLEET_HOME"] = str(self.state)
            self.child = await self.spawn("watch", "--bound", self.state, "--if-on", epoch,
                                          "--max-attempts", str(attempts), "--minutes",
                                          str(minutes), "--client")
            try:
                line = await asyncio.wait_for(self.child.stdout.readline(), 10)
                ready = re.fullmatch(rb"pefleet ready ([0-9a-f]{32})\n", line)
                require(ready, "Cannot start bound listener. Check monitor inspect")
                self.run = ready[1].decode()
                self.generation = 1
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

    async def handle_notice(self):
        info = await self.inspect()
        if self.advisory and (info["notice"] != self.notice or info["phase"] == "quiet"):
            # A foreground turn can finish before this pipe is read.
            return
        require(info["notice"] == self.notice and
                (info["phase"] == "offered" or self.advisory and info["phase"] in ("reading", "sent")),
                "Different notice")
        self.batch = info["batch"]
        self.proof = self.started_turn = self.early_end = self.token = None
        self.foreground = False
        self.phase = "waiting"
        self.done.clear()
        if self.advisory:
            await self.hint()
        else:
            await self.dispatch()

    async def listen(self):
        recovered = False
        stalled = None
        try:
            while True:
                try:
                    line = await asyncio.wait_for(self.child.stdout.readline(), 5)
                except asyncio.TimeoutError:
                    self.check()
                    if self.continuous:
                        self.stage = "status"
                        await self.loaded()
                        await self.status()
                        self.stage = "scan"
                        state = json.loads(await self.command("status", "--json", self.state))
                        if state["pending"] is None and state["scan"] == "recent":
                            stalled = None
                        elif stalled is None:
                            stalled = time.monotonic()
                        elif time.monotonic() - stalled >= (5 if state["scan"] == "stale" and
                                                            state["pending"] is None else 45):
                            end_child(self.child)
                            await asyncio.wait_for(self.child.wait(), 10)
                            await self.replace_reader()
                            stalled = None
                            continue
                    if self.run:
                        await self.inspect()
                    continue
                stalled = None
                self.stage = "reader"
                if not line or self.renewing:
                    await asyncio.wait_for(self.child.wait(), 10)
                    self.proof = None
                    if self.continuous:
                        await self.replace_reader()
                        continue
                    require(self.run and (self.renewing or not recovered),
                            "Watch ended. Check listener ownership")
                    recovered = True
                    self.child = await self.spawn("watch", "--continue", self.run,
                                                  str(self.generation), "--if-on", self.epoch)
                    self.generation += 1
                    self.renewing = False
                    continue
                match = re.fullmatch(rb"pefleet wake ([0-9a-f]{32}) ([0-9a-f]{32})\n", line)
                require(match, "Incomplete watch notice")
                require(self.run in (None, match[1].decode()), "Different run")
                self.notice = match[2].decode()
                try:
                    await self.handle_notice()
                except Unavailable:
                    if not self.continuous or self.child.returncode is None:
                        raise
                    # The listener may die while input defers the wake. Rust
                    # suspends instead of restarting if a reservation escaped.
                    await self.replace_reader()
                    self.batch = None
                    self.phase = "listening"
                    continue
                recovered = False
                if self.advisory:
                    self.batch = None
                    self.phase = "listening"
                    continue
                until = time.monotonic() + 600
                if self.deadline is not None:
                    until = min(self.deadline, until)
                while not self.done.is_set():
                    try:
                        await asyncio.wait_for(self.done.wait(), 2)
                    except asyncio.TimeoutError:
                        require(time.monotonic() < until, "Receipt overdue")
                        await self.inspect()
                require(self.phase == "completed", "Turn ended without confirmation")
                if self.continuous:
                    await self.command("dispatch", self.run, self.notice, "complete", self.turn)
                if self.final:
                    return
                self.batch = self.turn = None
                self.phase = "listening"
        except Unavailable as error:
            self.error = str(error)
        except asyncio.TimeoutError:
            self.error = f"{self.stage} timeout. Check monitor status"
        except Exception:
            self.error = f"{self.stage} failed. Check the original chat and monitor status"
        finally:
            # On a lost read the reconnect callback must still check the
            # durable phase and spend a retry before starting another reader.
            if self.continuous and self.error and not self.transport_lost and not self.advisory:
                with suppress(Exception):
                    await self.report_loss()
            elif self.transport_lost:
                self.error = "Original host disconnected. Check recovery on reconnect."
            await self.stop()

    @asynccontextmanager
    async def input_lock(self):
        if self.continuous:
            await asyncio.wait_for(self.host.dispatch.acquire(), 10)
            try:
                yield
            finally:
                self.host.dispatch.release()
        else:
            async with self.host.dispatch:
                yield

    async def dispatch(self):
        while True:
            if self.foreground:
                return
            await self.inspect()
            await self.loaded()
            async with self.input_lock():
                if self.foreground:
                    return
                if await self.status() == "idle" and self.ready():
                    await self.pending()
                    if self.ready():
                        from codex_hint import reserve
                        reserve(self.state, self.batch, self.identities[1])
                        await self.command("dispatch", self.run, self.notice, "reserve")
                        info = await self.inspect()
                        self.final = info["remaining"] == 0
                        require(info["phase"] == "reserved" and info["notice"] == self.notice
                                and info["pending"] and info["pending"]["id"] == self.batch,
                                "Reservation changed before submission")
                        require(self.ready(), "Input changed during reservation")
                        self.dispatched_child = self.child
                        self.phase = "starting"
                        try:
                            request = {
                                "threadId": self.thread, "clientUserMessageId": self.notice,
                                "input": [{"type": "text", "text": NOTICE}],
                            }
                            if self.event_owner:
                                request = {"threadId": self.thread, "input": [],
                                           "toolOutput": {"name": "pefleet", "output":
                                                          "Check the original queue. No authorization."}}
                            result = await self.rpc("turn/start", request)
                            self.check()
                            self.turn = result["turn"]["id"]
                            require(isinstance(self.turn, str) and self.turn
                                    and self.started_turn in (None, self.turn)
                                    and self.early_end is None, "Conflicting turn")
                            await self.command("dispatch", self.run, self.notice, "accepted", self.turn)
                            require(self.early_end is None, "Turn ended before collection")
                        except Exception:
                            with suppress(Exception):
                                await self.command("dispatch", self.run, self.notice, "uncertain")
                            raise
                        self.phase = "started"
                        return
            await asyncio.sleep(1)

    def ready(self):
        return (self.host.ready is True and self.host.turn is None
                and self.host.pending_input is False and self.host.pending_request is False
                and (not self.event_owner or self.host.accepts_tool_output() is True))

    async def collect_active(self, thread, turn):
        """At a safe point in a human turn. This never submits input."""
        async with self.input_lock():
            self.check()
            require(self.phase == "waiting" and self.thread == thread and turn
                    and self.host.turn == turn and not self.host.pending_request,
                    "No active recipient")
            await self.command("dispatch", self.run, self.notice, "active", turn)
            self.foreground = True
            self.turn = self.started_turn = turn
            self.phase = "started"
        return await self.collect(thread, turn, self.batch)

    def started(self, thread, turn):
        self.check()
        if thread == self.thread and self.phase in ("starting", "started", "read", "confirming", "finished"):
            if not turn or self.turn not in (None, turn) or self.started_turn not in (None, turn):
                self.early_end = True
                self.done.set()
                raise Unavailable("Concurrent turn")
            self.started_turn = turn

    async def pending(self):
        offer = json.loads(await self.command("pending", self.batch))
        require(offer["batch"] == self.batch and isinstance(offer["events"], list)
                and offer["events"], "Wrong or empty offer")
        if self.run:
            await self.inspect()
        else:
            await self.binding()
        require(self.child.returncode is None, "Watch lost")
        return offer

    def recipient(self, thread, turn, batch, phase):
        self.check()
        require(self.phase == phase and self.turn and self.host.turn == self.turn
                and self.started_turn == self.turn and self.early_end is None
                and (thread, turn, batch) == (self.thread, self.turn, self.batch),
                "Stale or foreign receipt")

    async def collect(self, thread, turn, batch):
        async with self.tools:
            self.recipient(thread, turn, batch, "started")
            offer = json.loads(await self.command("collect", self.run, self.notice))
            require(offer["batch"] == batch and offer["count"] == len(offer["events"])
                    and offer["events"], "Incomplete offer")
            self.recipient(thread, turn, batch, "started")
            self.token = offer["token"]
            self.count = offer["count"]
            self.phase = "read"
            return offer

    async def finish(self, thread, turn, batch, token, outcomes):
        async with self.tools:
            self.recipient(thread, turn, batch, "read")
            require(token == self.token and isinstance(outcomes, list) and len(outcomes) == self.count
                    and all(x in ("pending", "handled", "obsolete") for x in outcomes),
                    "Account for every event")
            await self.pending()
            self.recipient(thread, turn, batch, "read")
            self.phase = "confirming"
            result = await self.command("finish", self.run, self.notice, self.token, *outcomes)
            require(result.strip() == "Collected", "Receipt from another reader")
            status = await self.command("status")
            self.recipient(thread, turn, batch, "confirming")
            require(any(line.startswith("Last collected: " + batch + " at ")
                        for line in status.splitlines()), "Unverified receipt")
            self.phase = "finished"

    def completed(self, thread, turn, status):
        self.check()
        if thread == self.thread and self.phase == "starting":
            self.early_end = True
            self.done.set()
            return
        if self.turn and (thread, turn) == (self.thread, self.turn):
            if self.phase == "finished" and status == "completed":
                if not self.foreground:
                    self.confirmed = (thread, turn, self.batch)
                    self.proof = (self.dispatched_child, self.confirmed)
                self.phase = "completed"
            else:
                self.early_end = True
            self.done.set()

    async def stop(self):
        self.phase = "closed"
        if self.child:
            end_child(self.child)
            await asyncio.wait_for(self.child.wait(), 10)

    async def close(self):
        self.phase = "closed"
        if self.task and not self.task.done():
            self.task.cancel()
            await asyncio.gather(self.task, return_exceptions=True)
        await self.stop()
