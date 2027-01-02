"""Prepare blind packets and seal answers before releasing synthetic evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]
import blind
from scoring import GRADES, RULES, SIDES, blank, compare, keys, normalize, require, unique, validate
from workflows import SOURCES, ROOT, digest, fixture, language_options

FIELDS = ("title", "about", "decide", "unsure")
# Pin the synthetic inputs. Translation sign-off is separate.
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


def inputs(args):
    english = load(HERE / "cases.v1.json")
    local = None
    translations = []
    held = english
    if args.language == "ja":
        for path in (args.fixture_file, args.suite_file):
            require(path and path.is_absolute() and not path.resolve().is_relative_to(ROOT),
                    "Use external synthetic Japanese files")
            load(path, 65536)
            translations.append(hashlib.sha256(path.read_bytes()).hexdigest())
        require(translations == JAPANESE, "Translation changed or unrecognized")
        local = fixture("ja", args.fixture_file)
        raw = args.suite_file.read_bytes()
        held = json.loads(raw, object_pairs_hook=unique)
        require([local["sha256"], hashlib.sha256(raw).hexdigest()]
                == translations, "Translation changed")
    else:
        require(not args.fixture_file and not args.suite_file, "Unexpected translation")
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


def prepare(args):
    cases, translations = inputs(args)
    mapping = [{}, {}]
    for name in cases:
        swap = secrets.randbelow(2)
        for i in range(2):
            mapping[i][secrets.token_hex(12)] = [name, bool(swap ^ i)]
    manifest = dict(language=args.language, translations=translations, suite=seal(cases),
                    files=version(), rubric=RULES["version"], mapping=mapping,
                    revision=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=HERE,
                                                     timeout=10, text=True).strip())
    args.out.mkdir()
    receipt = save(args.out / "manifest.json", manifest)
    distribute(args.out, manifest, cases, "blind")
    return dict(manifest=receipt, rank=None, model="not_run", human="pending")


def display(case, swap, stage):
    result = dict(format=case["format"], A=case["B" if swap else "A"],
                  B=case["A" if swap else "B"])
    if stage == "evidence":
        result["sources"] = case["sources"]
    return result


def distribute(out, manifest, cases, stage):
    for i, mapping in enumerate(manifest["mapping"]):
        questions = {}
        for token, (name, swap) in sorted(mapping.items()):
            form = {side: blank(stage) for side in SIDES}
            if stage == "blind":
                form.update(vote=None, reason=None)
            questions[token] = dict(display(cases[name], swap, stage), answer=form)
        save(out / f"{stage}-{i}.json", dict(language=manifest["language"], axes=RULES["axes"],
             instructions=RULES[stage], independent=False, questions=questions))


def check(manifest, cases, stage, packets, origin="reader"):
    require(len(packets) == 2, "Both orders required")
    for mapping, packet in zip(manifest["mapping"], packets):
        keys(packet, ("language", "axes", "instructions", "independent", "questions"))
        require(packet["independent"] is (origin == "reader") and packet["language"] == manifest["language"]
                and packet["axes"] == RULES["axes"] and packet["instructions"] == RULES[stage],
                "Confirm independent reading and preserve instructions")
        questions = packet["questions"]
        keys(questions, mapping)
        for token, (name, swap) in mapping.items():
            item = questions[token]
            case = display(cases[name], swap, stage)
            try:
                keys(item, [*case, "answer"])
                require(all(item[k] == v for k, v in case.items()), "Changed prompt")
                validate(stage, case, item["answer"])
            except ValueError as error:
                raise ValueError(f"{token}: {error}") from error


def read_forms(out, manifest, cases, stage):
    if stage == "evidence":
        out = out / "evidence"
    packets = [load(out / f"{stage}-{i}.json") for i in range(2)]
    check(manifest, cases, stage, packets)
    return packets


def frozen(args, manifest, cases):
    snapshot = load(args.out / "frozen.json")
    require(snapshot["manifest"] == args.manifest and seal(snapshot) == args.frozen,
            "Wrong freeze receipt")
    require(snapshot["packets"] == read_forms(args.out, manifest, cases, "blind"),
            "Reading changed after freeze")
    return snapshot["packets"]


def collect(manifest, packets):
    rows = {}
    for i, mapping in enumerate(manifest["mapping"]):
        for token, (name, swap) in mapping.items():
            rows.setdefault(name, []).append({
                stage: normalize(packets[stage][i]["questions"][token]["answer"], swap)
                for stage in GRADES})
    return rows


def validate_mapping(mapping, cases):
    require(type(mapping) is list and len(mapping) == 2, "Need two orders")
    first = {}
    for index, group in enumerate(mapping):
        require(type(group) is dict and len(group) == len(cases), "Incomplete assignment")
        for token, (name, swap) in group.items():
            require(len(token) == 24 and name in cases and type(swap) is bool,
                    "Unknown assignment")
            if index == 0:
                first[name] = swap
            else:
                require(token not in mapping[0] and first[name] != swap, "Missing reversal")
        require({name for name, _ in group.values()} == cases.keys(), "Repeated case")


def execute(args):
    from local import infer
    if args.command == "controls":
        from checks import exercise
        return exercise(sys.modules[__name__], args)
    if args.command == "prepare":
        return prepare(args)
    manifest = load(args.out / "manifest.json")
    cases, translations = inputs(args)
    require(seal(manifest) == args.manifest and manifest["suite"] == seal(cases)
            and manifest["language"] == args.language and manifest["translations"] == translations
            and manifest["files"] == version(), "Wrong manifest, harness or inputs")
    validate_mapping(manifest["mapping"], cases)
    if args.language == "ja" and args.command in ("model", "report"):
        require(args.translation_checked, "Have a bilingual reader verify the translation first")
    if args.command == "model":
        return infer(args, manifest, cases, display, save, seal)
    if args.command == "freeze":
        packets = read_forms(args.out, manifest, cases, "blind")
        return dict(frozen=save(args.out / "frozen.json", dict(manifest=args.manifest, packets=packets)))
    blind_forms = frozen(args, manifest, cases)
    if args.command == "evidence":
        with tempfile.TemporaryDirectory(dir=args.out) as tmp:
            staged = Path(tmp) / "packets"
            staged.mkdir()
            distribute(staged, manifest, cases, "evidence")
            staged.rename(args.out / "evidence")
        return dict(human="awaiting evidence")
    evidence = read_forms(args.out, manifest, cases, "evidence")
    model = load(args.out / "model.json")
    require(seal(model) == args.model_receipt and model["manifest"] == args.manifest
            and model["provider"] == "llama-cpp" and model["freeze"] == seal(model["blind"])
            and model["blind"] == load(args.out / "model-blind.json"),
            "Wrong model receipt")
    for stage in GRADES:
        check(manifest, cases, stage, model[stage], "model")
    human = collect(manifest, dict(blind=blind_forms, evidence=evidence))
    machine = collect(manifest, model)
    rows = {name: dict(reference=human[name], model=machine[name]) for name in cases}
    result = compare(cases, rows)
    result.update(language=args.language, revision=manifest["revision"], rubric=RULES["version"],
                  minimum=RULES["minimum"], translations=translations,
                  manifest=args.manifest, frozen=args.frozen, model_receipt=args.model_receipt,
                  evidence=seal(evidence), normalized=rows, mapping=manifest["mapping"],
                  settings=model["settings"], reviewed=True)
    save(args.out / "report.json", result)
    return {k: result[k] for k in ("language", "revision", "calibrated", "blockers", "below", "rank")}


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("controls", "prepare", "freeze", "evidence", "model", "report"):
        p = commands.add_parser(command)
        language_options(p)
        p.add_argument("--suite-file", type=Path)
        if command != "controls":
            p.add_argument("--out", type=Path, required=True)
        if command not in ("controls", "prepare"):
            p.add_argument("--manifest", required=True)
        if command in ("evidence", "report"):
            p.add_argument("--frozen", required=True)
        if command in ("model", "report"):
            p.add_argument("--translation-checked", action="store_true")
        if command == "model":
            p.add_argument("--provider", choices=["llama-cpp"], required=True)
            p.add_argument("--model", type=Path, required=True)
            p.add_argument("--sha256", required=True)
            p.add_argument("--isolated", action="store_true", required=True)
        if command == "report":
            p.add_argument("--model-receipt", required=True)
            p.add_argument("--reviewed", action="store_true", required=True)
    args = parser.parse_args()
    try:
        if args.command != "controls":
            require(args.out.is_absolute() and not args.out.resolve().is_relative_to(ROOT),
                    "Use a fresh absolute directory outside the checkout")
        print(json.dumps(execute(args)))
    except (ValueError, OSError, KeyError, TypeError, subprocess.SubprocessError) as error:
        sys.exit(json.dumps(dict(invalid=str(error) if type(error) is ValueError else
                                 type(error).__name__, rank=None)))


if __name__ == "__main__":
    main()
