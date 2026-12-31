#!/usr/bin/env bash
# Make the section of a version in CHANGELOG.md out of the files in changelog.d, and remove these. Lines under
# "## Unreleased" move into that section too. They come from branches that are older than changelog.d.
# If anything is wrong, it says so and changes nothing. With --check, it only looks.
# Usage: packaging/collect.sh <version> | --check
set -euo pipefail
export LC_ALL=C  # the same order of files everywhere

version="${1:-}"
[ $# -eq 1 ] && [[ "$version" =~ ^(--check|[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.+-]*)$ ]] \
  || { echo "usage: packaging/collect.sh <version without v> | --check" >&2; exit 2; }
cd "$(dirname "$0")/.."
changelog=CHANGELOG.md
[ -f "$changelog" ] && [ -r "$changelog" ] || { echo "cannot read $changelog" >&2; exit 1; }

# The files become the arguments. Without any, git does not keep the directory.
set --
for file in changelog.d/*; do
  [ -e "$file" ] || [ -L "$file" ] || continue
  [[ "$file" = *.md ]] && [ -f "$file" ] && [ -r "$file" ] \
    || { echo "$file: not a file that can be read and ends with .md. Nothing was changed" >&2; exit 1; }
  set -- "$@" "$file"
done

# The first input is the changelog, of which only "Unreleased" is taken apart. Of the others, it is everything.
text=$(VERSION="$version" DATE="${RELEASE_DATE:-$(date +%Y-%m-%d)}" awk '
  function wrong(where, why) { print where ": " why > "/dev/stderr"; failed = 1 }
  BEGIN {
    count = split("What you have to do,Added,Changed,Fixed", titles, ",")
    for (i = 1; i <= count; i++) { known[titles[i]] = 1; list = list (i > 1 ? ", " : "") "\"### " titles[i] "\"" }
    version = ENVIRON["VERSION"]
    check = version == "--check"
  }
  { sub(/\r$/, "") }
  FNR == 1 { title = blank = ""; begun = 0; inside = FILENAME != ARGV[1] }
  FILENAME == ARGV[1] && /^## / {
    if ($2 "" == version "") {
      wrong(FILENAME, "there is a section \"## " version "\" already")
      if (ARGC > 2) hint = "If a run ended halfway, take " FILENAME " back with git restore, and begin again\n"
    }
    inside = $2 == "Unreleased"
    if (!inside && $2 !~ /^[0-9]/) wrong(FILENAME ":" FNR, "neither \"## Unreleased\" nor a version: " $0)
    title = blank = ""
    if (inside) { unreleased = 1; next }
    versions = 1
  }
  # A merge can lose the heading and keep the lines.
  !inside && !versions && /^(###|- )/ { wrong(FILENAME ":" FNR, "this belongs under \"## Unreleased\"") }
  !inside { if (versions) after = after $0 "\n"; else before = before $0 "\n"; next }

  /^[ \t]*$/ { blank = blank "\n"; next }
  /^#/ {
    title = $0
    sub(/^### +/, "", title)
    sub(/[ \t]+$/, "", title)
    if (!(title in known)) wrong(FILENAME ":" FNR, "the headings are " list ", and not \"" $0 "\"")
    blank = ""; begun = 0
    next
  }
  title == "" { wrong(FILENAME ":" FNR, "a heading has to come first, one of " list); title = "?" }
  /^- +[^ ]/ { if (!begun) blank = ""; begun = 1; points[FILENAME]++; total++ }
  /^- / && ($0 in seen) { wrong(FILENAME ":" FNR, "the same line is in " seen[$0] " already") }
  /^- / { seen[$0] = FILENAME }
  !/^- +[^ ]/ && !(begun && /^[ \t]/) {
    wrong(FILENAME ":" FNR, "a line has to begin with \"- \", or with blanks if it goes on with the one before")
  }
  { text[title] = text[title] blank $0 "\n"; blank = "" }

  END {
    for (i = 2; i < ARGC; i++) if (!points[ARGV[i]]) wrong(ARGV[i], "it has no line that begins with \"- \"")
    if (!failed && !check && !total) wrong("changelog.d", "nothing is there, and nothing under \"Unreleased\" either")
    if (failed) { printf "%sNothing was changed\n", hint > "/dev/stderr"; exit 1 }
    if (check) exit
    printf "%s", before
    if (unreleased) print "## Unreleased\n"
    print "## " version " - " ENVIRON["DATE"] "\n"
    for (i = 1; i <= count; i++) if (text[titles[i]] != "") print "### " titles[i] "\n\n" text[titles[i]]
    printf "%s", after
  }
' "$changelog" "$@")

[ "$version" != --check ] || { echo "Files in changelog.d: $#, all in the right form"; exit 0; }

# The files go last. If this ends halfway, their lines are there twice and not lost, and the next run refuses.
printf '%s\n' "$text" > "$changelog.new"
mv "$changelog.new" "$changelog"
[ $# -eq 0 ] || rm -- "$@"
echo "$changelog has a section for $version now. Files from changelog.d that are in it and were removed: $#"
