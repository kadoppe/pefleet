# Can a card still fit after a push?

**Stop here for this rule.** The existing Rust test detects a reversed comparison.
One extra example exposes the stale result directly. Setup stopped before verification,
so there is no evidence yet that a proof would repay maintaining a separate Rust
toolchain, Verus annotations and contracts as the stop and comparison rules evolve.

## What would have to be proved

At [79f87ae8](https://github.com/kadoppe/pefleet/tree/79f87ae82e6f118806592d5ff8d96800521e4ada),
take a goal card and its corresponding goal at the same active stop
(the card has a stop and `Stop::holds_for` succeeds). For **every** pair of
known, unequal reviewed and current commit IDs, [Card::fit](../crates/pefleet-kernel/src/cards.rs)
must return `Fit::Changed`, never `Fit::Now`, whatever the file evidence.
Only equality matters for IDs. Fit grants no permission to land.

By inspection, a missing goal or stop or a different stop gives `Over` first.
Even a later visit to the same gate can be a different stop. At a matching stop,
a current `None` contributes no difference for that field. A present empty string
means known absence. Missing stored evidence defaults to that empty string, so a
nonempty tip can still trigger `Changed`. Files can independently trigger it too.
Otherwise the result is `Now`, even when current evidence is unavailable.

## What the Rust test caught

Use fresh local clones of the revision under `target/scratch/`, a shared scratch
`CARGO_TARGET_DIR` and Rust/Cargo 1.100.1 on macOS arm64. In each run
`cargo test --locked -p pefleet-kernel --test spec card_data -- --exact`.
[card_data](../crates/pefleet-kernel/tests/spec.rs) checks all [fits rows](cards.json)
including a later stop, unknown evidence, files alone and a card written ahead.

1. Unmodified, one test passed in 48 s including compilation.
2. Duplicate “another commit” in `fits`, rename it “another commit with unknown files”
   and omit only its `files` key. This keeps the stored f1 and changes c1 to c2
   at review since 900. One test passed in 12 s.
3. Keep that row and replace only `now != then.as_deref().unwrap_or_default()`
   with `now == then.as_deref().unwrap_or_default()` in the shared closure.
   The test failed as expected in 70 s. Seven existing rows reported unexpected
   `Changed` results. The original “another commit” still passed because equal
   files now triggered `Changed`. Only the added row exposed `Now` for c2.

## Where the proof attempt stopped

Allow about two minutes for the readiness checks in this trial. With private
scratch homes and no rustup on PATH, unpack the official arm64 archives below
after checking SHA-256 against each GitHub release API asset digest. Both matched.
This trusts GitHub and the publishers. No independent signature check was made.

- [PDD Kit 0.0.14](https://github.com/githubnext/pdd-kit/releases/tag/0.0.14)
  (66920889, darwin-arm64.tar.gz). I used the bundled Verus in-place guide to
  scope the contract. From the clone, with KIT pointing to the unpacked kit,
  `PDD_KIT_OFFLINE=1 node "$KIT/packages/core/bin/pdd-kit.mjs" tool verus knowledge crates/pefleet-kernel/src/cards.rs`
  on Node 26.15.1 could not resolve `@githubnext/pdd-kit-natives` in the raw
  archive. This says nothing about an installed plugin.
- [Verus 0.2026.12.13.c2ee748](https://github.com/verus-lang/verus/releases/tag/release/0.2026.12.13.c2ee748)
  (c2ee7483, arm64-macos.zip, bundled Z3 4.16.0). After a connection reset,
  the one correction fetched the same asset through GitHub's release assets API
  (879689728, Accept header `application/octet-stream`). Run the unpacked
  `verus --version`. It exited 128 because rustup was absent despite Homebrew
  Rust matching the [required version](https://github.com/verus-lang/verus/blob/c2ee7483d80a0141c54b29955b53c1b4f8774bf6/rust-toolchain.toml).

**Nothing was proved.** No direct or model obligation reached Verus. Whether it
can check this body remains open. A direct trial would need crate verification
enabled, matching vstd and the real method inside `verus!` with a conditional
postcondition. A proof would depend on the specifications, verifier and solver.
A model would additionally require checking correspondence after edits.
Neither this test nor the proposed contract establishes correct evidence
collection, stop construction or enforcement of approvals.
