### Fixed

- A worker can finish a step while a shell command runs in the background even if
  the terminal still shows it as working. The transcript must confirm that the
  reply declaring completion has ended.
