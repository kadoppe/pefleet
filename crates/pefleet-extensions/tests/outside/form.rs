//! `issue/form`, which looks at the text of an issue that strangers can have written

use std::fs;

use serde_json::{Value, json};

use crate::scene::{Goal, Said, command, root};

const FORM: &str = "issue/form";
const PARTS: &str =
    "### Done when\n\n- It works\n\n### Out of scope\n\nNothing\n\n### Already decided\n\nBlue";

/// Ask `issue/form` about an issue with this text.
fn form(goal: &Goal, text: &str) -> Said {
    let question = json!({"issue": {"url": "https://x.invalid/1", "title": "T", "text": text}});
    ask(goal, &question.to_string())
}

fn ask(goal: &Goal, question: &str) -> Said {
    goal.run_with_args(FORM, &["look"], question.as_bytes())
}

/// What is missing, without what it says about each
#[track_caller]
fn lacks(said: Said) -> String {
    let code = if said.out.is_empty() { 0 } else { 10 };
    let said = said.answers(code, "");
    let names = said.out.lines().map(|line| line.split(':').next().unwrap());
    names.collect::<Vec<_>>().join(",")
}

#[test]
fn issue_form_says_what_is_missing() {
    let goal = Goal::new();
    let said = form(&goal, &format!("It is broken\n\n{PARTS}")).answers(0, "");
    assert_eq!(said.out, "");
    let said = form(&goal, "Only an idea").answers(
        10,
        "Done when: how somebody can check that the work is done",
    );
    assert_eq!(lacks(said), "Done when,Out of scope,Already decided");
    let said = form(&goal, "").answers(10, "");
    assert_eq!(
        said.out,
        "The problem: what is in the way today, with what was seen
Done when: how somebody can check that the work is done
Out of scope: what is near, and not part of it
Already decided: what is settled, and why
"
    );
    assert_eq!(lacks(form(&goal, PARTS)), "The problem");
    // What strangers may have written is not repeated.
    let said = form(&goal, "SECRET\n### Out of scope\nSECRET\n### SECRET");
    assert_eq!(said.code, Some(10));
    assert!(!format!("{}{}", said.out, said.err).contains("SECRET"));
}

#[test]
fn issue_form_reads_what_the_form_on_github_makes() {
    let goal = Goal::new();
    let text = "### What is in the way?\n\nMuch\n\n### Done when\n\n_No response_\n\n### Out of scope\n\n<!-- nothing yet -->\n\n### Already decided\n\nBlue\n\n### Open questions\n\n_No response_";
    assert_eq!(lacks(form(&goal, text)), "Done when,Out of scope");
    let text = format!(
        "### What is in the way?\r\n\r\nMuch\r\n\r\n{}",
        PARTS.replace('\n', "\r\n")
    );
    assert_eq!(lacks(form(&goal, &text)), "");
    // An open question is no problem, and nobody hears that there is none.
    let text = format!("{PARTS}\n\n### Open questions for the design\n\nWhich blue?");
    assert_eq!(lacks(form(&goal, &text)), "The problem");
}

#[test]
fn issue_form_reads_headings() {
    let goal = Goal::new();
    let text =
        "Broken\n# DONE WHEN: ##\nx\n## Out of scope\n### More\ny\n###### Already decided\nz";
    assert_eq!(lacks(form(&goal, text)), "");
    // The next heading ends a part, and one that is further down does not.
    let text =
        "Broken\n## Done when\n### Other\n## Out of scope\n## Other\nx\n## Already decided\nz";
    assert_eq!(lacks(form(&goal, text)), "Done when,Out of scope");
    // These are no headings.
    let text = "Broken\n```text\n# Done when\nx\n```\n#Out of scope\nx\n**Already decided**\nx";
    assert_eq!(
        lacks(form(&goal, text)),
        "Done when,Out of scope,Already decided"
    );
    let text = format!("Broken\n~~~\n```\n# Done when\n~~~\n{PARTS}");
    assert_eq!(lacks(form(&goal, &text)), "");
    let text = "Broken\n   ## **Done when**\nx\n## Out of scope\nx\n## Already decided\nx";
    assert_eq!(lacks(form(&goal, text)), "");
    let text = "Broken\n    ## Done when\nx\n####### Out of scope\nx\n##\tAlready decided\nx";
    assert_eq!(lacks(form(&goal, text)), "Done when,Out of scope");
}

/// If the end of the code is not found, everything below it is missing.
#[test]
fn issue_form_finds_the_end_of_code() {
    let goal = Goal::new();
    for code in [
        "```make test``` fails",
        "````\n```\n````",
        "```text\n```sh\n```",
        "~~~ a`b\n~~~~",
        // No comment begins in code.
        "```\n<!--\n```",
    ] {
        let said = form(&goal, &format!("{code}\nBroken\n{PARTS}"));
        assert_eq!(said.code, Some(0), "{code}: {}{}", said.out, said.err);
    }
}

#[test]
fn issue_form_does_not_read_comments() {
    let goal = Goal::new();
    let text = "Broken\n## Done when\n<!-- How can\n# somebody\ncheck it? -->\n## Out of scope\n<!-- a -> b --> <!-- c -->\n## Already decided\n<!-- why? --> x";
    assert_eq!(lacks(form(&goal, text)), "Done when,Out of scope");
    // This one is only mentioned.
    let text = format!("The text `<!--` is shown\n{PARTS}");
    assert_eq!(lacks(form(&goal, &text)), "");
    let text =
        "<!--> x\n## Done when\n<!-- a --> <!-- b\n## Out of scope\n-->\n## Already decided\ny";
    assert_eq!(lacks(form(&goal, text)), "Done when,Out of scope");
}

/// The script read bytes in the C locale: only a blank or a tab is a blank, and only ASCII letters have a lower case. The
/// shell left out a NUL.
#[test]
fn issue_form_reads_bytes() {
    let goal = Goal::new();
    assert_eq!(lacks(form(&goal, &format!("\u{a0}\n{PARTS}"))), "");
    assert_eq!(lacks(form(&goal, &format!("\u{3000}\n{PARTS}"))), "");
    let text = "Broken\n## Done when\nx\n## ÖUT OF SCOPE\nx\n## Already decided\u{a0}\nx";
    assert_eq!(lacks(form(&goal, text)), "Out of scope,Already decided");
    // bash may warn about the NUL.
    let said = form(
        &goal,
        &format!("Broken\n{}", PARTS.replace("Done when", "Done\u{0} when")),
    );
    assert_eq!(
        (said.code, said.out.as_str()),
        (Some(0), ""),
        "{}",
        said.err
    );
    let text = format!("Broken\n{}\n\n\n", PARTS.replace("Blue", "\u{a0}"));
    assert_eq!(lacks(form(&goal, &text)), "");
    let text = format!("Broken\n{}", PARTS.replace("Blue", "\t _No response_ "));
    assert_eq!(lacks(form(&goal, &text)), "Already decided");
}

/// Strangers can have written all of the issue, and an agent often reads what the check says.
#[test]
fn issue_form_never_prints_the_issue() {
    let goal = Goal::new();
    let secret = "SECRET";
    let texts = [
        format!(
            "{secret}\n### Out of scope\n{secret}\n### {secret}\n### Open questions {secret}\n```{secret}\n"
        ),
        format!("<!-- {secret}\n### Done when {secret}:\n{secret}"),
        String::new(),
    ];
    for text in texts {
        let question = json!({"issue": {"url": format!("https://x.invalid/{secret}"), "title": secret, "text": text}});
        let said = ask(&goal, &question.to_string());
        assert_eq!(said.code, Some(10));
        assert!(
            !format!("{}{}", said.out, said.err).contains(secret),
            "{text}"
        );
    }
    let questions: [Value; 5] = [
        json!({"issue": secret}),
        json!({"issue": {"title": secret, "text": 5}}),
        json!({"issue": {"text": [secret]}}),
        json!([{"issue": {"text": secret}}]),
        json!({"issue": {"text": {secret: secret}}}),
    ];
    let questions = questions.iter().map(Value::to_string);
    let broken = [
        format!("{{\"issue\": {{\"text\": \"{secret}\"}}"),
        format!("{secret}\n"),
    ];
    for question in questions.chain(broken) {
        let said = ask(&goal, &question);
        assert!(!matches!(said.code, Some(0 | 10 | 20 | 30)), "{question}");
        assert!(
            !format!("{}{}", said.out, said.err).contains(secret),
            "{question}: {}",
            said.err
        );
    }
}

/// Whoever wants other headings copies the example and changes the list at its top, as docs/ISSUES.md says.
#[test]
fn issue_form_with_a_list_of_its_own() {
    let goal = Goal::new();
    let script = fs::read_to_string(root().join("examples/extensions").join(FORM)).unwrap();
    let mine: Vec<String> = script
        .lines()
        .map(|line| match line.starts_with("optional=") {
            true => "optional=''".into(),
            false => line.into(),
        })
        .collect();
    let copy = goal.stub("form");
    fs::write(&copy, mine.join("\n")).unwrap();
    let mut bash = command("bash");
    bash.arg(&copy).arg("look");
    let question = json!({"issue": {"text": "### What happened?\nx"}}).to_string();
    let said = Said::with_input(&mut bash, question.as_bytes());
    assert_eq!(said.code, Some(10), "{}", said.err);
    assert!(!said.out.contains("The problem"), "{}", said.out);
}

#[test]
fn issue_form_without_a_proper_question() {
    let goal = Goal::new();
    for question in ["", "no json", "{}", r#"{"issue": {"text": null}}"#, "{} {}"] {
        let said = ask(&goal, question);
        assert!(
            !matches!(said.code, Some(0 | 10 | 20 | 30)),
            "answered: {question}"
        );
        assert_eq!(said.out, "");
        assert_ne!(said.err, "", "{question}");
    }
    let said = goal.run_with_args(FORM, &[], br#"{"issue": {"text": "x"}}"#);
    said.answers(1, "usage");
}
