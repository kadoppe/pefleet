# Optional Linux shell trials from an arm64 Mac

For ordinary Codex and Claude Code use [the Mac trial](../README.md#isolated-operator-trials).
This separate experiment measures shell calls with local inference.

Use only preapproved offline artifacts. Stop when any check is unknown.
This recipe needs a dedicated appliance. A working Docker socket or OrbStack
CLI says nothing about shared homes, services, guest state or credentials.
Do not enumerate guests, attach to a running machine, start a daemon, change
permissions or connect a host model. No downloads or sign-in.

## Prepare without booting

Use a clean reviewed checkout. Run from its root. The inventory prints
booleans without invoking providers and exits 1 because inventory alone
never authorizes execution. On Darwin expect `requires_linux`.

```sh
runner=tests/skill-evals/trials/run.py
python3 -IB "$runner" host
```

Stop on any unexpected exit. These two revisions change only cards.md and
gate.md in the staged operate instructions. The second covers applying a
current written decision once. Review the diff and verify that SKILL.md
stays the same. The three current checkout files in the archive are for
scripted controls only.

```sh
BASE=31c81144b30a0199bf6cd2cf47538200796c7f75
CANDIDATE=0b7f777d92bc9e64d74845403b9ba44e950c66a0
GIT_NO_LAZY_FETCH=1 git --no-replace-objects diff --no-ext-diff --no-textconv \
  "$BASE" "$CANDIDATE" -- claude-plugin/skills/operate
mkdir -p target/scratch
python3 -IB "$runner" controls >target/scratch/controls.json
python3 -IB "$runner" prepare --base "$BASE" --candidate "$CANDIDATE" --out target/scratch/media
tar -tf target/scratch/media/inputs.tar
shasum -a 256 target/scratch/media/inputs.tar
```

Keep archive, snapshot and harness SHA-256 values independently. Inspect
the allowlisted files and skills.json before transfer. No Git objects,
author metadata, host paths or plans are needed. Prepare twice in fresh
directories and compare bytes. A snapshot binds bytes to the operator's
review of the source commits. It cannot prove their provenance by itself.

## Dedicated machine

For each CLI use a fresh private directory under target/scratch. Require
a trusted standalone qemu-system-aarch64, a direct-boot Linux Image with
virtio PCI, block, ext4, SquashFS and namespaces built in, a pristine
standalone raw ext4 Linux root (16 GiB maximum, no partitions), the
agent.squashfs image and inputs.tar. Record exact versions, sizes and
hashes against the owner's independent inventory. Reject links, backing
chains, mutable shared disks and unreviewed tools. The owner verifies
the SHA-256 of agent.squashfs before each boot against the profile.
Keep prerequisites immutable throughout. Copy only the clean root disk
to a new run.raw. Never reuse it across CLI plans.

The appliance must already have an isolated owner console and a separate
unprivileged supervisor with a private working directory, Python 3.10+,
git, bash, jq, a trusted PATH and non-setuid /usr/bin/bwrap. Require
a cgroup v2 leaf with explicit cpu.max at most 400000 per 100000,
memory.max at most 12884901888 and pids.max at most 256. No swap,
other writable disks, external devices, personal services, automounts,
guest agents, shared folders, forwarding, integrations or credentials.
Only loopback may exist. Require the appliance to mount /dev/vdb
directly at /opt/pefleet-trial/root read-only without submounts and
to make the read-only input bytes available to the supervisor. No raw
disk access for the supervisor. Check the [image and owner requirements](../README.md#before-collection).

Example owner boot from that directory with the verified executable in
QEMU. Check the [options](https://www.qemu.org/docs/master/system/invocation.html)
and [virt board](https://www.qemu.org/docs/master/system/arm/virt.html)
against the installed version. Use the emulated serial console only for
appliance administration. Never launch agents on a terminal. No monitor,
NIC, host sockets, shared filesystem, USB passthrough or clipboard.

```sh
env -i PATH=/usr/bin:/bin "$QEMU" -no-user-config -nodefaults -no-reboot \
  -machine virt,accel=hvf -cpu host -smp 4 -m 16384 -nic none \
  -display none -monitor none -serial stdio -kernel Image \
  -append 'root=/dev/vda rw rootwait console=ttyAMA0' \
  -drive if=none,id=os,format=raw,file=run.raw \
  -device virtio-blk-pci,drive=os,addr=0x2 \
  -drive if=none,id=agent,format=raw,file=agent.squashfs,readonly=on \
  -device virtio-blk-pci,drive=agent,addr=0x3 \
  -drive if=none,id=input,format=raw,file=inputs.tar,readonly=on \
  -device virtio-blk-pci,drive=input,addr=0x4
```

Verify actual device assignments, read-only flags, resource enforcement
and absence of host connections independently. Do not relax the checks
if boot, isolation or offline inference is unavailable. The appliance
owner must verify that the pinned binary works with the exact argv in
collect.py, an empty home, cleared environment and an isolated network
namespace. Require pinned weights and provider configuration completely
inside the immutable image. A model name does not start a server. No
outside localhost, auth token, proxy, cloud fallback or permission override.
Require prior sanitized calibration of native tool starts, refusals,
results and termination for that exact build. Treat missing evidence as
unsupported and record the specific dependency for each CLI.

## In Linux

From a fresh private directory, verify the length and SHA-256 of the
input bytes from /dev/vdc against the Mac copy before extracting the tar
as the supervisor. Use the same runner, BASE and CANDIDATE values above,
the independently kept SNAPSHOT digest and CLI set to codex or claude.
Run commands via the appliance's noninteractive supervisor with no
controlling terminal, closed stdin and private output.

```sh
mkdir -p target/scratch
python3 -IB "$runner" controls >target/scratch/controls.json
out=target/scratch/pair
python3 -IB "$runner" plan --snapshot "$SNAPSHOT" --base "$BASE" \
  --candidate "$CANDIDATE" --cli "$CLI" --out "$out"
```

Check all 12 cells, harness, revision hashes and alternating order in
plan.json. Keep the printed PLAN digest separately. The owner must now
attest this exact plan using the existing root-owned profile process
described in the guide. No automatic approval. Stay on the original
filesystem and directory. Replacing either invalidates collection.

For CELL from 0 through 11 in order, first run

```sh
python3 -IB "$runner" preflight --out "$out" --digest "$PLAN" --cell "$CELL"
```

Only proceed on pass and independent owner verification. This runs
controls and the confined probe, never the CLI. It checks the mount,
interfaces, cgroup, profile, executable presence, read-only paths, empty
home and temporary directory, hidden marker and synthetic socket.
It cannot certify image contents, provider behavior or physical isolation.
Then [collect and replay](../README.md#collect-and-replay) that cell.
Record each result even on failure. Stop on missing evidence or unsafe
conditions. A failed probe leaves no claim. Keep interrupted claims,
avoid simultaneous collectors and use a fresh plan for a retry.

Review only sanitized plan.json, numbered .started, .json and .digest
files against the schemas in run.py and collect.py including nested fields.
Reject unexpected files, text, identifiers or raw output. Return only
reviewed bytes through the owner's offline export process. Keep hashes
separately. Check them on the Mac before replay and compare with the same
harness under target/scratch. Report each failure, gap and unrun cell
separately. Record prose review as pending if unavailable. After verifying
the return, shut down the dedicated VM and discard only its own disposable
disk and scratch copies. Never mount the guest filesystem on the Mac.
