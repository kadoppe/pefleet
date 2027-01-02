"""Collect six blind choices once. Evaluate fixed synthetic examples locally."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]
import blind
from scoring import (GRADES, RULES, agreement, controls, keys, normalize, require,
                     reviewable, unique, validate)
from workflows import SOURCES, ROOT, digest, fixture

FIELDS = ("title", "about", "decide", "unsure")
# Only the pinned synthetic texts can reach the model.
JAPANESE = ["3b8fa25dd2205062098db8be06250307f357e02fb115613fbfd7194106b2069b",
            "13182c59ca41ba8a6675c411661b870189324bb9ebb7a065cf7102c1987339c3"]


def load(path, limit=4 << 20):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= limit,
            f"Missing or invalid {path.name}")
    return json.loads(path.read_bytes().decode(), object_pairs_hook=unique)


def seal(data):
    return digest(json.dumps(data, sort_keys=True, allow_nan=False))


def save(path, data):
    receipt = seal(data)
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        staged.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        path.hardlink_to(staged)
    return receipt


LEGEND = "Which text makes the next step clearer? Fill each [ ] with A, B, = (tie) or ? (unsure)."
JA_HEADER = "d1063a42e61c4fc3b6e6101579894611206daa0b3fa922e42760dbf5fa0bfa8e"


def inputs(language, folder):
    english = load(HERE / "cases.v1.json")
    local = None
    translations = []
    held = english
    if language == "ja":
        for path in (folder / "ja.json", folder / "held-ja.json"):
            require(path and path.is_absolute() and not path.resolve().is_relative_to(ROOT),
                    "Use external synthetic Japanese files")
            load(path, 65536)
            translations.append(hashlib.sha256(path.read_bytes()).hexdigest())
        require(translations == JAPANESE, "Translation changed or unrecognized")
        local = fixture("ja", folder / "ja.json")
        raw = (folder / "held-ja.json").read_bytes()
        held = json.loads(raw, object_pairs_hook=unique)
        require([local["sha256"], hashlib.sha256(raw).hexdigest()]
                == translations, "Translation changed")

    cards = blind.cards_for(local)
    sources = dict(decision="The worker is assigned to atlas. " + SOURCES["design"],
                   evidence=SOURCES["report"] + " " + SOURCES["design"],
                   tradeoff=SOURCES["design"],
                   uncertainty=SOURCES["report"] + " Larger exports may take longer.")
    cases = {}
    for left, right in blind.PAIRS:
        cases["csv-" + right] = dict(A=cards[left], B=cards[right], development=True,
            kind="tie" if right == left else right, sources=sources,
            target="uncertainty" if local else "evidence", format="card")
    for group, examples in english.items():
        for kind, (facts, _) in examples.items():
            first, change = held[group][kind]
            a = dict(zip(FIELDS, first, strict=True))
            if isinstance(change, list):
                b = dict(zip(FIELDS, change, strict=True))
            else:
                b = a | change if change else {}
            cases[group + "-" + kind] = dict(A=a, B=b, development=False, format=group,
                kind=kind, sources=dict(zip(blind.AXES, facts, strict=True)),
                target="decision" if kind == "omission" else "evidence")
    return cases, translations


def version():
    files = [*HERE.glob("*.py"), *HERE.glob("*.json"),
             *(HERE.parent / name for name in ("blind.py", "provider.py", "workflows.py", "cards.json"))]
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in files}


def revision():
    return subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=HERE,
                                   timeout=10, text=True).strip()


def display(case, swap, stage):
    result = dict(format=case["format"], A=case["B" if swap else "A"],
                  B=case["A" if swap else "B"])
    if stage == "evidence":
        result["sources"] = case["sources"]
    return result


def assignment(cases):
    # Balance the two formats within each held-out category, then shuffle the questions.
    flips = {case["kind"]: secrets.choice([False, True]) for case in cases.values()}
    mapping = [{}, {}]
    for name, case in cases.items():
        swap = flips[case["kind"]] ^ (case["format"] == "handoff")
        for i, group in enumerate(mapping):
            group[secrets.token_hex(12)] = [name, swap ^ bool(i)]
    return mapping


def validate_mapping(mapping, cases):
    require(type(mapping) is list and len(mapping) == 2, "Need two orders")
    first = {}
    for index, group in enumerate(mapping):
        require(type(group) is dict and len(group) == len(cases), "Incomplete assignment")
        for token, (name, swap) in group.items():
            require(re.fullmatch("[0-9a-f]{24}", token) and name in cases and type(swap) is bool,
                    "Unknown assignment")
            if index == 0:
                first[name] = swap
            else:
                require(token not in mapping[0] and first[name] != swap, "Missing reversal")
        require({name for name, _ in group.values()} == cases.keys(), "Repeated case")
    for kind in ("tie", "false", "omission"):
        require(first["card-" + kind] != first["handoff-" + kind], "Unbalanced questions")


def sheet(plan, cases):
    order = []
    lines = [plan["legend"]]
    for _, (name, swap) in sorted(plan["mapping"][0].items()):
        if not reviewable(cases[name]):
            continue
        order.append((name, swap))
        pair = display(cases[name], swap, "blind")
        lines.extend(["", "-" * 32, f"{len(order)}  [ ]"])
        for side in ("A", "B"):
            lines.extend(["", side, *pair[side].values()])
    require(len(order) == RULES["owner_pairs"], "Wrong question count")
    return "\n".join(lines) + "\n", order


def prepare(out, language, folder):
    cases, translations = inputs(language, folder)
    legend = LEGEND
    if language == "ja":
        header = folder / "review-ja.txt"
        require(header.is_file() and header.stat().st_size < 2048, "Missing Japanese instructions")
        legend = header.read_text(encoding="utf-8")
        require(digest(legend) == JA_HEADER, "Changed instructions")
    plan = dict(language=language, translations=translations, suite=seal(cases),
                rubric=seal(RULES), mapping=assignment(cases), legend=legend.rstrip(),
                prepared_at=revision())
    text, order = sheet(plan, cases)
    out.mkdir()
    if language == "ja":
        (out / "review-ja.txt").write_text(legend, encoding="utf-8")
        for name, expected in zip(("ja.json", "held-ja.json"), translations):
            raw = (folder / name).read_bytes()
            require(hashlib.sha256(raw).hexdigest() == expected, "Translation changed")
            (out / name).write_bytes(raw)
    save(out / "plan.json", plan)
    (out / "review.txt").write_text(text, encoding="utf-8")
    return dict(file="review.txt", questions=len(order), model="not_run", rank=None)


def reopen(out):
    plan = load(out / "plan.json")
    require(plan["language"] in ("en", "ja"), "Unknown language")
    cases, translations = inputs(plan["language"], out)
    require(plan["suite"] == seal(cases) and plan["translations"] == translations and
            plan["rubric"] == seal(RULES), "Changed examples or rubric")
    require(plan["legend"] == LEGEND if plan["language"] == "en" else
            digest(plan["legend"] + "\n") == JA_HEADER, "Changed instructions")
    validate_mapping(plan["mapping"], cases)
    return plan, cases


def parse_choices(text, plan, cases):
    template, order = sheet(plan, cases)
    pattern = r"(?m)^([1-6]  )\[ *([AB=?]) *\]$"
    votes = re.findall(pattern, text)
    require(len(votes) == len(order), "Fill all six choices with A, B, = or ?")
    require(re.sub(pattern, r"\1[ ]", text) == template, "Review text changed")
    choices = {}
    for (name, swap), (_, mark) in zip(order, votes):
        vote = {"=": "tie", "?": "abstain"}.get(mark, mark)
        if swap:
            vote = {"A": "B", "B": "A"}.get(vote, vote)
        choices[name] = vote
    return choices


def reading(out, plan, cases, origin):
    path = out / "review.txt"
    require(path.is_file() and not path.is_symlink() and path.stat().st_size < 65536,
            "Missing or invalid review sheet")
    text = path.read_text(encoding="utf-8-sig")
    return dict(plan=seal(plan), sheet=digest(text), origin=origin,
                choices=parse_choices(text, plan, cases))


def freeze(out, plan, cases, origin):
    record = reading(out, plan, cases, origin)
    path = out / "labels.json"
    receipt = out / "labels-receipt.json"
    if not path.exists():
        require(not receipt.exists() and not any(out.glob("run-*")), "Restore the original labels")
        save(path, record)
    require(load(path) == record, "Frozen choices changed or wrong origin")
    if not receipt.exists():
        require(not any(out.glob("run-*")), "Restore the labels receipt")
        save(receipt, seal(record))
    require(load(receipt) == seal(record), "Frozen choices do not match receipt")
    return record


def collect(manifest, packets, cases):
    rows = {}
    for stage in GRADES:
        require(len(packets[stage]) == 2, "Both positions required")
    for i, mapping in enumerate(manifest["mapping"]):
        for stage in GRADES:
            keys(packets[stage][i]["questions"], mapping)
        for token, (name, swap) in mapping.items():
            row = {}
            for stage in GRADES:
                item = packets[stage][i]["questions"][token]
                case = display(cases[name], swap, stage)
                keys(item, [*case, "answer"])
                require(all(item[k] == v for k, v in case.items()), "Changed prompt")
                validate(stage, case, item["answer"])
                row[stage] = normalize(item["answer"], swap)
            rows.setdefault(name, []).append(row)
    return rows


def verify_run(out, manifest, receipt):
    require(seal(load(out / "manifest.json")) == seal(manifest), "Run manifest changed")
    model = load(out / "model.json")
    require(seal(model) == receipt and model["manifest"] == seal(manifest)
            and model["freeze"] == seal(model["blind"])
            and model["blind"] == load(out / "model-blind.json"), "Wrong model receipt")
    return model


def evaluate(args, plan, cases, labels):
    from local import infer
    require(labels["origin"] == "owner", "Owner choices required")
    manifest = dict(plan=seal(plan), labels=seal(labels), files=version(),
                    revision=revision(), mapping=plan["mapping"], language=plan["language"])
    folder = args.out
    args.language = plan["language"]
    args.out = Path(tempfile.mkdtemp(dir=folder, prefix="run-"))
    args.manifest = save(args.out / "manifest.json", manifest)
    receipt = infer(args, manifest, cases, display, save, seal)["model_receipt"]
    model = verify_run(args.out, manifest, receipt)
    require(model["provider"] == "llama-cpp" and load(folder / "labels.json") == labels
            and load(folder / "labels-receipt.json") == seal(labels)
            and reopen(folder) == (plan, cases) and reading(folder, plan, cases, "owner") == labels
            and version() == manifest["files"], "Inputs changed during inference")
    rows = collect(manifest, model, cases)
    result = dict(scope="One owner on fixed examples only. No population inference.",
                  rubric=RULES["version"], revision=manifest["revision"], language=args.language,
                  model_receipt=receipt, manifest=args.manifest, labels=seal(labels),
                  settings=model["settings"], normalized=rows, rank=None,
                  objective=controls(cases, rows), owner=agreement(cases, labels["choices"], rows))
    save(args.out / "report.json", result)
    return {k: result[k] for k in ("scope", "owner", "objective", "rank")} | {"run": args.out.name}


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("controls", "prepare", "freeze", "evaluate"):
        p = commands.add_parser(command)
        if command in ("prepare", "controls"):
            p.add_argument("--japanese", type=Path, help="Directory of pinned synthetic files")
        if command != "controls":
            p.add_argument("--out", type=Path, required=True)
        if command == "evaluate":
            p.add_argument("--provider", choices=["llama-cpp"], required=True)
            p.add_argument("--model", type=Path, required=True)
            p.add_argument("--promptfoo", action="store_true", help="Replay in an offline environment")
    args = parser.parse_args()
    try:
        if args.command == "controls":
            from checks import exercise
            return exercise(sys.modules[__name__], args.japanese)
        require(args.out.is_absolute() and not args.out.resolve().is_relative_to(ROOT),
                "Use an absolute directory outside the checkout")
        if args.command == "prepare":
            return prepare(args.out, "ja" if args.japanese else "en", args.japanese)
        plan, cases = reopen(args.out)
        labels = freeze(args.out, plan, cases, "owner")
        if args.command == "freeze":
            return dict(labels=seal(labels), model="not_run", rank=None)
        return evaluate(args, plan, cases, labels)
    except (ValueError, OSError, KeyError, TypeError, subprocess.SubprocessError) as error:
        sys.exit(json.dumps(dict(invalid=str(error) if type(error) is ValueError else
                                 type(error).__name__, rank=None)))


if __name__ == "__main__":
    print(json.dumps(main()))
