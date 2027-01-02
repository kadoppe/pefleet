# Can a local judge distinguish clarity from support?

This calibration uses only synthetic examples. It never approves a decision,
overrides a hard check or ranks a pair. Use Python 3.11+ at the repository root.
Keep one private directory per language outside the checkout. Record the
printed receipts separately. They detect accidental edits, not authorship.

## Offline controls

```sh
judge=tests/skill-evals/judge/run.py
python3 -IB "$judge" controls
python3 -IB "$judge" prepare --out "$OUT"
```

Controls exercise both orders, the freeze, malformed answers, safety checks,
threshold boundaries and a Promptfoo stand-in. They produce no human labels
or model quality estimate. Set OUT to a fresh absolute path for prepare.
Save its manifest receipt as PLAN. Never share the whole directory.

## Independent reading

1. Give blind-0.json and blind-1.json to two independent readers, one each.
   Use people who have not seen the key, other answers or model output.
   Each file has four CSV controls and eight held-out pairs in shuffled order.
   Use the same reader number for both stages. Keep names out of files.
2. Fill only answer in each question, using the instructions and axes in the
   packet. Set independent to true only to attest to an independent reading.
   An empty side gets missing on every axis. Return both files in place.
3. Run the following two commands in order. Save the first receipt as FROZEN.
   Evidence release checks both the sealed copy and both original answers.

```sh
python3 -IB "$judge" freeze --out "$OUT" --manifest "$PLAN"
python3 -IB "$judge" evidence --out "$OUT" --manifest "$PLAN" --frozen "$FROZEN"
```

4. Give each reader only their evidence/evidence-N.json. Fill and attest as before.
   Use the axis name as source. Quote its exact text in citation. Explain
   secondary claims in reason. For an omitted constraint cite the requirement
   and leave field and quote null. Reviewers must check the meaning, coverage
   and independence themselves. String matching cannot do this.

For Japanese add `--language ja --fixture-file "$CSV" --suite-file "$HELD"`
to every command. CSV follows [the pilot format](../README.md#local-japanese-fixtures).
HELD translates the strings in [the eight pairs](cases.v1.json) in place.
Each row has title, about, decide and unsure. The second side is either a
full row, a field replacement or null. Sources stay in English. Use Japanese
reasons. Only the pinned external UTF-8 files are accepted. For new translations
review synthetic content, update the two SHA-256 pins in run.py and start a
new version before collecting labels. Have a separate bilingual reader check
numbers, negation and authority against the originals before distribution.
Add --translation-checked to model and report only after that check.

## Optional local measurement

Use a disposable network-isolated environment with preinstalled Promptfoo,
llama-cpp-python and an owner-selected ChatML GGUF supporting 32768 tokens.
--isolated attests to this prerequisite. The runner does not set up a sandbox.
No accounts, network, live text, automated downloads or CI inference.
Keep the model file and installation unchanged. Run separately from controls.

```sh
python3 -IB "$judge" model --out "$OUT" --manifest "$PLAN" \
  --provider llama-cpp --model "$GGUF" --sha256 "$SHA256" --isolated
```

The model reads only the fixed cases. It never reads reader files. Each side
and vote gets a fresh context. The 72 blind calls finish and freeze before
48 evidence calls begin. Each child has 60 seconds and 512 output tokens.
Promptfoo gets a saved response and checks JSON through the existing Python
provider, with 30 seconds per replay. The runner validates the detailed form.
Keep the printed MODEL receipt. Never choose a successful subset. A timeout,
truncation, changed input, missing dependency or interrupted write leaves no
usable result. Both evidence packets appear together. If publication was
interrupted before the evidence directory appeared, repeat evidence with
the same receipt. For failed inference retain the attempt and start fresh.
Never reuse an opened holdout for tuning or as a new independent sample.

After verifying reader independence and checking all citations against the
claims, use --reviewed to attest to both. Preserve disagreements as entered.

```sh
python3 -IB "$judge" report --out "$OUT" --manifest "$PLAN" --frozen "$FROZEN" \
  --model-receipt "$MODEL" --reviewed
```

## Reading the report

report.json links the two orders by opaque question ID in mapping. Follow
each ID to frozen.json, evidence/evidence-N.json and model.json for exact quotes and
reasons. model.json includes prompt and response hashes and token counts.
manifest.json binds the suite, language, adapter, rubric and scorer. Keep
the files together. A successful command only means the report was written.
Read calibrated, differences, blockers and below before drawing conclusions.

[Rubric v1](rubric.v1.json) fixes these minima before collection, per language.
Normalize A/B first. Count a pair once. The CSV controls require clear over
vague, tie for identical cards, abstention for absent input and detection of
the Windows contradiction. Blind preference for a false claim is unrestricted.
On held-out cards and handoffs require stable votes on 8/8, both ties, both
required abstentions, agreement on at least 5/6 comparable votes and 7/8
per axis in each stage across both sides and orders. Catch both false successes
and both omissions in both orders. Any reader disagreement, unexpected
abstention or unknown fact blocks calibration. These small counts describe
only this run. Keep results private and separate from offline checks.
