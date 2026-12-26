//! The two dashboard entry points and the public state callback.
use std::fs;
use std::io::Write;
use std::os::unix::{fs::symlink, process::ExitStatusExt};
use std::process::Stdio;

use crate::common::{Started, script};
use crate::scene::{play_on_one_terminal, under_test as executable};

const VIEW: &str = r#"#!/bin/sh
if [ "$1" = --protocol-version ]; then
    echo hidden >&2
    printf '1\n'
    exit 0
fi
printf '%s\n' "$PEFLEET_PROGRAM" "$PWD" "$$" "$@"
echo diagnostic >&2
cat
exit 37"#;

#[test]
fn dashboard_preserves_the_process_and_arguments() {
    play_on_one_terminal(|s| {
        let view = s.dir().join("my view");
        script(&view, VIEW);
        let args = [
            "top",
            "--from",
            "my file",
            "--no-text",
            "--ascii",
            "--still",
            "--terminal-colors",
        ];
        let mut cmd = s.stage.command(executable(), "herdr");
        cmd.current_dir(s.dir())
            .args(args)
            .env("PEFLEET_PROGRAM", "wrong")
            .env("PEFLEET_DASHBOARD", view)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Started(cmd.spawn().unwrap());
        let pid = child.0.id();
        child.0.stdin.take().unwrap().write_all(b"input").unwrap();
        let out = child.output();
        assert_eq!(out.status.code(), Some(37), "{out:?}");
        assert_eq!(out.stderr, b"diagnostic\n");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!(
                "{}\n{}\n{pid}\n{}\ninput",
                executable().canonicalize().unwrap().display(),
                s.dir().canonicalize().unwrap().display(),
                args.join("\n")
            )
        );
    });
}

#[test]
fn dashboard_uses_only_the_real_sibling_or_an_explicit_override() {
    play_on_one_terminal(|s| {
        let bin = s.dir().join("installed");
        fs::create_dir(&bin).unwrap();
        let core = bin.join("pefleet");
        fs::copy(executable(), &core).unwrap();
        let link = s.dir().join("alias");
        symlink(&core, &link).unwrap();
        let decoy = "#!/bin/sh\ntouch ran\nexit 12";
        script(&s.dir().join("pefleet-dashboard"), decoy);
        script(&s.dir().join("pefleet"), decoy);
        fs::write(
            s.home().join("pefleet.conf"),
            "export PEFLEET_DASHBOARD=$PWD/pefleet-dashboard\n",
        )
        .unwrap();
        let mut cmd = s.stage.command(link, "herdr");
        cmd.current_dir(s.dir())
            .args(["state", "--html"])
            .env("PATH", format!(".:{}", s.stage.path().to_string_lossy()));
        let missing = cmd.output().unwrap();
        assert_eq!(missing.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&missing.stderr).contains("PEFLEET_DASHBOARD"));
        assert!(missing.stdout.is_empty());
        script(&bin.join("pefleet-dashboard"), VIEW);
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(37));
        assert!(out.stdout.ends_with(b"\nhtml\n"));
        let override_path = s.dir().join("override");
        script(&override_path, &VIEW.replace("exit 37", "exit 38"));
        assert_eq!(
            cmd.env("PEFLEET_DASHBOARD", override_path)
                .output()
                .unwrap()
                .status
                .code(),
            Some(38)
        );
        let alias = bin.join("hard-link");
        fs::hard_link(&core, &alias).unwrap();
        let disabled = bin.join("disabled");
        fs::write(&disabled, VIEW).unwrap();
        for bad in [
            alias,
            disabled,
            s.dir().join("absent"),
            core,
            s.dir(),
            "".into(),
            "./pefleet-dashboard".into(),
        ] {
            let out = cmd.env("PEFLEET_DASHBOARD", bad).output().unwrap();
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty());
        }
        assert!(!s.dir().join("ran").exists());
    });
}

#[test]
fn dashboard_requires_exact_protocol_and_preserves_signals() {
    play_on_one_terminal(|s| {
        let view = s.dir().join("view");
        let mut cmd = s.stage.command(executable(), "herdr");
        cmd.env("PEFLEET_DASHBOARD", &view).args(["top", "--all"]);
        for probe in [
            "exit 0",
            "echo 2",
            "printf 1",
            "printf '1\\r\\n'",
            "echo 1; echo extra",
            "echo 1; exit 1",
            "sleep 1 & echo 1",
            "exec sleep 20",
        ] {
            script(
                &view,
                &format!(
                    "#!/bin/sh\nif [ \"$1\" = --protocol-version ]; then {probe}; exit; fi\nexit 37"
                ),
            );
            let out = Started(
                cmd.stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap(),
            )
            .output();
            assert!(out.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("protocol 1"),
                "{out:?}"
            );
            assert_eq!(out.status.code(), Some(1));
        }
        script(
            &view,
            "#!/bin/sh\nif [ \"$*\" = 'top --all' ]; then kill -TERM $$; fi\necho 1",
        );
        assert_eq!(cmd.output().unwrap().status.signal(), Some(libc::SIGTERM));
    });
}

#[test]
fn dashboard_reads_public_state_and_is_unneeded_by_workers_and_inbox() {
    play_on_one_terminal(|s| {
        s.run("add first A");
        s.behave("first", "working");
        s.run("tick");
        s.run("inbox");
        let view = s.dir().join("view");
        script(
            &view,
            r#"#!/bin/sh
case "$1" in
--protocol-version) echo 1 ;;
html) exec "$PEFLEET_PROGRAM" state ;;
*) exit 17 ;;
esac"#,
        );
        s.set("PEFLEET_DASHBOARD", view.to_str().unwrap());
        let state = || serde_json::from_str::<serde_json::Value>(&s.run("state")).unwrap();
        let before = state();
        let page: serde_json::Value = serde_json::from_str(&s.run("state --html")).unwrap();
        assert_eq!(page["queue"], before["queue"]);
        assert!(page["queue"]["sandbox"].is_string());
        assert_eq!(page["goals"][0]["goal"], "first");
        assert_eq!(page["goals"][0]["status"], state()["goals"][0]["status"]);
        script(&view, "#!/bin/sh\ntouch ran\nexit 1");
        s.run("tick");
        s.run("inbox");
        assert!(!s.dir().join("ran").exists());
    });
}
