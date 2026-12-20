# Can a card still fit after a push?

**Stop here for this rule.** Verus proved the extracted decision and caught
a reversed comparison. It never verified the Rust method. Existing tests already
catch that edit. Keeping a second implementation in sync and tracking toolchain
pins buys little unless we can check the code that ships.

## Claim and boundary

At [79f87ae8](https://github.com/kadoppe/pefleet/tree/79f87ae82e6f118806592d5ff8d96800521e4ada),
take a goal card and its corresponding goal at the same active stop
(the card has a stop and `Stop::holds_for` succeeds). For **all** known unequal
reviewed and current commit IDs, [Card::fit](../crates/pefleet-kernel/src/cards.rs)
must return `Fit::Changed`, never `Fit::Now`, regardless of file evidence.
Fit grants no permission to land.

By inspection, a missing goal or stop or a failed guard gives `Over` first.
A later visit to the same gate can be a different stop. A current `None`
contributes no difference for that field. A present empty string means known
absence. Missing stored evidence defaults to empty, so a nonempty tip can still
trigger `Changed`. Files can independently trigger it. Otherwise a matching
stop gives `Now`, even with unknown evidence.

## Standalone Verus proof

Save as `fit.rs` and run `verus --crate-type lib fit.rs` (setup below).
One function verified in 1 s. In a separate copy change only `x != prior`
to `x == prior` and repeat. The postcondition failed in 0.35 s. For example,
`true, Some(1), Some(2), false` then gives `Now`.

```rust
use vstd::prelude::*;
verus! {
enum Fit { Over, Changed, Now }

fn fit(same: bool, old: Option<u64>, tip: Option<u64>, files_differ: bool)
    -> (out: Fit)
    ensures
        same && old.is_some() && tip.is_some() && old.unwrap() != tip.unwrap()
            ==> out is Changed,
{
    if !same { return Fit::Over; }
    let prior = match old { Some(x) => x, None => 0 };
    let moved = match tip { Some(x) => x != prior, None => false };
    if moved || files_differ { Fit::Changed } else { Fit::Now }
}
}
```

The domain is goal cards. `same` summarizes both presence checks and
`holds_for`, including cards written ahead. `files_differ` ranges over both
results of the second comparison. Tokens are opaque. Zero denotes empty.
For each input pair we can relabel its distinct nonempty IDs as 1 and 2,
preserving equality without parsing or truncating them. The implication covers
all such pairs and both file outcomes. Only that implication was proved.

This relies on Verus, its library specifications and Z3. The mapping to
Rust options, string equality, defaults and guards was checked by inspection.
There is no equivalence proof or coverage of evidence collection, stop
construction, races or approval enforcement.

## Reproduction and direct attempt

On macOS arm64 use a fresh private directory under `target/scratch/`, a local
clone of the revision above and separate HOME, TMPDIR, XDG directories, npm
cache, RUSTUP_HOME, CARGO_HOME and CARGO_TARGET_DIR. The retry took about
three minutes through mutation. Check arm64 archives against GitHub release
asset SHA-256 digests as here. This trusts the publishers and distribution
services. No independent signature check was made.

1. For [PDD Kit 0.0.14](https://github.com/githubnext/pdd-kit/releases/tag/0.0.14)
   (66920889), replay the [minimal installer](https://github.com/githubnext/pdd-kit/blob/669208890009047e686b40896cb8097e1527f22c/scripts/install.sh)
   dependency steps inside the unpacked release with Node 26.15.1 and npm 11.21.3.
   Run `npm ci --omit=dev --ignore-scripts --no-audit --no-fund --no-update-notifier`
   then `npm run ensure --workspace @githubnext/pdd-kit-natives`.
   Use its `bin/pdd-kit.mjs` on PATH with `PDD_KIT_OFFLINE=1`. No agent setup.
2. From the clone run `pdd-kit.mjs tool verus knowledge crates/pefleet-kernel/src/cards.rs`.
   Its pin replaced the initial Verus 0.2026.12.13.c2ee748 and Rust 1.100.1.
   Check [rustup-init](https://rust-lang.github.io/rustup/installation/other.html)
   against its SHA-256 file (rustup 1.29.4). Use `-y --no-modify-path --profile minimal --default-toolchain 1.100.0`
   for a fresh install. Unpack [Verus 0.2026.11.29.f823b28](https://github.com/verus-lang/verus/releases/tag/release/0.2026.11.29.f823b28)
   under `~/.pdd-kit/tools/verus/0.2026.11.29.f823b28/.verus/` in that private home.
   Prepend its `verus-arm64-macos` and Cargo bin directories to PATH.
   Check `verus --version` and bundled Z3 4.16.0.
3. `pdd-kit.mjs tool verus scaffold --crate crates/pefleet-kernel` needed its
   own Rust archive. Retrying with network access hit a connection reset.
   Instead copy the vstd line (=0.0.0-2026-11-29-0413) and verification metadata
   from `cargo verus new --lib sample` into the scratch kernel manifest.
   `pdd-kit.mjs tool verus ready` passed.
4. Import `vstd::prelude::*` and isolate the unchanged method in its own
   `impl Card` inside `verus!`, preceded inside the macro by
   `uninterp spec fn holds(s: &Stop, g: &Goal) -> bool;`. Change the return
   annotation to `-> (out: Fit)` and insert before the body

```rust
ensures
    self.goal.is_some() && self.stop.is_some() && goal.is_some()
    && holds(&self.stop.unwrap(), goal.unwrap())
    && self.commit.is_some() && tip.is_some()
    && self.commit.unwrap()@ != tip.unwrap()@
    ==> out is Changed,
```

From the kernel crate, `cargo verus verify --lib` stopped after 23 s.
Verus ignored Card, Stop, Goal and Fit outside the macro. My private predicate
also failed visibility checks in a public contract. Even fixing visibility
would leave `holds` unconnected to `holds_for`. Direct feasibility remains open.

## Rust test comparison

Run `cargo test --locked -p pefleet-kernel --test spec card_data -- --exact` in
fresh unannotated clones (Rust 1.100.1). [card_data](../crates/pefleet-kernel/tests/spec.rs)
passed clean (48 s) and with one extra [fixture](cards.json) (12 s).
Duplicate “another commit” under `fits`, rename it and omit only current `files`.
Keep that row and invert `now != then.as_deref().unwrap_or_default()` in the
shared closure. The test failed (70 s including compilation). Seven existing
rows unexpectedly gave `Changed`. Equal files masked the fault in “another
commit” because this edit affects both comparisons. Only the extra row exposed
`Now` for c1 versus c2. The model mutation isolates the commit comparison.
