### Changed

- A text in the command can have at most 100,000 bytes, like one from a file. This holds for the prompt of `add`, `adopt` and `change`, the feedback of `reject` and the text of `continue`. Keep a longer one in a file, and let the text only name that file.

### Fixed

- `pefleet continue ID go on` without quotes is refused, and the answer has the right command. It used to send only the first word to the worker, and nobody heard of the others. `add`, `adopt`, `change` and `reject` have always refused this, but as an unknown option. Now they show the right command too.
- If a request is too long for Herdr, the goal is parked with its size, the limit and what to do as the reason. If a request of more than 64 KiB does not arrive in another terminal, the reason names the size as a possible cause. It used to say only that pefleet cannot confirm that the prompt arrived.
