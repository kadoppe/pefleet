#!/usr/bin/env python3
# Watcher: the branch has everything that is on the branch it is meant for, such as main. This does not fetch.
# pefleet-needs: python3
import os, subprocess, sys
def git(*words):  # with check=True, an error of git ends this with 1. pefleet calls that broken, never "fine"
    return subprocess.run(["git", *words], check=True, stdout=subprocess.PIPE).stdout.decode().strip()

if os.environ["PEFLEET_GOAL_STATUS"] == "done": sys.exit(0)  # its work may be merged already
target = os.environ["PEFLEET_GOAL_TARGET"]
commit = git("rev-parse", "--verify", "refs/heads/" + target)
behind = git("rev-list", "--count", "HEAD.." + commit)
if behind != "0":
    print("behind:" + commit)  # the key names the problem. A goal never gets an errand for the same key twice
    print(f"Your branch lacks the last commits of {target} ({behind}). Merge {target} into it, and run the tests.")
    sys.exit(10)  # the worker gets everything after the first line
