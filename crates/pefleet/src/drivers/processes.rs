//! The processes of the system, as `ps` lists them.

use std::collections::HashMap;

use super::program::{End, Program};
use super::{NoAnswer, Probe};

struct Process {
    parent: u32,
    group: u32,
    ended: bool,
}

pub struct Processes(HashMap<u32, Process>);

impl Processes {
    /// `None` if the list is not available.
    pub fn list(ps: &Program) -> Option<Self> {
        let (listed, table) = ps.output(&["-e", "-o", "pid=,ppid=,pgid=,stat="]);
        if !listed || table.is_empty() {
            return None;
        }
        let row = |line: &str| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let parent = fields.next()?.parse().ok()?;
            let group = fields.next()?.parse().ok()?;
            let ended = fields.next().is_some_and(|stat| stat.starts_with('Z'));
            Some((
                pid,
                Process {
                    parent,
                    group,
                    ended,
                },
            ))
        };
        Some(Processes(table.lines().filter_map(row).collect()))
    }

    pub fn group_of(&self, pid: u32) -> Option<u32> {
        self.0.get(&pid).map(|process| process.group)
    }

    /// How many processes that are alive descend from a process group without being in it.
    ///
    /// The agent and its helpers are in the foreground process group of the terminal. Commands that
    /// the agent runs as tools are descendants in other groups (observed with Claude Code).
    pub fn started_by(&self, group: u32) -> usize {
        self.0
            .values()
            .filter(|process| process.group != group && !process.ended)
            .filter(|process| {
                let mut parent = process.parent;
                for _ in 0..64 {
                    match self.0.get(&parent) {
                        Some(ancestor) if ancestor.group == group => return true,
                        Some(ancestor) => parent = ancestor.parent,
                        None => return false,
                    }
                }
                false
            })
            .count()
    }
}

/// A process that was found by its arguments
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub pid: u32,
    pub group: u32,
    /// Does its group get what is typed in its terminal? Not if it is suspended, or behind another program.
    pub in_front: bool,
}

/// The process with such arguments, and `None` if there is none. Fails if the list is not available,
/// which says nothing about the process.
///
/// Of several, the one in front counts, and then one that leads its group: an agent can start itself again as a helper.
pub(super) fn find(
    ps: &Program,
    is_it: impl Fn(&str) -> bool,
    probe: &Probe,
) -> Result<Option<Found>, NoAnswer> {
    // The arguments come last, because they can have blanks. `-ww`: as long as they are.
    let columns = "pid=,pgid=,tpgid=,stat=,args=";
    // Without that, macOS writes other characters for letters that are not ASCII.
    let mut ps = ps.clone();
    ps.env.push(("LC_ALL".into(), Some("C.UTF-8".into())));
    let said = ps.outputs(&["-e", "-ww", "-o", columns], probe);
    if said.end != End::Exited(0) || said.out.is_empty() {
        return Err(NoAnswer);
    }
    let table = String::from_utf8_lossy(&said.out);
    let found = table.lines().filter_map(|line| {
        let mut rest = line;
        let mut field = || {
            let (field, after) = rest.trim_start().split_once(char::is_whitespace)?;
            rest = after;
            Some(field)
        };
        let pid = field()?.parse().ok()?;
        let group: u32 = field()?.parse().ok()?;
        // Without a terminal it is 0 or -1.
        let front: i64 = field()?.parse().ok()?;
        let ended = field()?.starts_with('Z');
        let found = Found {
            pid,
            group,
            in_front: front == i64::from(group),
        };
        (!ended && is_it(rest)).then_some(found)
    });
    Ok(found.max_by_key(|found| (found.in_front, found.pid == found.group)))
}
