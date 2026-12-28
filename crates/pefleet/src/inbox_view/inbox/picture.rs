//! What `inbox` looks like: the list, the text of the chosen entry, the lines for an answer, and the keys.

use serde_json::Value;

use super::super::full::{AMBER, BG, DIM, GREEN, INK, MID, RED};
use super::super::object::{diff, list, text as text_of};
use super::super::rows::{Place, cut, flow, keys};
use super::super::signs::Signs;
use super::super::{DIFF, LEAST, too_small};
use super::Say;
use super::entries::{
    CLOSED, Entries, Entry, FOR_OTHERS, FOR_WORKER, PAUSED, Recovery, entries, how_many, pages,
    problems, queue_names, recoveries,
};
use super::reader::{Held, Mode, Reader, Writes};
use crate::screen::{Grid, Style, columns};

/// From this width on, the text is beside the list, and not below it.
pub const WIDE: usize = 100;
/// Below this, there is only room for one of the two.
const BOTH: (usize, usize) = (60, 16);
/// The most columns of the list beside the text, and of the text. Longer lines are hard to read.
const LIST: usize = 46;
const TEXT: usize = 90;
/// The most lines of a text that can be seen while somebody writes it
const LINES: usize = 6;

/// The lines above the keys, for what the person is asked or writes there
#[derive(Default)]
struct Prompt {
    incomplete: bool,
    rows: Vec<(usize, String, Style)>,
    /// Its column, and its line among the rows
    cursor: Option<(usize, usize)>,
}

fn scope(held: &Held) -> &'static str {
    if held.value["issue_scope"]["command"].is_string() {
        "\nTarget stays Building. See ISSUE SCOPE for the whole issue."
    } else {
        ""
    }
}

fn landing(held: &Held) -> String {
    let offer = &held.value["land"];
    let queue = held
        .entry()
        .queue
        .map(|q| format!(" in {q}"))
        .unwrap_or_default();
    format!(
        "Land locally on {}? Goal {}, gate {}{queue}. Reviewed commit {}.\nThis goal only. Normal checks apply. No push or publication.",
        text_of(offer, "program"),
        text_of(offer, "goal"),
        text_of(offer, "step"),
        text_of(offer, "commit")
    )
}

fn prompt(reader: &mut Reader, (width, height): (usize, usize)) -> Prompt {
    let mut prompt = Prompt::default();
    if let Mode::Compare(held, preview, top) = &mut reader.mode {
        let mut lines = flow(text_of(preview, "message"), width - 2);
        let action = if preview["equal"] == true {
            format!(
                "Finish review of {} at {}? This approves nothing.",
                held.entry().name,
                text_of(&held.value, "commit")
            )
        } else {
            "Review the current change with r after Esc.".into()
        };
        lines.extend(flow(&action, width - 2));
        let page = height / 2;
        *top = (*top).min(lines.len().saturating_sub(page));
        prompt.incomplete = *top + page < lines.len();
        prompt.rows.extend(
            lines
                .into_iter()
                .skip(*top)
                .take(page)
                .map(|line| (1, line, Style::bold(INK))),
        );
        return prompt;
    }
    let mut say = |text: &str, style: Style, most: usize| {
        for line in flow(text, width - 2).into_iter().take(most) {
            prompt.rows.push((1, line, style));
        }
    };
    let mut confirm = |question: &str, require_all: bool| {
        prompt.incomplete = require_all && flow(question, width - 2).len() > height / 2;
        let message = if prompt.incomplete {
            "Enlarge the terminal to confirm or press Esc."
        } else {
            question
        };
        say(message, Style::bold(INK), height / 2);
    };
    let note = reader.note.as_deref();
    match &reader.mode {
        Mode::Look => {
            if let Some(reason) = reader.last.as_ref().and_then(|last| last.handoff.as_ref()) {
                say("Saved. Return to the original chat.", Style::bold(INK), 1);
                let undo = if columns(reason) + 17 <= width - 2 {
                    "u takes it back"
                } else {
                    "u undo"
                };
                say(&format!("{reason}. {undo}"), Style::bold(INK), 1);
            } else if let Some(note) = note {
                say(note, Style::bold(INK), 2);
            }
        }
        Mode::Landing(held, _) | Mode::Ask(held, Say::Land) => {
            let mut question = landing(held);
            question.push_str(scope(held));
            if matches!(reader.mode, Mode::Landing(..)) {
                question.push_str(
                    "\nL to approve locally, Enter to send y as text to the agent, Esc to edit.",
                );
            }
            confirm(&question, true);
        }
        Mode::Ask(held, answer) => {
            let entry = held.entry();
            let title = entry.title();
            let changed = match text_of(&held.value, "fit") {
                "changed" => "The work has changed since. ",
                _ => "",
            };
            let question = match answer {
                Say::Land => unreachable!("landing uses its own prompt"),
                Say::Retry => format!(
                    "Retry once without landing? {} at {} with {}",
                    entry.name,
                    text_of(&held.value["retry"], "commit"),
                    text_of(&held.value["retry"], "program")
                ),
                Say::Yes if entry.is_for_pefleet() => to_approve(&entry) + scope(held),
                Say::Yes => format!("Answer yes to \"{title}\"?"),
                Say::No => format!("Answer no to \"{title}\"?"),
                Say::Option(n) => {
                    let options = entry.options();
                    let option = options.get(n - 1).copied().unwrap_or_default();
                    format!("Answer {n}, \"{option}\", to \"{title}\"?")
                }
                // Neither of the two is asked about.
                Say::Text(_) | Say::Reject(_) | Say::Ask(_) | Say::Back => String::new(),
            };
            confirm(
                &format!("{changed}{question}"),
                matches!(answer, Say::Yes) && !scope(held).is_empty(),
            );
        }
        Mode::Write(held, field) => {
            let entry = held.entry();
            let along = match entry.comments() {
                "" => String::new(),
                comments => format!(" with {comments}"),
            };
            let title = match held.writes {
                Writes::Ask => {
                    format!("Ask the worker of {}. It changes nothing", entry.name)
                }
                Writes::Reject if entry.asks() => {
                    format!("Your answer for the worker of {}{along}", entry.name)
                }
                Writes::Reject => {
                    let back_to = text_of(&held.value["verdict"], "back_to");
                    let ask = match along.is_empty() {
                        true => "What has to change?",
                        false => "Anything to add?",
                    };
                    format!("Send {} back to {back_to}{along}. {ask}", entry.name)
                }
                Writes::Answer => {
                    let to = entry.program().unwrap_or("the agent");
                    format!("To {to}, about \"{}\"", entry.title())
                }
            };
            let typed_y = held.writes == Writes::Answer && field.text() == "y";
            let title = match note {
                Some(note) => format!("! {note}"),
                None if typed_y && held.can_offer_land() => {
                    "Enter to choose local approval or a text reply.".into()
                }
                None if typed_y && held.value["land_unavailable"].is_string() => {
                    format!(
                        "Enter sends text. {}",
                        text_of(&held.value, "land_unavailable")
                    )
                }
                None if field.is_full() => "! 4000 characters at most".into(),
                None => title,
            };
            if typed_y && (held.can_offer_land() || held.value["land_unavailable"].is_string()) {
                say(
                    &title,
                    Style::bold(INK),
                    (height / 2).saturating_sub(1).max(1),
                );
            } else {
                say(&cut(&title, width - 2), Style::bold(INK), 1);
            }
            let (rows, (x, y)) = field.rows(width - 4);
            let most = LINES.min((height / 2).saturating_sub(1)).max(1);
            let first = y.saturating_sub(most / 2);
            let first = first.min(rows.len().saturating_sub(most));
            let top = prompt.rows.len();
            for row in rows.into_iter().skip(first).take(most) {
                prompt.rows.push((3, row, INK.into()));
            }
            prompt.cursor = Some((3 + x, top + y - first));
        }
        Mode::Pick(_, parts, why) => {
            let names = parts.iter().zip(1..10);
            let names: String = names.map(|(name, n)| format!("{n} {name}  ")).collect();
            let why = why.as_ref().map(|why| format!("{why}. "));
            let more = match parts.len() > 9 {
                true => " The others: pefleet review with --part",
                false => "",
            };
            let question = format!(
                "{}Review which? {names}0 the whole, without what only the parts have.{more}",
                why.unwrap_or_default()
            );
            say(&question, Style::bold(INK), height / 2);
        }
        Mode::Again(_, _, question) => say(question, Style::bold(INK), height / 2),
        Mode::Compare(..) => {}
    }
    prompt
}

/// What a yes at a gate does
fn to_approve(entry: &Entry) -> String {
    let name = &entry.name;
    let commit = match entry.commit() {
        "" => String::new(),
        commit => format!(" at {commit}"),
    };
    if entry.value["no_pr"].is_object() {
        return format!("Finish {name} without a PR{commit} and skip the listed work?");
    }
    let next = match text_of(&entry.value["verdict"], "next") {
        "" => "Then it is done.".into(),
        next => format!("Next: {next}."),
    };
    // What the person has written there would get lost without a word.
    let mut lost = match entry.comments() {
        "" => String::new(),
        comments => format!(" Nobody gets the {comments}."),
    };
    if entry.is_in_review() {
        lost += " A review of it is still open.";
    }
    match entry.value["card"].is_object() {
        _ if entry.is_parked() => format!("Accept {name}{commit}, as accept does? {next}{lost}"),
        true if entry.asks() => {
            format!("Take all recommendations for {name}{commit}? {next}{lost}")
        }
        true => format!("Approve {name}{commit}? {next}{lost}"),
        false => format!("Nobody has looked at {name} for you. Approve it{commit}? {next}{lost}"),
    }
}

/// Everything that decides the picture
pub struct Look<'a> {
    pub size: (usize, usize),
    pub now: i64,
    /// `hh:mm`
    pub clock: &'a str,
    pub signs: Signs,
    pub sandbox: bool,
    pub here: bool,
}

pub fn draw(objects: &[&Value], look: &Look, reader: &mut Reader) -> Grid {
    let (width, height) = look.size;
    let mut grid = if width < LEAST.0 || height < LEAST.1 {
        reader.reads = false;
        too_small(look.size)
    } else {
        let names = queue_names(objects);
        let entries = reader.divide(entries(objects, &names));
        if let Some(selection) = &mut reader.selection {
            selection.refresh(&entries);
            reader.reads = true;
            let mut grid = selection.draw(look.size, look.sandbox);
            look.signs.replace(&mut grid);
            return grid;
        }
        reader.settle(&entries);
        picture(
            &entries,
            &problems(objects, &names, look.now),
            &recoveries(objects),
            &super::entries::inspections(objects, look.now),
            look,
            reader,
        )
    };
    look.signs.replace(&mut grid);
    grid
}

fn picture(
    all: &Entries,
    problems: &[(String, bool)],
    warnings: &[Recovery],
    inspections: &[String],
    look: &Look,
    reader: &mut Reader,
) -> Grid {
    let (width, height) = look.size;
    let entries = &all.shown[..];
    let mut grid = Grid::new(width, height, BG);
    let heading = match (look.here, width) {
        (false, _) => "pefleet inbox",
        (true, 0..60) => "inbox --here",
        (true, _) => "pefleet inbox --here",
    };
    let mut x = grid.put(1, 0, heading, Style::bold(GREEN)) + 3;
    if look.sandbox {
        x = grid.put(x, 0, "SANDBOX", Style::bold(AMBER)) + 3;
    }
    let room = width - columns(look.clock) - 1;
    grid.put(room, 0, look.clock, Style::bold(INK));
    let left = room.saturating_sub(x + 1);
    let count = cut(&how_many(all, problems, reader.shows_all, left), left);
    grid.put(x, 0, &count, if entries.is_empty() { MID } else { INK });
    let mut y = 1;
    if !problems.is_empty() {
        let all: Vec<&str> = problems.iter().map(|(text, _)| text.as_str()).collect();
        let is_bad = problems.iter().any(|(_, is_bad)| *is_bad);
        let color = if is_bad { RED } else { AMBER };
        grid.put(1, 1, "!", Style::bold(color));
        grid.put(3, 1, &cut(&all.join("   "), width - 4), INK);
        y = 2;
    }
    let prompt = prompt(reader, look.size);
    let both = width >= BOTH.0 && height >= BOTH.1;
    let min_body = if both && width < WIDE { 5 } else { 1 };
    if !warnings.is_empty() && height >= y + prompt.rows.len() + 2 + min_body {
        let message = match warnings {
            [one] => {
                let short = format!("pefleet monitor status · {}", one.summary);
                let full = format!("{short}. {}", one.action);
                if columns(&full) <= width - 4 {
                    full
                } else if columns(&short) <= width - 4 {
                    short
                } else {
                    format!("{}: pefleet monitor status", one.compact)
                }
            }
            many => format!("{} gaps: pefleet inbox | cat", many.len()),
        };
        grid.put(1, y, "!", Style::bold(AMBER));
        grid.put(3, y, &cut(&message, width - 4), INK);
        y += 1;
    }
    if !inspections.is_empty() && height >= y + prompt.rows.len() + 2 + min_body {
        let message = match inspections {
            [one] => one.clone(),
            many => format!(
                "Idle Building in {} queues · pefleet inbox | cat",
                many.len()
            ),
        };
        grid.put(1, y, &cut(&message, width - 2), MID);
        y += 1;
    }
    let body = Place {
        x: 0,
        y,
        width,
        height: height - y - 1 - prompt.rows.len(),
    };
    // From the whole size, so that nothing jumps when the person begins to write
    let (beside, text) = if !both {
        let text = reader.open.then_some(Place {
            x: 1,
            width: width - 2,
            ..body
        });
        (text.is_none().then_some(body), text)
    } else if width >= WIDE {
        let left = LIST.min(width * 2 / 5);
        for y in body.y..body.y + body.height {
            grid.set(left - 1, y, '│', DIM, None, false);
        }
        // A line of air, as above the text of a page
        let (y, height) = (body.y + 1, body.height - 1);
        let list = Place {
            y,
            width: left - 1,
            height,
            ..body
        };
        let x = left + 1;
        (
            Some(list),
            Some(Place {
                x,
                y,
                width: TEXT.min(width - x - 1),
                height,
            }),
        )
    } else {
        let rows = list_rows(entries).len().max(1);
        let lines = rows.min((body.height / 4).max(3));
        grid.put(0, body.y + lines, &"─".repeat(width), DIM);
        let list = Place {
            height: lines,
            ..body
        };
        let y = body.y + lines + 1;
        (
            Some(list),
            Some(Place {
                x: 1,
                y,
                width: TEXT.min(width - 2),
                height: body.y + body.height - y,
            }),
        )
    };
    if let Some(place) = beside {
        put_list(&mut grid, entries, place, look.now, reader);
    }
    let mut lines = None;
    if let Some(place) = text {
        lines = put_text(&mut grid, entries, place, look.now, reader);
        if entries.is_empty() {
            let mut text = match problems.iter().any(|(_, is_bad)| *is_bad) {
                true => "Not every queue can be read, so something may need you all the same.",
                false if !inspections.is_empty() => "No pending decisions.",
                false => "Nothing needs you.",
            }
            .to_string();
            match all.hidden.len() {
                0 => {}
                1 => text += "\nh shows 1 that waits for somebody else.",
                many => text += &format!("\nh shows {many} that wait for somebody else."),
            }
            for (line, y) in flow(&text, place.width).iter().zip(place.y..height - 1) {
                grid.put(place.x, y, line, MID);
            }
        }
    }
    reader.reads = text.is_some() && !prompt.incomplete;
    for ((x, text, style), y) in prompt.rows.iter().zip(body.y + body.height..) {
        if *x > 1 {
            grid.put(1, y, "│", GREEN);
        }
        grid.put(*x, y, text, *style);
    }
    if let Some((x, line)) = prompt.cursor {
        grid.cursor = Some((x, body.y + body.height + line));
    }
    let help = match &reader.mode {
        Mode::Compare(_, preview, _) => {
            let mut help = vec![(0, ("j/k", "scroll")), (0, ("esc", "back"))];
            if !prompt.incomplete && preview["equal"] == true {
                help.insert(0, (0, ("enter", "finish review")));
            }
            help
        }
        _ if prompt.incomplete => vec![(0, ("esc", "back"))],
        Mode::Landing(..) => vec![
            (0, ("L", "approve")),
            (0, ("enter", "text")),
            (0, ("esc", "edit")),
        ],
        Mode::Look => help(all, reader, both, lines.is_some()),
        Mode::Ask(..) => vec![(0, ("enter", "send")), (0, ("esc", "cancel"))],
        Mode::Pick(..) => vec![(0, ("0-9", "open")), (0, ("esc", "cancel"))],
        Mode::Again(..) => vec![(0, ("enter", "open anew")), (0, ("esc", "cancel"))],
        Mode::Write(..) => vec![
            (0, ("enter", "send")),
            (1, ("^J", "new line")),
            (1, ("^G", "editor")),
            (0, ("esc", "close")),
        ],
    };
    let end = put_help(&mut grid, height - 1, help);
    if let Some(lines) = lines.filter(|lines| end + 2 + columns(lines) < width) {
        grid.put(width - columns(&lines) - 1, height - 1, &lines, MID);
    }
    grid
}

/// A key and what it does, with how easily one can do without reading that. 0 is always there.
type Help = (u8, (&'static str, &'static str));

fn help(entries: &Entries, reader: &Reader, both: bool, is_cut: bool) -> Vec<Help> {
    let chosen = entries.shown.get(reader.at);
    let is_list = !both && !reader.open;
    let is_alone = !both && reader.open;
    let mut help: Vec<Help> = Vec::new();
    help.extend(is_alone.then_some((1, ("esc", "back"))));
    help.push((3, ("j/k", "choose")));
    help.extend(is_list.then_some((1, ("enter", "read"))));
    if let Some(entry) = chosen.filter(|_| reader.can_answer && reader.reads) {
        help.extend((entry.value["selectable"] == true).then_some((1, ("f", "fixes"))));
        let has_yes = entry.offers("yes") && !reader.has_changed;
        help.extend(entry.offers("land").then_some((1, ("L", "land locally"))));
        help.extend(entry.offers("retry").then_some((1, ("T", "retry once"))));
        help.extend(has_yes.then_some((2, ("y", "yes"))));
        const YES_IS: [&str; 7] = ["", "as 1", "as 2", "as 3", "as 4", "as 5", "as 6"];
        let yes_is = entry.yes_is().and_then(|number| YES_IS.get(number));
        help.extend(yes_is.map(|what| (2, ("y", *what))));
        help.extend(entry.offers("no").then_some((2, ("n", "no"))));
        const PICK: [&str; 7] = ["", "1", "1-2", "1-3", "1-4", "1-5", "1-6"];
        let pick = PICK.get(entry.options().len());
        let pick = pick.filter(|pick| !pick.is_empty());
        help.extend(pick.map(|pick| (2, (*pick, "pick"))));
        help.extend(entry.offers("text").then_some((2, ("a", "write"))));
        help.extend(entry.offers("ask").then_some((4, ("?", "ask"))));
        help.extend(
            reader
                .back_to(entries)
                .is_some()
                .then_some((2, ("u", "take back"))),
        );
        help.extend(entry.can_be_reviewed().then_some((3, ("r", "review"))));
        if entry.can_pause() {
            let what = if entry.is_paused() {
                "unpause"
            } else {
                "pause"
            };
            help.push((5, ("p", what)));
        }
    }
    help.extend(is_cut.then_some((4, ("space", "more"))));
    help.extend((reader.top > 0 && !is_list).then_some((6, ("b", "up"))));
    let has_diff = chosen.is_some_and(|entry| diff(entry.value).is_some());
    help.extend(has_diff.then_some((5, DIFF)));
    let what = if reader.shows_all { "hide" } else { "hidden" };
    let has_hidden = entries.elsewhere() != (0, 0, 0);
    help.extend(has_hidden.then_some((1, ("h", what))));
    help.push((0, ("q", "quit")));
    help
}

/// Put there what has room, the most important first, and return the column after it.
fn put_help(grid: &mut Grid, y: usize, mut help: Vec<Help>) -> usize {
    let between = if grid.width < 45 { 2 } else { 3 };
    loop {
        let wide = help
            .iter()
            .map(|(_, (key, what))| columns(key) + 1 + columns(what));
        let end = 1 + wide.sum::<usize>() + between * help.len().saturating_sub(1);
        let least = help.iter().map(|(order, _)| *order).max().unwrap_or(0);
        if end <= grid.width || least == 0 {
            let all: Vec<_> = help.into_iter().map(|(_, item)| item).collect();
            keys(grid, y, &all);
            return end;
        }
        if let Some(at) = help.iter().rposition(|(order, _)| *order == least) {
            help.remove(at);
        }
    }
}

/// A line of the list: a title, an entry by its place, or nothing
enum Line {
    Title(&'static str),
    Entry(usize),
    Blank,
}

/// What stands above the entries of a rank
pub fn title(rank: i64) -> &'static str {
    match rank {
        0 => "QUICK DECISIONS",
        1 => "NEEDS YOU FIRST",
        3 => "YOU HAVE ANSWERED",
        CLOSED => "CLOSED WITH A REPORT",
        FOR_OTHERS => "WAIT FOR OTHERS",
        FOR_WORKER => "WAIT FOR THEIR WORKER",
        PAUSED => "PAUSED",
        _ => "NEEDS YOU",
    }
}

fn list_rows(entries: &[Entry]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut rank = None;
    for (at, entry) in entries.iter().enumerate() {
        if rank != Some(entry.rank) {
            if rank.is_some() {
                lines.push(Line::Blank);
            }
            lines.push(Line::Title(title(entry.rank)));
            rank = Some(entry.rank);
        }
        lines.push(Line::Entry(at));
    }
    lines
}

/// Put the part of the list there that has room. The chosen entry is always in it, with the title of its section above
/// it. How many entries are missing is in the last line.
fn put_list(grid: &mut Grid, entries: &[Entry], place: Place, now: i64, reader: &Reader) {
    let mut lines = list_rows(entries);
    let is_cut = lines.len() > place.height;
    // A list that is cut has at least three lines: a title, the chosen entry, and how many are missing.
    let room = place.height - usize::from(is_cut);
    let mut first = 0;
    if is_cut {
        let is_at = |line: &Line| matches!(line, Line::Entry(at) if *at == reader.at);
        let chosen = lines.iter().position(is_at).unwrap_or(lines.len() - 1);
        // What was answered or waits for others does not push out what needs the person, unless they go down to it.
        let needs = |line: &Line| matches!(line, Line::Entry(at) if entries[*at].needs_person());
        let end = lines.iter().rposition(needs).map_or(0, |at| at + 1);
        let least = (chosen + 1).saturating_sub(room);
        // Further down, where nothing needs the person any more, the chosen one gets back to the middle step by step.
        first = (least + least.saturating_sub(end))
            .max(end.saturating_sub(room))
            .min(chosen.saturating_sub(room / 2))
            .min(lines.len() - room)
            .max(least);
        // The first line is for a title. If nothing of its section would be below it, the next section begins there.
        if matches!(lines[first + 1], Line::Blank) {
            first += 1;
        }
        if matches!(lines[first], Line::Blank) {
            first += 1;
        }
        if let Line::Entry(at) = lines[first] {
            lines[first] = Line::Title(title(entries[at].rank));
        }
    }
    let shown = &lines[first..lines.len().min(first + room)];
    for (line, y) in shown.iter().zip(place.y..) {
        match line {
            Line::Blank => {}
            Line::Title(title) => drop(grid.put(place.x + 1, y, title, Style::bold(INK))),
            Line::Entry(at) => {
                put_entry(grid, &entries[*at], (place.x, y), place.width, now, reader)
            }
        }
    }
    if is_cut {
        let mut there = shown.iter().filter_map(|line| match line {
            Line::Entry(at) => Some(*at),
            _ => None,
        });
        let above = there.next().unwrap_or(0);
        let below = entries.len() - 1 - there.next_back().unwrap_or(above);
        let text = match (above, below) {
            (0, below) => format!("{below} more below"),
            (above, 0) => format!("{above} more above"),
            (above, below) => format!("{above} more above, {below} below"),
        };
        grid.put(place.x + 1, place.y + room, &text, MID);
    }
}

/// The name, how many wait, what it is, and since when
fn put_entry(
    grid: &mut Grid,
    entry: &Entry,
    (x, y): (usize, usize),
    width: usize,
    now: i64,
    reader: &Reader,
) {
    let is_chosen = reader.chosen.as_ref() == Some(&entry.key);
    if is_chosen {
        grid.put(x, y, "▌", Style::bold(GREEN));
    }
    let end = x + width - 1;
    let age = entry.since.map_or("?".into(), |since| short(now - since));
    grid.put(end - columns(&age), y, &age, MID);
    let kind = end - 12;
    grid.put(kind, y, entry.kind(), if is_chosen { INK } else { MID });
    let waiting = match list(entry.value, "holds_up").len() {
        _ if entry.value["login_pending"] == true => "no login".into(),
        _ if entry.value["direct"].as_u64().unwrap_or(0) > 0 => {
            format!("{} direct", entry.value["direct"])
        }
        0 => String::new(),
        1 => "1 waits".into(),
        many => format!("{many} wait"),
    };
    let mut room = kind - 1;
    if !waiting.is_empty() {
        room = room.saturating_sub(columns(&waiting).max(7) + 1);
        grid.put(room + 1, y, &waiting, Style::bold(INK));
    }
    let stale = list(&entry.value["review"], "list")
        .iter()
        .any(|r| r["state"] == "open" && r["has_moved"] == true);
    let mark = if stale {
        " stale"
    } else if reader.is_new(entry) {
        " new"
    } else {
        ""
    };
    let name = entry.label(room.saturating_sub(x + 1 + columns(mark)));
    let style = if is_chosen {
        Style::bold(INK)
    } else {
        INK.into()
    };
    let after = grid.put(x + 1, y, &name, style);
    grid.put(after, y, mark, Style::bold(GREEN));
}

/// A duration with one unit, because a list is read at a glance
fn short(secs: i64) -> String {
    match secs.max(0) {
        secs @ 0..60 => format!("{secs}s"),
        secs @ 60..3600 => format!("{}m", secs / 60),
        secs @ 3600..86400 => format!("{}h", secs / 3600),
        secs => format!("{}d", secs / 86400),
    }
}

/// Put the text of the chosen entry there. If it does not fit, this says which lines they are.
fn put_text(
    grid: &mut Grid,
    entries: &[Entry],
    place: Place,
    now: i64,
    reader: &mut Reader,
) -> Option<String> {
    let held = match &reader.mode {
        Mode::Write(held, _) if held.is_gone => Some(held.entry()),
        _ => None,
    };
    let entry = held.as_ref().or(entries.get(reader.at))?;
    let rows = pages(entry, place.width, now, reader.reading());
    reader.last_top = rows.len().saturating_sub(place.height);
    // Two lines stay, so that the eye finds where it was.
    reader.page = place.height.saturating_sub(2).max(1);
    // The text can be a shorter one by now, or have more room.
    reader.top = reader.top.min(reader.last_top);
    let shown = rows.iter().skip(reader.top);
    for (row, y) in shown.zip(place.y..place.y + place.height) {
        for piece in row {
            grid.put(place.x + piece.x, y, &piece.text, piece.style);
        }
    }
    let end = (reader.top + place.height).min(rows.len());
    (reader.last_top > 0).then(|| format!("lines {}-{end} of {}", reader.top + 1, rows.len()))
}
