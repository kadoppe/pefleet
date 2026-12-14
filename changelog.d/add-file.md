### Added

- `--prompt-file FILE` reads a text from a file, or with `-` from the standard input, so that a long one need not be in the command. `pefleet add` and `pefleet adopt` take it in place of the prompt, `change` in place of `--prompt`, `reject` in place of the feedback, and `continue` in place of its text. A file that is missing, empty, not in UTF-8 or longer than 100,000 bytes is refused, and nothing changes.

### Changed

- `pefleet reject ID -` refuses feedback that is not text in UTF-8, has nothing but blanks, or is longer than 100,000 bytes. It used to replace what it could not read.
- `-` alone is no prompt any more for `add`, `adopt` and `change`, and no text for `continue`. They name the option for the standard input instead. `--prompt-file=FILE` in one word is refused too, because an option and its value are two words.
