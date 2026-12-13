//! Where the settings come from, and what other programs get of them.

mod common;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Temp, root, write};
use pefleet::files;
use pefleet::settings::{Given, Loaded, Stop, load};

struct Start {
    dir: Temp,
    given: Given,
}

impl Start {
    fn new(environment: &[(&str, &str)]) -> Self {
        let dir = Temp::new();
        let path = std::env::var_os("PATH").unwrap();
        let mut given = Given {
            environment: [("PATH".into(), path), ("HOME".into(), "/somebody".into())].into(),
            executable: root().join("pefleet.sh"),
            arguments: vec!["list".into()],
            dir: dir.to_path_buf(),
        };
        for (name, value) in environment {
            given.environment.insert(name.into(), value.into());
        }
        Start { dir, given }
    }

    fn conf(self, text: &str) -> Self {
        write(&self.dir.join(".pefleet/pefleet.conf"), text);
        self
    }

    fn load(&self) -> Loaded {
        match load(&self.given) {
            Ok(loaded) => loaded,
            Err(why) => panic!("{why:?}"),
        }
    }

    fn stop(&self) -> Stop {
        load(&self.given).err().expect("there are settings")
    }
}

fn value(loaded: &Loaded, name: &str) -> String {
    let value = loaded.settings.values().get(name);
    value.map_or("(none)".into(), |value| {
        value.to_string_lossy().into_owned()
    })
}

#[test]
fn defaults_are_those_of_pefleet_sh() {
    let start = Start::new(&[("PEFLEET_HERDR", ""), ("PEFLEET_SNAPSHOT", "x")]);
    let loaded = start.load();
    let settings = &loaded.settings;
    assert_eq!(settings.home, start.dir.join(".pefleet"));
    assert_eq!(settings.queue, start.dir.join(".pefleet/queue.json"));
    assert_eq!(settings.dir, root().canonicalize().unwrap());
    assert_eq!(settings.kernel, pefleet_kernel::Config::default());
    assert_eq!(settings.tick, Duration::from_secs(20));
    assert!(loaded.environment.is_empty());

    // Every setting with its default, as bash assigns it
    let script = fs::read_to_string(root().join("pefleet.sh")).unwrap();
    let mut count = 0;
    for line in script.lines() {
        let Some(line) = line.strip_prefix(": \"${PEFLEET_") else {
            continue;
        };
        let (name, default) = line.split_once(":=").unwrap();
        let default = default.split("}\"").next().unwrap();
        let home = settings.home.to_str().unwrap();
        let default = default
            .replace("$PEFLEET_HOME", home)
            .replace("${CLAUDE_CONFIG_DIR:-$HOME/.claude}", "/somebody/.claude");
        assert_eq!(value(&loaded, &format!("PEFLEET_{name}")), default);
        count += 1;
    }
    // And PEFLEET_HOME and PEFLEET_DIR, but not PEFLEET_SNAPSHOT
    assert_eq!(settings.values().len(), count + 2);
}

/// The defaults that `texts/environment.txt` does not show, because a stage sets them. From the table in README.md,
/// and the names of the programs.
#[test]
fn defaults_that_a_stage_replaces() {
    let loaded = Start::new(&[]).load();
    for (name, default) in [
        ("PEFLEET_BACKEND", "herdr"),
        ("PEFLEET_HERDR", "herdr"),
        ("PEFLEET_REX", "rex"),
        ("PEFLEET_PS", "ps"),
        ("PEFLEET_NOTIFY", ""),
        ("PEFLEET_AGENT_ARGS", ""),
        ("PEFLEET_REX_ENTER_DELAY", "1"),
        ("PEFLEET_TRANSCRIPT_ROOT", "/somebody/.claude/projects"),
    ] {
        assert_eq!(value(&loaded, name), default, "{name}");
    }
}

#[test]
fn the_file_wins_over_the_environment_unless_it_gives_way() {
    let conf = r#"
PEFLEET_BASE=from-conf
: "${PEFLEET_BRANCH_PREFIX:=conf/}" "${PEFLEET_AGENT_KIND:=other}" "${PEFLEET_WORKTREE_ROOT:=conf}"
PEFLEET_MINE="two
lines & = $PEFLEET_HOME $1"
PEFLEET_STALL_SECS=
echo "this does not disturb"
"#;
    let start = Start::new(&[
        ("PEFLEET_BASE", "from-env"),
        ("PEFLEET_BRANCH_PREFIX", "env/"),
        ("PEFLEET_WORKTREE_ROOT", ""),
        ("CLAUDE_CONFIG_DIR", "/claude"),
    ])
    .conf(conf);
    let loaded = start.load();
    assert_eq!(value(&loaded, "PEFLEET_BASE"), "from-conf");
    assert_eq!(value(&loaded, "PEFLEET_BRANCH_PREFIX"), "env/");
    assert_eq!(value(&loaded, "PEFLEET_AGENT_KIND"), "other");
    assert_eq!(value(&loaded, "PEFLEET_WORKTREE_ROOT"), "conf");
    let home = loaded.settings.home.display();
    let mine = format!("two\nlines & = {home} list");
    assert_eq!(value(&loaded, "PEFLEET_MINE"), mine);
    assert_eq!(loaded.settings.kernel.stall_secs, 300);
    assert_eq!(
        value(&loaded, "PEFLEET_TRANSCRIPT_ROOT"),
        "/claude/projects"
    );
}

#[test]
fn other_programs_get_only_what_is_exported() {
    let start = Start::new(&[("GONE", "1"), ("KEPT", "1"), ("name", "1"), ("not a name", "1")]).conf(
        "PEFLEET_BASE=main\nexport TOKEN=secret PEFLEET_OPEN=1\nKEPT=2\nunset GONE\nPATH=\"/extra:$PATH\"\n",
    );
    let loaded = start.load();
    let mut expected: Vec<(OsString, Option<OsString>)> = vec![
        ("KEPT".into(), Some("2".into())),
        ("PATH".into(), {
            let mut path = OsString::from("/extra:");
            path.push(std::env::var_os("PATH").unwrap());
            Some(path)
        }),
        ("PEFLEET_OPEN".into(), Some("1".into())),
        ("TOKEN".into(), Some("secret".into())),
        ("GONE".into(), None),
    ];
    let mut found = loaded.environment.clone();
    expected.sort();
    found.sort();
    assert_eq!(found, expected);
}

#[test]
fn the_file_can_end_pefleet() {
    for (conf, code) in [("exit 3", 3), ("exit 0", 0), ("echo \"$NOPE\"", 1)] {
        let start = Start::new(&[]).conf(conf);
        assert_eq!(start.stop(), Stop::Exit(code), "{conf}");
    }
    // A mistake in the file does not. bash says so and goes on.
    let start = Start::new(&[]).conf("PEFLEET_BASE=main\nsyntax ( error\n");
    start.load();
}

#[test]
fn nobody_waits_for_what_the_file_leaves_in_the_background() {
    let begin = Instant::now();
    Start::new(&[]).conf("sleep 5 &").load();
    let start = Start::new(&[]).conf("sleep 5 &\nexit 4");
    assert_eq!(start.stop(), Stop::Exit(4));
    assert!(begin.elapsed() < Duration::from_secs(4));
}

#[test]
fn numbers_are_checked() {
    let fine = Start::new(&[
        ("PEFLEET_TICK_SECS", "0.5"),
        ("PEFLEET_MAX_PARALLEL", "-1"),
        ("PEFLEET_WORKTREE", "yes"),
    ]);
    let settings = fine.load().settings;
    assert_eq!(settings.tick, Duration::from_millis(500));
    assert_eq!(settings.kernel.max_parallel, 0);
    assert!(!settings.kernel.worktree);
    for (name, value) in [("PEFLEET_STALL_SECS", "5m"), ("PEFLEET_TICK_SECS", "-1")] {
        let why = format!("invalid {name}: {value} (a number is needed)");
        assert_eq!(Start::new(&[(name, value)]).stop(), Stop::Failure(why));
    }
    let why = "invalid PEFLEET_BACKEND: tmux (use one of: herdr rex)".to_string();
    let start = Start::new(&[("PEFLEET_BACKEND", "tmux")]);
    assert_eq!(start.stop(), Stop::Failure(why));
}

#[test]
fn a_directory_keeps_the_name_that_the_shell_has_for_it() {
    let mut start = Start::new(&[("PEFLEET_HOME", "state")]);
    let link = start.dir.join("link");
    fs::create_dir(start.dir.join("real")).unwrap();
    symlink("real", &link).unwrap();
    start.given.dir = start.dir.join("real");
    start
        .given
        .environment
        .insert("PWD".into(), link.clone().into());
    let loaded = start.load();
    assert_eq!(loaded.settings.cwd, link);
    assert_eq!(loaded.settings.home, link.join("state"));
    // A relative path would mean another directory to a program that runs elsewhere.
    let exported = ("PEFLEET_HOME".into(), Some(link.join("state").into()));
    assert_eq!(loaded.environment, [exported]);

    let other = PathBuf::from("/");
    start.given.environment.insert("PWD".into(), other.into());
    assert_eq!(start.load().settings.cwd, start.dir.join("real"));
}

#[test]
fn shipped_files_are_found_from_the_executable() {
    let dir = Temp::new();
    let make = |path: &str| write(&dir.join(path), "x");
    make("copy/pefleet");
    make("copy/prompts/a.md");
    symlink("copy/pefleet", dir.join("one")).unwrap();
    symlink(dir.join("one"), dir.join("two")).unwrap();
    assert_eq!(files::shipped(&dir.join("two")), dir.join("copy"));

    // A build is found from further down, but one of the directories alone is not enough.
    make("repository/target/debug/pefleet");
    make("repository/target/prompts/a.md");
    let build = dir.join("repository/target/debug/pefleet");
    assert_eq!(files::shipped(&build), build.parent().unwrap());
    for kind in ["prompts", "pipelines", "extensions"] {
        make(&format!("repository/{kind}/a"));
    }
    assert_eq!(files::shipped(&build), dir.join("repository"));
    assert_eq!(files::shipped(Path::new("/no/such/file")), Path::new("/"));
}
