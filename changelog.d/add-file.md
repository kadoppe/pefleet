### Added

- `--prompt-file FILE` reads a text from a file, or with `-` from the standard input, so that a long one need not be in the command. `pefleet add` and `pefleet adopt` take it in place of the prompt, `change` in place of `--prompt`, `reject` in place of the feedback, and `continue` in place of its text. A file that is missing, empty or not in UTF-8 is refused, and nothing changes.

### Changed

- `pefleet reject ID -` refuses feedback that is not in UTF-8. It used to replace what it could not read. Feedback with nothing but blanks counts as empty.
- `pefleet add ID --prompt-file=FILE` is refused and not taken for a prompt, because an option and its value are two words. The same goes for `adopt`, `reject` and `continue`.
