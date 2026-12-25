use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

/// The settings that the rules depend on. Names, meaning and defaults are those of `PEFLEET_*`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Stands for the program of the agents and its arguments. Two agents with the same one share their usage limit. The
    /// kernel only compares it.
    pub agent: String,
    /// The kind of agent of a goal that has none of its own
    pub agent_kind: String,
    pub max_parallel: usize,
    /// How many goals can hold a resource at the same time, by its name. One, if it is not here.
    pub places: BTreeMap<String, NonZeroUsize>,
    /// Do parked goals keep their resources?
    pub park_holds: bool,
    pub timeout_min: i64,
    pub idle_grace_secs: i64,
    /// 0 turns the check of workers that look busy off.
    pub stall_secs: i64,
    pub command_wait: bool,
    /// How long a worker may sit at a dialog before its goal is parked. 0 parks at once.
    pub dialog_secs: i64,
    /// 0 means no limit.
    pub stall_command_secs: i64,
    pub worktree: bool,
    pub branch_prefix: String,
    pub watch_secs: i64,
    pub max_errands: usize,
    /// May an errand start a new worker if the one of a goal at a gate is gone?
    pub errand_new_worker: bool,
    pub verify_secs: i64,
    /// May the conditions of a gate open it? Otherwise nobody asks them.
    pub approve_if: bool,
    /// With fewer bytes free on a disk that goals use, no new one starts. 0 means that nobody looks.
    pub min_free: u64,
    /// What `{{state}}` stands for in the note of a gate, with `{{id}}` for the ID of the goal. No setting of its own:
    /// it follows from where the state is. Empty if nobody has said it, and then `{{state}}` stays.
    pub goal_state: String,
    /// Is a follower named, which says who has the next move at a gate?
    pub follows: bool,
    pub follow_source: String,
    /// Does a gate open by itself once the follower says that nothing more will happen there?
    pub follow_approves: bool,
    /// Does only a finished review open the gates at which a person looks at a change? A gate can say otherwise for itself.
    pub needs_review: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            agent: String::new(),
            agent_kind: String::new(),
            max_parallel: 2,
            places: BTreeMap::new(),
            park_holds: true,
            timeout_min: 60,
            idle_grace_secs: 120,
            stall_secs: 300,
            command_wait: true,
            // Claude Code refuses some by itself after 120. The rest is for a terminal that notices late.
            dialog_secs: 180,
            stall_command_secs: 1800,
            worktree: true,
            branch_prefix: "pefleet/".into(),
            watch_secs: 300,
            max_errands: 2,
            errand_new_worker: false,
            verify_secs: 15,
            approve_if: true,
            min_free: 5_000_000_000,
            goal_state: String::new(),
            follows: false,
            follow_source: String::new(),
            follow_approves: false,
            needs_review: false,
        }
    }
}

impl Config {
    pub(crate) fn places(&self, name: &str) -> usize {
        self.places.get(name).map_or(1, |places| places.get())
    }
}

/// Rounds in a row in which a check may put off its answer
pub const CHECK_WAITS_MAX: i64 = 10;
/// How often the work of one request may change while it is checked
pub const CHECK_MOVES_MAX: i64 = 3;
/// How often the same check may lose its pefleet
pub const CHECK_LOST_MAX: i64 = 3;
