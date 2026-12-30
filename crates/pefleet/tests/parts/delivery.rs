//! What follows from each answer of a terminal to a request, with a terminal that answers as it is told.

use crate::common;

use std::collections::VecDeque;
use std::sync::Mutex;

use common::{Stage, pace, root, script, warn, write};
use pefleet::drivers::delivery::{Delivery, Evidence, deliver, deliver_to};
use pefleet::drivers::program::Program;
use pefleet::drivers::{
    Arrival, Fact, Look, Obstacle, Opening, Place, Presence, Probe, SendAnswer, StartError, Status,
    Terminal, Worker,
};

/// The answers that are left, whether the agent starts to work after a `send`, and the calls so far
struct Scripted {
    answers: Mutex<VecDeque<SendAnswer>>,
    works: bool,
    /// Which looks at the worker get no answer, counted from 1
    silent: &'static [usize],
    calls: Mutex<Vec<&'static str>>,
    /// What the terminal shows of the worker
    screen: &'static str,
}

impl Terminal for Scripted {
    fn send(&self, _: &Worker, _: &str) -> SendAnswer {
        self.calls.lock().unwrap().push("send");
        self.answers.lock().unwrap().pop_front().unwrap()
    }
    fn state(&self, _: &Worker) -> Presence {
        let mut calls = self.calls.lock().unwrap();
        let status = match self.works && calls.contains(&"send") {
            true => Status::Working,
            false => Status::Idle,
        };
        calls.push("look");
        let looks = calls.iter().filter(|call| **call == "look").count();
        if self.silent.contains(&looks) {
            return Presence::NoAnswer;
        }
        let marker = "1".into();
        Presence::Alive { status, marker }
    }
    fn look(&self, _: &Probe) -> Look {
        unreachable!()
    }
    fn open(&self, _: &Opening) -> Result<Place, StartError> {
        unreachable!()
    }
    fn wait_for_input(&self, _: &Worker) -> Result<(), StartError> {
        unreachable!()
    }
    fn read(&self, _: &Worker) -> Option<String> {
        self.calls.lock().unwrap().push("words");
        Some(self.screen.into())
    }
    fn process_group(&self, _: &Worker) -> Option<u32> {
        unreachable!()
    }
    fn close(&self, _: &str) -> bool {
        unreachable!()
    }
    fn notify(&self, _: &str, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn cannot_notify(&self) -> Option<Obstacle> {
        unreachable!()
    }
}

/// Send a request. Gives back the result, the calls, with "ask" for each question whether to go on, and how
/// many warnings there were.
fn give(answers: &[SendAnswer], works: bool) -> (Delivery, String, usize) {
    give_in_silence(answers, works, &[])
}

fn give_in_silence(
    answers: &[SendAnswer],
    works: bool,
    silent: &'static [usize],
) -> (Delivery, String, usize) {
    give_with_evidence(answers, works, silent, None)
}

fn give_with_evidence(
    answers: &[SendAnswer],
    works: bool,
    silent: &'static [usize],
    receipt_on: Option<usize>,
) -> (Delivery, String, usize) {
    let terminal = Scripted {
        answers: Mutex::new(answers.iter().copied().collect()),
        works,
        silent,
        calls: Mutex::default(),
        screen: SCREEN,
    };
    let place = Place::default();
    let worker = Worker {
        name: "pf-a",
        place: &place,
    };
    let go_on = &mut || {
        terminal.calls.lock().unwrap().push("ask");
        true
    };
    let mut facts: Vec<Fact> = Vec::new();
    let tell = &mut |fact| facts.push(fact);
    let mut snapshot = || -> Option<Box<dyn FnMut() -> bool>> {
        let mut poll = receipt_on?;
        assert_eq!(*terminal.calls.lock().unwrap(), ["ask", "look"]);
        Some(Box::new(move || {
            poll -= 1;
            poll == 0
        }))
    };
    let delivery = deliver_to(
        &terminal,
        &worker,
        "Do it",
        &pace(),
        go_on,
        Evidence::BeforeSend(&mut snapshot),
        tell,
    );
    for (n, fact) in facts.iter().enumerate() {
        // Silence before the prompt is not the same as a prompt without a sign.
        let what = match silent.contains(&(n + 1)) {
            true => "the terminal does not answer",
            false => "cannot confirm that the prompt arrived",
        };
        assert_eq!(*fact, warn(&format!("{what} (attempt {})", n + 1)));
    }
    let calls = terminal.calls.lock().unwrap().join(" ");
    (delivery, calls, facts.len())
}

const ARRIVED: Delivery = Delivery::Arrived { sends: 1 };

#[test]
fn typed_request_is_watched_for_and_never_sent_again() {
    let typed = &[SendAnswer::Typed];
    assert_eq!(give(typed, true), (ARRIVED, "ask look send look".into(), 0));
    let calls = "ask look send look look".into();
    assert_eq!(give(typed, false), (Delivery::NotRepeated, calls, 1));
}

#[test]
fn request_that_may_have_been_typed_is_watched_for_and_never_sent_again() {
    let unknown = &[SendAnswer::Unknown];
    let calls = "ask look send look".into();
    assert_eq!(give(unknown, true), (ARRIVED, calls, 0));
    let calls = "ask look send look look".into();
    let (delivery, seen, warnings) = give(unknown, false);
    assert_eq!(
        (&delivery, seen, warnings),
        (&Delivery::NotRepeated, calls, 1)
    );
    let why =
        "cannot confirm that the prompt arrived (not sent again, because it may have been typed)";
    assert_eq!(delivery.failure("Do it").as_deref(), Some(why));
}

#[test]
fn request_that_was_not_typed_is_sent_again_at_once() {
    let answers = &[SendAnswer::NotTyped, SendAnswer::Typed];
    let calls = "ask look send ask look send look".into();
    // The agent works for another reason after the first attempt. That is no sign of the request.
    let arrived = Delivery::Arrived { sends: 2 };
    assert_eq!(give(answers, true), (arrived, calls, 1));
    let calls = "ask look send ask look send".into();
    let never = &[SendAnswer::NotTyped; 2];
    assert_eq!(give(never, false), (Delivery::Unconfirmed, calls, 2));
}

#[test]
fn second_attempt_that_may_have_been_typed_is_the_last() {
    let answers = &[SendAnswer::NotTyped, SendAnswer::Unknown];
    let calls = "ask look send ask look send look look".into();
    assert_eq!(give(answers, false), (Delivery::NotRepeated, calls, 2));
}

#[test]
fn terminal_that_refuses_at_a_dialog_is_not_asked_again() {
    // The dialog has opened since the look before it. An agent that works meanwhile changes nothing.
    for works in [false, true] {
        let (delivery, calls, warnings) = give(&[SendAnswer::AtDialog], works);
        assert_eq!((calls.as_str(), warnings), ("ask look send", 0));
        assert_eq!(delivery, Delivery::Blocked);
        let why = "the agent is waiting for an approval or an answer (prompt not sent)";
        assert_eq!(delivery.failure("Do it").as_deref(), Some(why));
    }
}

#[test]
fn terminal_that_only_says_yes_gets_one_more_attempt_after_the_wait() {
    let accepted = &[SendAnswer::Accepted; 2];
    let calls = "ask look send look".into();
    assert_eq!(give(accepted, true), (ARRIVED, calls, 0));
    let calls = "ask look send look look ask look send look look".into();
    assert_eq!(give(accepted, false), (Delivery::Unconfirmed, calls, 2));
    // Even a receipt during the second preflight prevents the warning and retry.
    let last = give_with_evidence(accepted, false, &[], Some(3));
    assert_eq!(last, (ARRIVED, "ask look send look look".into(), 0));
    for silent in [&[4][..], &[][..]] {
        let late = give_with_evidence(accepted, false, silent, Some(4));
        assert_eq!(
            late,
            (ARRIVED, "ask look send look look ask look".into(), 0)
        );
    }
}

/// Send a request to an agent that records its messages, and that starts to work after a `send` in any case, as Codex
/// seems to do while it comes up. `record` says what is in the record after so many sends. Gives back the result, the
/// calls, and what was logged.
fn give_to_recorder(
    answers: &[SendAnswer],
    record: fn(usize) -> Arrival,
) -> (Delivery, String, Vec<Fact>) {
    give_to_recorder_at(answers, record, &[], SCREEN)
}

const SCREEN: &str = "its last words\n";

/// The same, with looks that get no answer.
fn give_to_recorder_at(
    answers: &[SendAnswer],
    record: fn(usize) -> Arrival,
    silent: &'static [usize],
    screen: &'static str,
) -> (Delivery, String, Vec<Fact>) {
    let terminal = Scripted {
        answers: Mutex::new(answers.iter().copied().collect()),
        works: true,
        silent,
        calls: Mutex::default(),
        screen,
    };
    let place = Place::default();
    let worker = Worker {
        name: "pf-a",
        place: &place,
    };
    let sends = || {
        let calls = terminal.calls.lock().unwrap();
        calls.iter().filter(|call| **call == "send").count()
    };
    let mut ask = || record(sends());
    let mut facts: Vec<Fact> = Vec::new();
    let tell = &mut |fact| facts.push(fact);
    let delivery = deliver_to(
        &terminal,
        &worker,
        "Do it",
        &pace(),
        &mut || true,
        Evidence::Record(&mut ask),
        tell,
    );
    let calls = terminal.calls.lock().unwrap().join(" ");
    (delivery, calls, facts)
}

#[test]
fn status_of_an_agent_that_records_its_messages_is_no_sign() {
    let accepted = &[SendAnswer::Accepted; 2];
    let (delivery, calls, facts) = give_to_recorder(accepted, |_| Arrival::Nothing);
    assert_eq!(delivery, Delivery::NotRecorded { sends: 2 });
    let looks = "look send look look look send look look words";
    assert_eq!(calls, looks);
    let screen = warn("the screen of the worker ends with: its last words");
    assert_eq!(facts.last(), Some(&screen), "{facts:?}");
    let why = "the agent has recorded no message with the request (typed twice)";
    assert_eq!(delivery.failure("Do it").as_deref(), Some(why));
}

/// Herdr showed nothing of Codex in the first real run. The log says so, instead of saying nothing about the screen.
#[test]
fn empty_screen_of_an_agent_whose_record_never_shows_the_request_is_named() {
    let accepted = &[SendAnswer::Accepted; 2];
    let (delivery, _, facts) = give_to_recorder_at(accepted, |_| Arrival::Nothing, &[], "\n");
    assert_eq!(delivery, Delivery::NotRecorded { sends: 2 });
    let screen = warn("the screen of the worker is empty, or the terminal does not show it");
    assert_eq!(facts.last(), Some(&screen), "{facts:?}");
}

#[test]
fn request_that_is_lost_while_the_agent_comes_up_is_typed_again() {
    let accepted = &[SendAnswer::Accepted; 2];
    let record = |sends| match sends {
        2 => Arrival::Arrived,
        _ => Arrival::Nothing,
    };
    let (delivery, calls, facts) = give_to_recorder(accepted, record);
    assert_eq!(delivery, Delivery::Arrived { sends: 2 });
    assert_eq!(calls, "look send look look look send look");
    let first = warn("cannot confirm that the prompt arrived (attempt 1)");
    assert_eq!(facts, [first]);
}

#[test]
fn request_is_not_typed_again_once_the_agent_has_recorded_another_message() {
    let accepted = &[SendAnswer::Accepted; 2];
    let (delivery, calls, _) = give_to_recorder(accepted, |_| Arrival::Other);
    assert_eq!(delivery, Delivery::NotRecorded { sends: 1 });
    assert_eq!(calls, "look send look look words");
    let why = "the agent has recorded no message with the request (typed once)";
    assert_eq!(delivery.failure("Do it").as_deref(), Some(why));
}

/// If the terminal stops answering, the reason says that, and the screen is not read from it.
#[test]
fn request_whose_terminal_stops_answering_is_not_called_unrecorded() {
    let accepted = &[SendAnswer::Accepted; 2];
    let (delivery, calls, _) = give_to_recorder_at(accepted, |_| Arrival::Nothing, &[2], SCREEN);
    assert_eq!(delivery, Delivery::NotRepeated);
    assert_eq!(calls, "look send look");
}

#[test]
fn answer_of_the_agent_itself_needs_no_watch() {
    let alone = &[SendAnswer::Arrived { alone: true }];
    assert_eq!(give(alone, false), (ARRIVED, "ask look send".into(), 0));
}

#[test]
fn terminal_that_has_watched_by_itself_is_believed() {
    // The agent may work or sit at a dialog for another reason.
    for works in [false, true] {
        let found = give_with_evidence(&[SendAnswer::NoSign], works, &[], Some(1));
        assert_eq!(found, (Delivery::NotRepeated, "ask look send".into(), 1));
    }
}

#[test]
fn terminal_that_cannot_type_is_not_asked_again() {
    for works in [false, true] {
        let found = give(&[SendAnswer::CannotType], works);
        assert_eq!(found, (Delivery::NotSent, "ask look send".into(), 0));
    }
}

#[test]
fn terminal_without_the_agent_in_front_is_not_asked_again() {
    let gone = |typed| Delivery::NotInFront {
        typed,
        words: "its last words".into(),
    };
    let found = give(&[SendAnswer::NotInFront], true);
    assert_eq!(found, (gone(false), "ask look send words".into(), 0));
    let why = "the agent does not run in its terminal any more (prompt not sent): its last words";
    assert_eq!(found.0.failure("Do it").as_deref(), Some(why));
    // The first attempt may have typed it.
    let found = give(&[SendAnswer::Accepted, SendAnswer::NotInFront], false);
    let calls = "ask look send look look ask look send words".into();
    assert_eq!(found, (gone(true), calls, 1));
    let why = "the agent does not run in its terminal any more (the prompt may have been typed): its last words";
    assert_eq!(found.0.failure("Do it").as_deref(), Some(why));
}

#[test]
fn terminal_that_refuses_for_a_reason_is_not_asked_again() {
    let found = give(&[SendAnswer::Refused("it is asleep")], true);
    assert_eq!(found.0.failure("Do it").as_deref(), Some("it is asleep"));
    assert_eq!((found.1.as_str(), found.2), ("ask look send", 0));
}

#[test]
fn request_that_is_too_long_is_not_sent_again_and_its_size_is_told() {
    let found = give(&[SendAnswer::TooLong("it takes 3")], true);
    assert_eq!((found.1.as_str(), found.2), ("ask look send", 0));
    let why = "the request has 5 bytes, but it takes 3 (prompt not sent). Keep the long part in a file, and let the text only name that file";
    assert_eq!(found.0.failure("Do it").as_deref(), Some(why));
}

#[test]
fn size_is_told_if_it_may_be_why_a_request_did_not_arrive() {
    let long = "x".repeat(32 * 1024 + 1);
    let size = ". The request has 32769 bytes, which may be too much for the terminal. Keep the long part in a file, and let the text only name that file";
    for delivery in [
        Delivery::Unconfirmed,
        Delivery::NotRepeated,
        Delivery::NotSent,
    ] {
        let short = delivery.failure(&long[1..]).unwrap();
        assert_eq!(delivery.failure("Do it").as_ref(), Some(&short));
        assert_eq!(delivery.failure(&long), Some(short + size));
    }
    // These have nothing to do with the size.
    for delivery in [Delivery::Blocked, Delivery::NoAnswer] {
        assert_eq!(delivery.failure(&long), delivery.failure("Do it"));
    }
}

#[test]
fn nothing_is_typed_as_long_as_the_terminal_does_not_answer() {
    let typed = &[SendAnswer::Typed];
    let found = give_in_silence(typed, true, &[1]);
    let arrived = Delivery::Arrived { sends: 2 };
    assert_eq!(found, (arrived, "ask look ask look send look".into(), 1));
    let found = give_in_silence(typed, true, &[1, 2]);
    assert_eq!(found, (Delivery::NoAnswer, "ask look ask look".into(), 2));
}

#[test]
fn request_is_not_sent_again_if_the_terminal_stops_answering() {
    for answer in [SendAnswer::Typed, SendAnswer::Accepted] {
        let found = give_in_silence(&[answer], false, &[2]);
        let calls = "ask look send look".into();
        assert_eq!(found, (Delivery::NotRepeated, calls, 1));
        let heard = give_with_evidence(&[answer], false, &[2], Some(1));
        assert_eq!(heard, (ARRIVED, "ask look send look".into(), 0));
    }
}

/// A stand-in whose calls fail if they begin with one of these words. It notes them in the file `failed`.
fn failing(stage: &Stage, fake: &str, calls: &str) -> Program {
    let (fake, failed) = (root().join("tests").join(fake), stage.dir.join("failed"));
    let text = format!(
        "#!/usr/bin/env bash\ncase \"$* \" in {calls}) echo \"$1\" >> '{}'; cat > /dev/null; exit 1 ;; esac\nexec '{}' \"$@\"",
        failed.display(),
        fake.display()
    );
    stage.on_stage(script(&stage.dir.join("failing"), &text))
}

/// Send a request to an idle agent, and give back which calls have failed.
fn give_in_vain(stage: &Stage, terminal: &dyn Terminal) -> String {
    write(&stage.stub.join("blocks/block:1"), "pf-a\n");
    stage.agent("pf-a", "idle 1");
    let place = Place {
        pane: Some("block:1".into()),
        workspace: None,
    };
    let worker = Worker {
        name: "pf-a",
        place: &place,
    };
    let delivery = deliver(
        terminal,
        &worker,
        "Do it",
        &pace(),
        &mut || true,
        &mut |_| {},
    );
    assert_eq!(delivery, Delivery::Unconfirmed);
    common::read(&stage.dir.join("failed"))
}

#[test]
fn herdr_gets_a_second_attempt_after_a_command_that_failed() {
    let stage = Stage::new();
    let mut herdr = stage.herdr();
    herdr.program = failing(&stage, "fake-herdr", "'agent prompt '*");
    assert_eq!(give_in_vain(&stage, &herdr), "agent\nagent\n");
}

#[test]
fn rex_gets_a_second_attempt_after_a_command_that_failed() {
    for (calls, failed) in [
        ("'send '*", "send\nsend\n"),
        ("'send-key '*", "send-key\nsend-key\n"),
    ] {
        let stage = Stage::new();
        let mut rex = stage.rex();
        rex.program = failing(&stage, "fake-rex", calls);
        assert_eq!(give_in_vain(&stage, &rex), failed);
    }
}
