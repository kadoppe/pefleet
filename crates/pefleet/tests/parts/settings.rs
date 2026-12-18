//! Where the settings come from, and what other programs get of them.

use crate::common;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Start, Temp, root, write};
use pefleet::files;
use pefleet::settings::{Loaded, Settings, Stop};

fn value(loaded: &Loaded, name: &str) -> String {
    let value = loaded.settings.values().get(name);
    value.map_or("(none)".into(), |value| {
        value.to_string_lossy().into_owned()
    })
}

#[test]
fn settings_without_a_file() {
    let start = Start::new(&[("PEFLEET_HERDR", ""), ("PEFLEET_SNAPSHOT", "x")]);
    let loaded = start.load();
    let settings = &loaded.settings;
    assert_eq!(settings.home, start.dir.join(".pefleet"));
    assert_eq!(settings.queue, start.dir.join(".pefleet/queue.json"));
    assert_eq!(settings.dir, root().canonicalize().unwrap());
    // The only thing here that no default can say
    let of_goals = start.dir.join(".pefleet/goals/{{id}}");
    let kernel = pefleet_kernel::Config {
        agent: settings.kernel.agent.clone(),
        agent_kind: "claude".into(),
        goal_state: of_goals.to_str().unwrap().into(),
        ..pefleet_kernel::Config::default()
    };
    assert_eq!(settings.kernel, kernel);
    assert_eq!(settings.tick, Duration::from_secs(20));
    assert!(loaded.environment.is_empty());
    // With this, pefleet.sh marked its daemon. Checks must not see it.
    assert!(!settings.values().contains_key("PEFLEET_SNAPSHOT"));
}

/// The limit of one model says nothing about another one. The arguments themselves stay out of the queue.
#[test]
fn agents_with_other_arguments_are_others() {
    let agent = |values: &[(&str, &str)]| {
        let start = Start::new(values);
        start.load().settings.kernel.agent
    };
    let plain = agent(&[]);
    assert_eq!(plain, agent(&[("PEFLEET_MAX_PARALLEL", "7")]));
    assert_ne!(plain, agent(&[("PEFLEET_AGENT_KIND", "other")]));
    let secret = agent(&[("PEFLEET_AGENT_ARGS", "--model secret")]);
    assert_ne!(plain, secret);
    assert!(!secret.contains("secret"), "{secret}");
}

/// The arguments of the setting go to its agent, also if a goal names it in another way, and to no other one.
#[test]
fn the_arguments_of_the_setting_go_only_to_its_agent() {
    let start = Start::new(&[
        ("PEFLEET_AGENT_KIND", "/opt/bin/claude"),
        ("PEFLEET_AGENT_ARGS", "--model m"),
    ]);
    let settings = start.load().settings;
    let args = |kind: &str| settings.harness_of(kind).launch(None, &[]).args;
    for kind in ["/opt/bin/claude", "claude"] {
        assert!(
            args(kind).ends_with(&["--model".into(), "m".into()]),
            "{kind}: {:?}",
            args(kind)
        );
    }
    assert!(
        !args("codex").contains(&"m".to_string()),
        "{:?}",
        args("codex")
    );
}

#[test]
fn seen_from_another_queue_the_files_of_goals_are_where_the_home_is() {
    let start = Start::new(&[]);
    let settings = Settings::from_values(start.dir.to_path_buf(), BTreeMap::new());
    let mut settings = settings.unwrap();
    assert_eq!(settings.kernel.goal_state, ".pefleet/goals/{{id}}");
    settings.look_from(&start.given);
    let of_goals = start.dir.join(".pefleet/goals/{{id}}");
    assert_eq!(settings.kernel.goal_state, of_goals.to_str().unwrap());
}

/// The defaults that `texts/environment.txt` does not show, because a stage sets them. From the table in
/// docs/REFERENCE.md, and the names of the programs.
#[test]
fn defaults_that_a_stage_replaces() {
    let loaded = Start::new(&[]).load();
    for (name, default) in [
        ("PEFLEET_BACKEND", "herdr"),
        ("PEFLEET_HERDR", "herdr"),
        ("PEFLEET_REX", "rex"),
        ("PEFLEET_PS", "ps"),
        ("PEFLEET_STTY", "stty"),
        ("PEFLEET_NOTIFY", ""),
        ("PEFLEET_AGENT_ARGS", ""),
        ("PEFLEET_REX_ENTER_DELAY", "1"),
        ("PEFLEET_ORCA", "orca"),
        ("PEFLEET_TMUX", "tmux"),
        ("PEFLEET_TMUX_ENTER_DELAY", "0.3"),
        ("PEFLEET_TRANSCRIPT_ROOT", "/somebody/.claude/projects"),
    ] {
        assert_eq!(value(&loaded, name), default, "{name}");
    }
}

/// Four switches that are on by default, with what becomes of it. One at a time is off, so that none can stand in for
/// another.
#[test]
fn each_switch_has_its_own_variable() {
    let switches = [
        "PEFLEET_PARK_HOLDS",
        "PEFLEET_COMMAND_WAIT",
        "PEFLEET_TRANSCRIPT",
        "PEFLEET_MERGE_AFTER",
    ];
    for off in switches {
        let settings = Start::new(&[(off, "0")]).load().settings;
        let found = [
            settings.kernel.park_holds,
            settings.kernel.command_wait,
            settings.for_person().projects.is_some(),
            settings.worktrees().merge_after,
        ];
        assert_eq!(found, switches.map(|name| name != off), "{off}");
    }
}

/// None of them is the default, and the numbers and texts are all different.
#[test]
fn settings_reach_the_part_that_uses_them() {
    let settings = Start::new(&[
        ("PEFLEET_PARK_HOLDS", "0"),
        ("PEFLEET_MAX_ERRANDS", "7"),
        ("PEFLEET_STALL_SECS", "11"),
        ("PEFLEET_STALL_COMMAND_SECS", "12"),
        ("PEFLEET_COMMAND_WAIT", "0"),
        ("PEFLEET_IDLE_GRACE_SECS", "14"),
        ("PEFLEET_TIMEOUT_MIN", "13"),
        ("PEFLEET_BRANCH_PREFIX", "mine/"),
        ("PEFLEET_TRANSCRIPT", "0"),
        ("PEFLEET_TRANSCRIPT_TAIL", "15"),
        ("PEFLEET_MERGE_AFTER", "0"),
        ("PEFLEET_WORKTREE_COPY", ".env:cache"),
        ("PEFLEET_WORKTREE_ROOT", "/trees"),
    ])
    .load()
    .settings;
    let expected = pefleet_kernel::Config {
        park_holds: false,
        max_errands: 7,
        stall_secs: 11,
        stall_command_secs: 12,
        command_wait: false,
        idle_grace_secs: 14,
        timeout_min: 13,
        branch_prefix: "mine/".into(),
        agent: settings.kernel.agent.clone(),
        agent_kind: "claude".into(),
        goal_state: settings.kernel.goal_state.clone(),
        ..pefleet_kernel::Config::default()
    };
    assert_eq!(settings.kernel, expected);
    let worktrees = settings.worktrees();
    assert!(!worktrees.merge_after);
    assert_eq!(worktrees.copy, ".env:cache");
    assert_eq!(worktrees.root, Some("/trees".into()));
    assert_eq!(settings.for_person().projects, None);
    assert_eq!(settings.for_person().tail, 15);
}

/// Cleaning up deletes things, so only the exact word for "on" counts.
#[test]
fn cleaning_up_is_on_unless_something_else_is_set() {
    assert!(Start::new(&[]).load().settings.tidy);
    for value in ["0", "", "no", "true"] {
        let start = Start::new(&[]).conf(&format!("PEFLEET_TIDY={value}\n"));
        // Nothing at all means the default, as for every setting.
        assert_eq!(start.load().settings.tidy, value.is_empty(), "{value}");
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
            path.push(common::path());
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
        ("PEFLEET_SETUP_TIMEOUT_SECS", "0"),
    ]);
    let settings = fine.load().settings;
    assert_eq!(settings.tick, Duration::from_millis(500));
    assert_eq!(settings.kernel.max_parallel, 0);
    // No limit, as for every `Run`
    assert_eq!(settings.setup_limit, Duration::ZERO);
    assert!(!settings.kernel.worktree);
    for (name, value) in [
        ("PEFLEET_STALL_SECS", "5m"),
        ("PEFLEET_TICK_SECS", "-1"),
        ("PEFLEET_READ_LINES", "all"),
        // Also those of terminals that nobody uses here
        ("PEFLEET_REX_READY_SECS", "soon"),
        ("PEFLEET_TMUX_ENTER_DELAY", "-1"),
    ] {
        let why = format!("invalid {name}: {value} (a number is needed)");
        assert_eq!(Start::new(&[(name, value)]).stop(), Stop::Failure(why));
    }
    let why = "invalid PEFLEET_BACKEND: zellij (use one of: herdr rex tmux orca)".to_string();
    let start = Start::new(&[("PEFLEET_BACKEND", "zellij")]);
    assert_eq!(start.stop(), Stop::Failure(why));
    for server in ["default", "a:b"] {
        let start = Start::new(&[("PEFLEET_TMUX_SERVER", server)]);
        let why = format!(
            "invalid PEFLEET_TMUX_SERVER: {server} (letters, digits, - and _, and not \"default\")"
        );
        assert_eq!(start.stop(), Stop::Failure(why));
    }
}

#[test]
fn a_resource_can_have_several_places() {
    let places = |value: &str| {
        let settings = Start::new(&[("PEFLEET_PLACES", value)]).load().settings;
        let places = settings.kernel.places.into_iter();
        places.map(|(name, n)| (name, n.get())).collect::<Vec<_>>()
    };
    assert_eq!(places(""), []);
    let several = [("db-schema".to_string(), 1), ("suite".to_string(), 2)];
    assert_eq!(places(" suite=2\n  db-schema=1 "), several);
    for value in [
        "suite",
        "suite=",
        "suite=0",
        "suite=-1",
        "suite=two",
        "suite= 2",
        "=2",
        "suite=2,land=1",
        "suite=2 suite=3",
    ] {
        let why = format!(
            "invalid PEFLEET_PLACES: {value} (resources with a number from 1 are needed, each of them once, such as suite=2)"
        );
        let start = Start::new(&[("PEFLEET_PLACES", value)]);
        assert_eq!(start.stop(), Stop::Failure(why));
    }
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
fn what_a_command_starts_does_not_pass_for_the_agent_that_gave_it() {
    let session = ("CLAUDE_CODE_SESSION_ID", "x");
    let loaded = Start::new(&[session]).load();
    assert_eq!(loaded.environment, [(session.0.into(), None)]);
    let given = loaded.settings.given.unwrap();
    assert_eq!(given.environment[OsStr::new(session.0)], session.1);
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

#[test]
fn a_relative_directory_for_verdicts_is_that_of_the_queue_wherever_it_is_used() {
    let start = Start::new(&[]);
    let set = [("PEFLEET_VERDICT_DIR".into(), "answers".into())];
    let mut settings = Settings::from_values("/some/queue".into(), set.into()).unwrap();
    settings.look_from(&start.given);
    assert_eq!(settings.verdicts, Path::new("/some/queue/answers"));
}
