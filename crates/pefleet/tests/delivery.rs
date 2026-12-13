//! What follows from each answer of a terminal to a request, with a terminal that answers as it is told.

mod common;

use std::collections::VecDeque;
use std::sync::Mutex;

use common::{pace, warn};
use pefleet::drivers::delivery::{Delivery, deliver};
use pefleet::drivers::{
    Fact, LaunchSpec, Opening, Place, Presence, SendAnswer, StartError, Status, Terminal, Worker,
};

/// The answers that are left, whether the agent starts to work after a `send`, and the calls so far
struct Scripted {
    answers: Mutex<VecDeque<SendAnswer>>,
    works: bool,
    calls: Mutex<Vec<&'static str>>,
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
        let marker = "1".into();
        Presence::Alive { status, marker }
    }
    fn open(&self, _: &Opening) -> Result<Place, String> {
        unreachable!()
    }
    fn start(&self, _: &Worker, _: &LaunchSpec) -> Result<(), StartError> {
        unreachable!()
    }
    fn read(&self, _: &Worker) -> String {
        unreachable!()
    }
    fn process_group(&self, _: &Worker) -> Option<u32> {
        unreachable!()
    }
    fn close(&self, _: &str) -> bool {
        unreachable!()
    }
    fn notify(&self, _: &str, _: &str) {
        unreachable!()
    }
}

/// Send a request. Gives back the result, the calls, with "ask" for each question whether to go on, and how
/// many warnings there were.
fn give(answers: &[SendAnswer], works: bool) -> (Delivery, String, usize) {
    let terminal = Scripted {
        answers: Mutex::new(answers.iter().copied().collect()),
        works,
        calls: Mutex::default(),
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
    let delivery = deliver(&terminal, &worker, "Do it", &pace(), go_on, tell);
    for (n, fact) in facts.iter().enumerate() {
        let line = format!("cannot confirm that the prompt arrived (attempt {})", n + 1);
        assert_eq!(*fact, warn(&line));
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
        (delivery, seen, warnings),
        (Delivery::NotRepeated, calls, 1)
    );
    let why =
        "cannot confirm that the prompt arrived (not sent again, because it may have been typed)";
    assert_eq!(delivery.failure(), Some(why));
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
        assert_eq!(delivery.failure(), Some(why));
    }
}

#[test]
fn terminal_that_only_says_yes_gets_one_more_attempt_after_the_wait() {
    let accepted = &[SendAnswer::Accepted; 2];
    let calls = "ask look send look".into();
    assert_eq!(give(accepted, true), (ARRIVED, calls, 0));
    let calls = "ask look send look look ask look send look look".into();
    assert_eq!(give(accepted, false), (Delivery::Unconfirmed, calls, 2));
}
