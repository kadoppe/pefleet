//! The processes of the system, from one call of `ps`.

use std::collections::HashMap;

use super::program::Program;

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
