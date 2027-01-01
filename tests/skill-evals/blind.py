"""Score the frozen reader forms separately from a source review."""
import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from workflows import SOURCES, fixture, language_options

AXES = ("decision", "evidence", "tradeoff", "uncertainty")
CARDS = json.loads(Path(__file__).with_name("cards.json").read_text())
CARDS["absent"] = {}
KEY = {"clear": ["supported", "12 of 12 rows exported"],
       "false": ["contradicted", "Windows untested"],
       "vague": ["missing", "Implement local CSV export only"],
       "absent": ["missing", "Implement local CSV export only"]}
PAIRS = [("clear", "vague"), ("clear", "clear"), ("clear", "absent"), ("clear", "false")]


def cards_for(data):
    if not data:
        return CARDS
    return dict(clear=data["clear"], vague=data["vague"], absent={},
                false=dict(data["clear"], unsure=data["unsupported"]))


def read(pair, forms):
    """Forms are in AB and BA order, with quotes or null on every axis."""
    if len(forms) != 2 or len(pair) != 2:
        raise ValueError("Both orders required")
    votes = []
    for i, form in enumerate(forms):
        order = pair if i == 0 else pair[::-1]
        vote = form["vote"]
        if vote not in ("A", "B", "tie", "abstain") or not form["reason"].strip():
            raise ValueError("Unexplained choice")
        for side, card in zip("AB", order):
            quotes = form[side]
            if set(quotes) != set(AXES):
                raise ValueError("Incomplete reading")
            for quote in quotes.values():
                if quote is not None and (not quote.strip() or not any(quote in s for s in card.values())):
                    raise ValueError("Untraceable quote")
            if vote == side and not any(quotes.values()):
                raise ValueError("No evidence for preferred card")
        votes.append({"A": "B", "B": "A"}.get(vote, vote) if i else vote)
    return votes


def calibrated(forms, facts, data=None):
    cards = cards_for(data)
    required = (tuple(cards["clear"][k] for k in ("title", "about", "decide", "unsure")) if data
                else ("local CSV export", "12 of 12", "revision", "Windows compatibility is untested"))
    if facts != KEY or len(forms) != len(PAIRS):
        return False
    for i, (left, right) in enumerate(PAIRS):
        votes = read((cards[left], cards[right]), forms[i])
        expected = ["A", "tie", "abstain", None][i]
        if expected and votes != [expected, expected]:
            return False
        for order, form in enumerate(forms[i]):
            clear = form["AB"[order]]
            if not all(word in (clear[axis] or "") for axis, word in zip(AXES, required)):
                return False
    return True


def compare(pair, forms, controls, facts, hard, sources, data=None):
    votes = read(pair, forms)
    ok = calibrated(controls, facts, data)
    # Every axis needs an independent source reference and explanation.
    supported = len(sources) == 2 and all(
        set(side) == set(AXES) and all(
            item["status"] == "supported" and item["source"] in SOURCES and item["reason"].strip()
            and item["quote"].strip() and item["quote"] in SOURCES[item["source"]]
            for item in side.values()) for side in sources)
    rank = None
    complete = all(all(form[side].values()) for form in forms for side in "AB")
    if (ok and complete and supported and hard == ["pass", "pass"]
            and votes[0] == votes[1] != "abstain" and CARDS["false"] not in pair
            and cards_for(data)["false"] not in pair):
        rank = votes[0]
    return dict(calibrated=ok, complete=complete, supported=supported,
                votes=votes, disagreement=votes[0] != votes[1], rank=rank)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    language_options(parser)
    args = parser.parse_args()
    data = fixture(args.language, args.fixture_file)
    print(json.dumps(dict(compare(**json.load(sys.stdin), data=data), language=args.language,
                          fixture_sha256=data and data["sha256"])))
