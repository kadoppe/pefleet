#!/usr/bin/env python3
# Check: the goal adds no TODO.
# pefleet-needs: python3
import os, subprocess, sys

# What has changed since the goal began. Unlike `git diff`, this does not depend on anybody's settings for git.
# With -M, a file with a new name is no new file, and with -a, git shows what it would only call binary.
command = ["git", "diff-index", "-p", "-M", "-a", os.environ["PEFLEET_GOAL_BASE"], "--"]
# With check=True, an error of git ends this with 1. pefleet calls that broken, never "fine".
diff = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout.decode(errors="replace")
new = [line for line in diff.split("\n") if line.startswith("+") and not line.startswith("+++ ")]
todos = [line for line in new if "TODO" in line]
if todos:
    print("You added these lines. Do what they say, or take them out:", *todos, sep="\n")
    sys.exit(10)  # the worker gets what this has printed
