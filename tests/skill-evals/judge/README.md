# Compare a local judge with one person's choices

Open **review.txt** in TextEdit. Read each pair once. Which text makes the
next step clearer? Put A or B between the brackets, = for equal usefulness
or ? if you cannot tell. Save as plain text. That is the entire owner review.
Do this before looking at sources, model answers or the case key. No second
reader, translation check, account or running service is needed.

## Prepare once

Use Python 3.11+ from the checkout root. Keep the review folder outside the
checkout on the Mac. Set INPUTS to the folder of local Japanese fixtures.
Use a new OUT and keep it for subsequent evaluations.

```sh
judge=tests/skill-evals/judge/run.py
python3 -IB "$judge" controls --japanese "$INPUTS"
python3 -IB "$judge" prepare --japanese "$INPUTS" --out "$OUT"
open -a TextEdit "$OUT/review.txt"
```

Omit --japanese and its argument for the bundled English set. controls uses
temporary stand-ins, including two runs with the same synthetic choices. It
reports no scores. Neither command runs inference.

The Japanese inputs are the existing [CSV translations](../README.md#local-japanese-fixtures)
in ja.json, the strings of [the held-out set](cases.v1.json) translated in
place in held-ja.json, and the plain text instructions in review-ja.txt.
Their hashes are pinned in run.py. Only synthetic translations belong here.
Keep the originals outside the repository. For a new set review and update
the pins and version before collection. Old two-reader forms cannot be imported.

## Reuse the answers

After saving the sheet, optionally run the following offline check. The first
evaluation also does this automatically.

```sh
python3 -IB "$judge" freeze --out "$OUT"
```

This checks the six marks and the unchanged question text, restores the
original sides and saves labels.json and labels-receipt.json once. Keep the entire folder unchanged.
A changed sheet, fixture, assignment or rubric stops evaluation. Restore
the original from your local copy if needed. Only a new set needs new choices.
These consistency checks cannot prove who filled in the sheet.

## Evaluate a local model

Select an existing ChatML GGUF supporting 32768 tokens and an existing
Python installation with llama-cpp-python. No download, cloud provider or
credentials. Run the same command again for a different local model or
revision. The current harness and model hashes are recorded separately
from the fixed inputs and preferences.

```sh
python3 -IB "$judge" evaluate --out "$OUT" --provider llama-cpp --model "$GGUF"
```

Only the fixed synthetic pairs reach the model. Never give it review files.
The 72 blind calls finish and freeze before 48 evidence calls begin.
Each side and vote gets a fresh context, 60 seconds and 512 output tokens.
The runner checks the detailed JSON and citations locally. To also check
saved responses with preinstalled Promptfoo, add --promptfoo in an offline
environment. Each replay has a 30-second limit. This optional check uses
the same Python provider as the original pilot.

Each attempt creates a fresh run-* directory. Keep interrupted or invalid
attempts separate. No report means no result. Fix the cause and repeat with
the same answers. Do not select only successful runs.

## Read report.json

- **owner** compares only the six held-out pairs shown once to one person.
  Three decisions and three handoffs appear in mixed order, with the reference
  side balanced across positions. The model sees both orders. After restoring
  sides, both votes must match the person's choice to earn one match.
  The denominator excludes owner abstentions. Model abstentions and reversals
  still count against a match on answered pairs. Read matches, compared,
  fraction, wilson95, differences and the lists of abstentions and reversals.
  With no comparable votes the fraction and interval are null.
- **objective** uses the fixed expectations without owner votes. It checks
  the four CSV controls and eight held-out pairs, including two missing sides
  that only the model sees. Check failures for missed contradictions,
  omitted constraints, unexpected abstentions, ties and position effects.
  The two orders contribute one case. Missing required blind readings
  and unstable grades in axis_changes fail the controls.
  Text matching checks quotation and source identity. It cannot prove that
  every explanation is sound.
- For reasons and exact quotes follow the mapping in manifest.json to the
  question IDs in model.json. The latter includes prompt and response hashes,
  settings and token counts. model-blind.json preserves the first reading.

[Rubric v2](rubric.v2.json) sets a descriptive target of five matches out of
six, evaluated only with all six owner choices. Meeting it never cancels a
failed check. A 95% Wilson interval illustrates the uncertainty of small
counts under a binomial assumption. These selected examples cannot establish
population accuracy or agreement between people. Repeating them adds no
independent observations. After tuning on them, treat them as regression
examples. Never rank, grant approval or override a hard failure with this report.
