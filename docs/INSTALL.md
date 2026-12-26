# Installing and updating pefleet

## Requirements

You need one of these four terminals. The workers run in it.

| Terminal | What must hold |
|---|---|
| [Herdr](https://herdr.dev) (default) | Herdr is running. Start pefleet inside one of its panes. It should also work from any other terminal, but that has never been tried, and [a named session](OPERATING.md#the-daemon) has to be set there |
| [Rex](https://www.superlogical.com/rex) | The `rex` CLI works. You can run pefleet from any terminal |
| [tmux](https://github.com/tmux/tmux) | Version 3.2 or later, and Claude Code 2.1.335 or later as the agent. You can run pefleet from any terminal |
| [Orca](https://github.com/stablyai/orca) | Orca is running and knows your repository, its `orca` command works, and Claude Code 2.1.335 or later is the agent. macOS only. See [Workers in Orca](TERMINALS.md#workers-in-orca) before you start Orca for the first time. You can run pefleet from any terminal |

You also need:

- [Claude Code](https://claude.com/claude-code). Other agents may work, but none has been tried. See [Terminals and agents](TERMINALS.md#terminals-and-agents).
- git 2.33 or later, and bash 3.2 or later. The bash that comes with macOS is enough. Workers on Herdr also need `ps` and `stty`, which only very small Linux systems lack.
- The [GitHub CLI](https://cli.github.com/), logged in, for the [pipelines, checks and watchers that come with pefleet](PIPELINES.md#shipped-pipelines-and-checks) that end in a pull request. You do not need it if you use only your own. The GitHub CLI 2.4 of Ubuntu 22.04 is too old for `github/pr`, which both `-pr` pipelines use, so [install a current one](https://github.com/cli/cli/blob/trunk/docs/install_linux.md) there. The two pipelines that land on the trunk do not use the GitHub CLI.
- git 2.38 or later, if you use these two. Ubuntu 22.04 has 2.34, so install a newer one there if you need them. bash and tmux are new enough there, and all three are in Ubuntu 24.04 and Debian 13.
- jq 1.6 or later only for [extensions of your own](EXTENSIONS.md) that use it, and for the skill `give-feedback`. No extension that comes with pefleet needs it.
- macOS or Linux. On Ubuntu 24.04 (arm64), pefleet 0.7.0 has run in tmux 3.4 [with a stand-in for the agent](TERMINALS.md#what-has-been-tested). Nobody has used it on Linux with a real agent, or with Herdr or Rex.

Versions tried on macOS: herdr 0.9.5, Rex 1.0.1, tmux 3.8a, Orca 1.4.309, Claude Code 2.1.346.

[`pefleet doctor`](REFERENCE.md#check-or-doctor) says whether the terminal, the agent and git are there, whether you are logged in to Claude Code, and whether the GitHub CLI and the programs that your own extensions name are there if a goal needs them. It prints versions, but compares only that of tmux. Whether your Claude Code is new enough for tmux or Orca shows when a goal starts.

## Install

Each release has an archive for Macs with Apple silicon, and for Linux on arm64 and x86_64. 0.6.0 was the last version with one for Intel Macs. On an Intel Mac, you can build pefleet from source as shown below, but nobody tests it there.

On Ubuntu 22.04 and 24.04 and on Debian 13, with the package of a release, for arm64 and amd64. Download `pefleet_<version>_<arch>.deb` from the [releases](https://github.com/kadoppe/pefleet/releases). `dpkg --print-architecture` says which one is yours.

```bash
sudo apt install ./pefleet_<version>_<arch>.deb
```

This brings git. tmux and the GitHub CLI are only suggested, so install them yourself if you use them. There is no apt repository, so **this package does not update itself**, and `apt upgrade` never finds a new version. `sudo apt remove pefleet` removes everything but your queues. Run `pefleet stop` for each queue first, because a daemon that runs goes on without it.

With Homebrew, on Apple silicon and on Linux. On Linux, Homebrew also needs a C compiler, which is `sudo apt install build-essential` on Ubuntu.

```bash
brew install kadoppe/tap/pefleet
```

Or download the archive for your system from the [releases](https://github.com/kadoppe/pefleet/releases), unpack it, and link `pefleet` into a directory in your `PATH`. Leave the executable next to the directories that come with it. macOS blocks an archive that a browser has downloaded, because pefleet is not notarized. Get it with `curl -LO` or `gh release download` instead.

On Linux, these commands get the archive of the latest release. The first one is for Ubuntu and Debian:

```bash
sudo apt install curl git tmux
version=$(curl -fsSLo /dev/null -w '%{url_effective}' https://github.com/kadoppe/pefleet/releases/latest) &&
  name="pefleet-${version##*/v}-$(uname -m)-unknown-linux-musl" &&
  curl -fLO "https://github.com/kadoppe/pefleet/releases/download/${version##*/}/$name.tar.gz" &&
  tar -xzf "$name.tar.gz" &&
  mkdir -p ~/.local/bin &&
  ln -sf "$PWD/$name/pefleet" ~/.local/bin/pefleet
```

Or build it from source, with Rust 1.88 or later and a C compiler. The Rust of Ubuntu 24.04 is too old, so get it from [rustup](https://rustup.rs) there, and the compiler with `sudo apt install build-essential`. Here too, the executable has to stay where it is, because it finds its files from there:

```bash
git clone https://github.com/kadoppe/pefleet.git
cd pefleet
cargo build --release
mkdir -p ~/.local/bin
ln -s "$PWD/target/release/pefleet" ~/.local/bin/pefleet    # or another directory in your PATH
```

This builds two programs. The second one, `pefleet-extensions`, is behind the [shipped extensions that are written in Rust](EXTENSIONS.md#shipped-extensions-in-rust), and is found beside the first. An archive and a package have it in `extensions/`. If you copy the files of a build to another place yourself, put `target/release/pefleet-extensions` there too, as `extensions/pefleet-extensions`.

On Ubuntu and Debian, `~/.local/bin` gets into the `PATH` when you log in, if it exists then. The installer of Claude Code uses it too. So log in again if the shell finds `pefleet` or `claude` only with its path. On macOS, add the directory to your `PATH` yourself.

`pefleet --version` prints the version. [CHANGELOG.md](../CHANGELOG.md) says what is new, and how to change over from `pefleet.sh`, the bash script that pefleet was before.

### Pin a release with mise

If you use [mise's HTTP backend](https://mise.jdx.dev/dev-tools/backends/http.html), you can use the same archives. Put this in `mise.toml`, choosing a [release](https://github.com/kadoppe/pefleet/releases) with an archive for your system. Leave the `v` off the version.

```toml
[tools."http:pefleet"]
version = "0.22.0"
strip_components = 1
bin_path = "."

[tools."http:pefleet".platforms]
macos-arm64 = { url = "https://github.com/kadoppe/pefleet/releases/download/v{{ version }}/pefleet-{{ version }}-aarch64-apple-darwin.tar.gz" }
linux-arm64 = { url = "https://github.com/kadoppe/pefleet/releases/download/v{{ version }}/pefleet-{{ version }}-aarch64-unknown-linux-musl.tar.gz" }
linux-x64 = { url = "https://github.com/kadoppe/pefleet/releases/download/v{{ version }}/pefleet-{{ version }}-x86_64-unknown-linux-musl.tar.gz" }
```

Run `mise install http:pefleet` and then `mise which pefleet`. The latter should point into that version's directory. Removing just the outer directory of the archive leaves `prompts/`, `pipelines/` and `extensions/` beside `pefleet`. To update, change the version and install again. Keep the old directory until you have [restarted the daemon](#updating).

The layout was checked on Apple silicon with mise 2026.12.16 and a local archive made by the [release script](../packaging/pack.sh) with stand-ins for both programs. The download from GitHub and extraction on Linux have not been tested with mise.

### Other ways to install

**Cargo.** Use the [source build above](#install). After following links, pefleet looks beside itself for the three directories. Only if none is there does it look up the tree for the nearest directory with all three. That is how a build finds them in the checkout.

- [`cargo install`](https://doc.rust-lang.org/cargo/commands/cargo-install.html) installs binaries. Even from Git or a local path, installing the `pefleet` crate leaves behind the directories and the separate `pefleet-extensions` program. Installing both programs still leaves out the files.
- [`cargo binstall`](https://github.com/cargo-bins/cargo-binstall) normally looks up a crate on crates.io and finds its binaries in a release. Selecting `pefleet` from our archive loses the rest of the tree, including `extensions/pefleet-extensions`.

Neither route is supported. The [crate](../crates/pefleet/Cargo.toml) disables publication and depends on the kernel by path alone. Defer both until there is a way to install and update the whole tree together. A crates.io release would also need a decision to publish and version the crates, including the kernel.

**Signed downloads for macOS.** The release workflow does not sign with Developer ID or request notarization. This needs a maintainer decision about Apple Developer Program membership, its cost and how to protect the signing key and notary credentials in CI. To proceed, [sign both Mac programs](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) with Developer ID Application, hardened runtime and secure timestamps. [Submit a ZIP](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow) with those signed files using `notarytool`, wait for acceptance, then pack those same files and calculate checksums. Check a browser download on a clean Mac before offering it.

**Homebrew core.** Keep using the tap. pefleet [remains a beta](STABILITY.md#which-number-goes-up). [Core requires a stable release](https://docs.brew.sh/Acceptable-Formulae) and the [tap formula](../packaging/Formula/pefleet.rb) installs platform-specific binaries. If the maintainer designates a stable release, check [Homebrew's acceptance policy](https://docs.brew.sh/Package-Acceptance-Policy), including public interest and the higher thresholds for self-submission. A core formula would need to build from immutable, checksummed source, install both programs and their files, detect updates with `livecheck` and pass Homebrew's tests on supported platforms.

### Updating

With Homebrew, `brew upgrade pefleet`. On Ubuntu and Debian, install the package of the new version in the same way as the first one. With the archive on Linux, run its commands again.

There can be a new version every day, usually only one, if something has changed that users notice. You need not take each one: skipping versions is fine, and [what is promised](STABILITY.md) holds across all of them. [CHANGELOG.md](../CHANGELOG.md) says at the beginning of a version if you have to do something, so look at the ones that you have skipped too.

A daemon that runs during an update goes on with the old version and its files. To change to the new one, run `pefleet stop` and then `pefleet start`. Workers and the queue stay as they are. If `start` says `already running`, the old daemon is still finishing something, such as a prompt that it is sending. Try again a little later. Do not stop it while a goal is being launched, if you can wait: [that goal can end up parked](OPERATING.md#when-a-goal-waits-for-a-person) at the next start.

The same goes for the prompts, pipelines, checks and watchers that come with pefleet: the daemon copies them when it starts, so an edit of the originals does not reach it. There is one exception. In a [build from source](#install), `pefleet-extensions` is not among these files, so a running daemon uses the new one after a build, and none after `cargo clean`. Then the extensions behind it are broken until you build again. So stop the daemon before you build or clean, and start it afterwards. An update can also replace the originals. Put files of your own into `prompts/`, `pipelines/` and `extensions/` in `$PEFLEET_HOME`, which is [`.pefleet` in the main checkout](REFERENCE.md#where-the-state-is) by default. They win over the shipped ones of the same name, and a change to them needs no restart. A copy of a shipped pipeline does not get what a new version changes in the original. One that is written [on top of it](PIPELINES.md#on-top-of-a-shipped-pipeline) does, for the goals that are added after the update. To start from a shipped file, look in `$(brew --prefix pefleet)/libexec`, in `/usr/lib/pefleet` if you have installed the package for Ubuntu and Debian, or next to the executable. Of an extension that is [written in Rust](EXTENSIONS.md#shipped-extensions-in-rust), you find only a small file there.

The [skills for Claude Code](OPERATING.md#skills-for-claude-code) do not come with pefleet, so update them too. An agent that looks after a queue hears of it from its next `pefleet wait`, and asks you.

## Dashboard

**Before upgrading**, install a trusted protocol 1 build of `pefleet-dashboard` if you rely on `pefleet top` (including `--from`) or `pefleet state --html`. Both views have moved out of core. If a compatible build is unavailable, wait to upgrade or use `pefleet state` for JSON and `pefleet inbox` for decisions. Neither needs the dashboard.

Obtain the executable from the separate dashboard project. Put it beside the actual `pefleet` executable, following any links to core first. For installations in different directories, set the full path in your shell, for example

```sh
export PEFLEET_DASHBOARD="$HOME/.local/bin/pefleet-dashboard"
"$PEFLEET_DASHBOARD" --protocol-version
```

Use an installation directory and link targets controlled by you or your administrator, outside project checkouts. The dashboard runs with your permissions and inherits your environment. The override takes precedence, even when empty or broken. Core never searches the working directory or PATH for a dashboard, reads project settings to choose one, or downloads it.

Before each view, core checks that `--protocol-version` succeeds within two seconds and prints exactly `1` followed by a newline. Upgrade the two programs independently while they support the same protocol. If they disagree, install a compatible pair. To remove the dashboard, unset `PEFLEET_DASHBOARD` in your shell and startup files and remove the separately installed program. With neither location available, both view commands fail with installation guidance.

## If the quick start stops

This is about the [quick start in the README](../README.md#quick-start).

The very first `claude` on a machine asks for a theme and the login, before anything about the folder.

If git asks who you are, tell it with `git config --global user.name "Your Name"` and the same with `user.email`, and commit again. The worker needs this too.

`doctor` changes nothing. Repair what it lists under "Stops every goal" and "Stops only some goals", and run it again until the last line is `Nothing found that would stop a goal.` It cannot see whether Claude Code trusts the new folder. That is why you run `claude` once in the directory.

If Claude Code asks something after all, such as whether you trust the folder, or shows its first-run screen, the goal is parked. Answer the dialog in the worker's terminal, which is the Herdr workspace or the Rex session `pefleet:hello`, and resume the goal:

```bash
pefleet continue hello
```

In [tmux](TERMINALS.md#workers-in-tmux) and [Orca](TERMINALS.md#workers-in-orca), the log says how to look at the worker. The daemon exits when every goal is done and its work is merged.

## In a repository of your own

In Claude Code, the skill `setup` does this with you: install the [plugin](OPERATING.md#skills-for-claude-code) and say "Set up pefleet here". By hand, you need only `.pefleet/` in `.gitignore`, `pefleet init`, which tells you if git does not ignore the directory yet, and `pefleet doctor` before the first `start`. With Rex, tmux or Orca, also put `PEFLEET_BACKEND=rex`, `PEFLEET_BACKEND=tmux` or `PEFLEET_BACKEND=orca` into `.pefleet/pefleet.conf`. Commit your `.claude/settings.json` if your permissions are there: a worktree has only what is committed.

For real work, give a goal a [pipeline](PIPELINES.md#shipped-pipelines-and-checks). `quick-trunk` implements it, runs all tests, waits for your approval and puts the result on your branch. `quick-pr` ends in a pull request instead:

```bash
pefleet add greeting "Greet people by their name" --pipeline quick-trunk
```

Its worker needs more permissions than the settings of the quick start give, such as running the tests and `git merge`, and writing to `.pefleet/goals`.

The state lives in `.pefleet` at the top of the main checkout. You can run every command from any directory of the repository, also from a subdirectory or another worktree. See [Where the state is](REFERENCE.md#where-the-state-is).
