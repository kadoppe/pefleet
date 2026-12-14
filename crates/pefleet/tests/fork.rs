//! Starting a program while another thread looks at the clock for the first time. This is alone in its file, because only
//! the first time in a process counts.
#![cfg(target_os = "macos")]

use std::ptr;

use pefleet::drivers::program::Program;
use pefleet::engine::local_time;

/// What the libraries of the system set up once in a process, as they note it for themselves: a number that is zero
/// before that, and a pointer. `None` if this macOS keeps it elsewhere.
fn set_up() -> Option<Vec<bool>> {
    // SAFETY: the name ends with a zero byte.
    let table = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_os_alloc_once_table".as_ptr()) };
    let table = ptr::NonNull::new(table.cast::<[usize; 2]>())?;
    // SAFETY: in the source of Apple's libplatform, the table has 100 entries of this form. It lives as long as the process.
    let entry = |i| unsafe { table.add(i).read_volatile() };
    Some((0..100).map(|i| entry(i)[0] != 0).collect())
}

/// A child that is made while another thread sets something up finds it half done, and the system ends it. That takes a
/// moment that no test can choose, so this looks at what prevents it: after the first program, nothing is left to set up.
#[test]
fn the_first_look_at_the_clock_sets_nothing_up_once_a_program_was_started() {
    assert!(Program::new("true").succeeds::<&str>(&[]));
    let before = set_up();
    local_time(0);
    if before.is_none() {
        println!("not tested: this macOS does not say what is set up");
    }
    assert_eq!(set_up(), before);
}
