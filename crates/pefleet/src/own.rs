//! Is the directory of the queue still the person's own? The answer of the start does not last: a pull, or a check that
//! lands the work of a goal, can make the directory a part of the repository while pefleet runs. So whoever is about
//! to use something in there asks again.
//!
//! The first no counts until this process ends, and it ends it as a signal does: nothing more is decided or started,
//! and the goals stay where they are. It does not go on by itself when git has forgotten the files, because they may
//! still be there. A person has to look, and start pefleet again.

use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::chain::{Chain, Halt};
use crate::engine::Engine;
use crate::place::{Standing, is_same};

/// After this, somebody hears of what git keeps waiting. And no answer counts as a no, but never the first time: a git
/// that hangs can take as long as this for one.
const PATIENCE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(100);

impl Engine {
    /// Ask right before something in the directory is used. Between the answer and the use there are only moments.
    pub fn need_own_home(&self) -> Chain<()> {
        let mut asking = Instant::now();
        let mut again = false;
        loop {
            if self.settings.stopped() {
                return Err(Halt::Stopped);
            }
            let Some(place) = &self.settings.place else {
                return Ok(());
            };
            match place.standing() {
                Standing::Own => return Ok(()),
                Standing::Tracked(why) => return Err(self.refuse(why)),
                Standing::Unknown(why) if again && asking.elapsed() >= PATIENCE => {
                    return Err(self.refuse(why));
                }
                Standing::Unknown(_) => {
                    again = true;
                    sleep(PAUSE);
                }
                Standing::Busy(lock) => {
                    self.wait_for_git(&lock);
                    asking = Instant::now();
                    again = false;
                }
            }
        }
    }

    /// It can take long without harm, such as the editor of a commit.
    fn wait_for_git(&self, lock: &Path) {
        let start = Instant::now();
        let mut told = false;
        while lock.exists() && !self.settings.stopped() {
            if !told && start.elapsed() >= PATIENCE {
                told = true;
                self.tell_busy(lock);
            }
            sleep(PAUSE);
        }
    }

    /// The answer of this moment, also while this process is ending. For what still has to be done then.
    pub fn has_own_home(&self) -> bool {
        let place = self.settings.place.as_ref();
        self.settings.refusal.get().is_none()
            && place.is_none_or(|place| matches!(place.standing(), Standing::Own))
    }

    fn refuse(&self, why: String) -> Halt {
        let _ = self.settings.refusal.set(why);
        Halt::Stopped
    }

    fn tell_busy(&self, lock: &Path) {
        let lock = lock.display();
        let why = format!(
            "another git command is at work, so no goal goes on. If there is none, remove {lock}"
        );
        self.log(&format!("WARN waiting for git: {why}"));
        self.show("pefleet is waiting for git", &why, false);
    }

    /// Tell the person that the daemon ends because of a refusal, if there is one. The whole text is for the command.
    pub fn tell_refusal(&self) {
        if self.settings.refusal.get().is_none() {
            return;
        }
        let home = self.settings.home.display();
        let [check, start] = ["check", "start"].map(|word| self.settings.command(word));
        // Without the name of the file. The repository has chosen that, and the log can be a link by now.
        let body = format!(
            "It cannot use {home} any more. The goals wait. To see why, and what to do: {check}. Then start it again: {start}"
        );
        self.log(&format!("ERROR the daemon has stopped: {body}"));
        self.show("pefleet: the daemon has stopped", &body, false);
    }

    /// Is this program in the directory of the queue, as the person has named it or after links?
    pub fn is_in_home(&self, program: &Path) -> bool {
        let path = self.settings.cwd.join(program);
        let real = path.canonicalize().unwrap_or_else(|_| path.clone());
        let home = &self.settings.cwd.join(&self.settings.home);
        [path, real]
            .iter()
            .any(|path| path.ancestors().any(|dir| is_same(dir, home)))
    }
}
