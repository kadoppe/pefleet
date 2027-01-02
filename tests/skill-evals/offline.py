"""Read only the synthetic captures from the Rust test."""
import json
import os
from pathlib import Path
import sys
import subprocess
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from workflows import ROOT, cases, control, report, digest, harness

inputs = cases(json.load(sys.stdin))
for key, case in sorted(inputs.items()):
    row = report(key, case, control(case))
    if "fail" in row["criteria"].values():
        raise ValueError(row)
    print(json.dumps(dict(row, run="fixture", model="not_run"), ensure_ascii=False))
if os.getenv("PEFLEET_EVAL_EXPORT") == "1":
    if os.getenv("PEFLEET_UNDER_TEST") or subprocess.check_output(["git", "status", "--porcelain"], timeout=5):
        raise ValueError("Export requires the clean checkout and its own build")
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True, timeout=5).strip()
    scratch = ROOT / "target/scratch"
    data = json.dumps(dict(revision=revision, harness=harness(), inputs=inputs), sort_keys=True)
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        out = Path(tmp) / "export"
        out.write_text(data)
        os.link(out, scratch / (revision + ".json"))
    print("Synthetic export", revision, digest(data))
