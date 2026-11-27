//! Stopping a preparation from another thread (#171): the launcher's Cancel.
//!
//! Every tool the pipeline runs (CMake, Ninja, the recompilers, `gt4-run`) starts through
//! [`Cancel::spawn`]. With [`Cancel::new`] each one gets a process group of its own, so
//! [`Cancel::cancel`] ends it together with what it started (the compilers under Ninja). The
//! default `Cancel`, which the `prep` command line uses, keeps the tools in the caller's group, so
//! Ctrl-C in the terminal still reaches them. The pipeline checks the flag at each step and after
//! each tool, and stops with [`Error::Cancelled`] instead of reporting the tool's signal as a
//! failure.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::{Error, Result};

/// Shared between the thread that runs the pipeline and the one that cancels it.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<State>);

#[derive(Debug, Default)]
struct State {
    /// Each tool in a process group of its own ([`Cancel::new`]).
    groups: bool,
    cancelled: AtomicBool,
    /// The process id of the tool running now, if any (also its group's with `groups`).
    child: Mutex<Option<i32>>,
}

impl Cancel {
    /// A `Cancel` whose tools run in process groups of their own, for a caller that cancels
    /// through [`Cancel::cancel`] rather than the terminal's Ctrl-C (the launcher).
    pub fn new() -> Cancel {
        Cancel(Arc::new(State {
            groups: true,
            ..State::default()
        }))
    }

    /// Asks the preparation to stop and ends the running tool (its process group with
    /// [`Cancel::new`]) with SIGTERM. The pipeline returns [`Error::Cancelled`] soon after.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        if let Some(pid) = *self.lock() {
            // SAFETY: plain syscalls on a process this preparation started and has not reaped
            // yet (`finished` clears it right after the wait).
            unsafe {
                if self.0.groups {
                    libc::killpg(pid, libc::SIGTERM);
                } else {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// [`Error::Cancelled`] once [`Cancel::cancel`] was called.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Starts `command` (in a process group of its own with [`Cancel::new`]) and remembers it
    /// for [`Cancel::cancel`]. Call [`Cancel::finished`] once the child has been waited for. The
    /// flag is checked under the same lock `cancel` takes, so a tool never starts after a cancel
    /// it missed.
    pub fn spawn(&self, command: &mut Command) -> Result<io::Result<Child>> {
        let mut running = self.lock();
        self.check()?;
        if self.0.groups {
            command.process_group(0);
        }
        let child = command.spawn();
        if let Ok(child) = &child {
            *running = Some(child.id() as i32);
        }
        Ok(child)
    }

    /// [`Cancel::spawn`] and wait for the output, like [`Command::output`].
    pub fn output(&self, command: &mut Command) -> Result<io::Result<Output>> {
        use std::process::Stdio;
        let child = self.spawn(command.stdout(Stdio::piped()).stderr(Stdio::piped()))?;
        let output = child.and_then(Child::wait_with_output);
        self.finished();
        self.check()?;
        Ok(output)
    }

    /// The tool started by [`Cancel::spawn`] has been waited for.
    pub fn finished(&self) {
        *self.lock() = None;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<i32>> {
        self.0
            .child
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn cancel_ends_the_running_tool() {
        let cancel = Cancel::new();
        let mut child = cancel
            .spawn(Command::new("sleep").arg("30"))
            .unwrap()
            .unwrap();
        let started = Instant::now();
        cancel.cancel();
        child.wait().unwrap();
        cancel.finished();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(matches!(cancel.check(), Err(Error::Cancelled)));
    }

    #[test]
    fn nothing_starts_after_a_cancel() {
        let cancel = Cancel::default();
        cancel.cancel();
        assert!(matches!(
            cancel.spawn(&mut Command::new("true")),
            Err(Error::Cancelled)
        ));
    }
}
