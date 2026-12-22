use crate::scene::{Goal, root};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn linear_rejects_partial_errors_revocation_and_throttling_without_echoing_secrets() {
    let mut g = Goal::new();
    let key = g.stub("key");
    fs::write(&key, "lin_api_fixture").unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    fs::copy(root().join("tests/fake-linear"), g.stub("curl")).unwrap();
    g.set = vec![
        ("PEFLEET_LINEAR_KEY_FILE", key.display().to_string()),
        ("PATH", format!("{}:/usr/bin:/bin", g.stub("").display())),
    ];
    let id = "11111111-1111-4111-8111-111111111111";
    let input =
        json!({"binding":{"project":id,"repository":id,"field":"demo","option":id},"cursor":null})
            .to_string();
    for (body, why) in [
        (
            r#"{"data":{},"errors":[{"message":"lin_api_fixture"}]}"#,
            "partial",
        ),
        ("lin_api_fixture\n401", "access"),
        ("lin_api_fixture\n429", "rate"),
        (
            r#"{"errors":[{"extensions":{"code":"RATELIMITED"}}]}"#,
            "rate",
        ),
    ] {
        fs::write(g.stub("first"), body).unwrap();
        let said = g.run_with_args("tracker/linear", &["planned"], input.as_bytes());
        assert_eq!(said.code, Some(30), "{}", said.err);
        assert!(
            said.out.is_empty() && said.err.contains(why) && !said.err.contains("lin_api_fixture"),
            "{}",
            said.err
        );
    }
}
