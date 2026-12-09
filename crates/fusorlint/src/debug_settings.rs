//! Settings of the worker processes that the tests change through
//! environment variables. They exist in debug builds only, which the tests
//! run: a release build reads none of these variables, and its binary holds
//! none of their names. Nothing else in the tool reads a `FUSORLINT_`
//! variable.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// The stack of the worker's scanning thread, in bytes, when a test sets
/// it in KiB (`FUSORLINT_WORKER_STACK_KB`): a small stack lets a test end a
/// worker with a small file and little memory.
pub fn worker_stack() -> Option<usize> {
    imp::worker_stack()
}

/// A time limit a test sets, in whole seconds of at least 1
/// (`FUSORLINT_WORKER_TIME_LIMIT_SECS`). It can only shorten the limits of
/// the worker.
pub fn time_limit() -> Option<Duration> {
    imp::time_limit()
}

/// The program a test starts as the worker instead of this one
/// (`FUSORLINT_WORKER_PATH`).
pub fn worker_program() -> Option<PathBuf> {
    imp::worker_program()
}

/// How long the worker waits before it answers for `path`, when a test
/// sets `FUSORLINT_WORKER_DELAY` to `<milliseconds>:<end of a file name>`
/// and the name of `path` ends so.
pub fn delay_for(path: &Path) -> Option<Duration> {
    imp::delay_for(path)
}

#[cfg(debug_assertions)]
mod imp {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    fn text(name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    pub fn worker_stack() -> Option<usize> {
        text("FUSORLINT_WORKER_STACK_KB")?
            .parse::<usize>()
            .ok()?
            .checked_mul(1024)
    }

    pub fn time_limit() -> Option<Duration> {
        let secs = text("FUSORLINT_WORKER_TIME_LIMIT_SECS")?
            .parse::<u64>()
            .ok()?;
        (secs >= 1).then(|| Duration::from_secs(secs))
    }

    pub fn worker_program() -> Option<PathBuf> {
        std::env::var_os("FUSORLINT_WORKER_PATH").map(PathBuf::from)
    }

    pub fn delay_for(path: &Path) -> Option<Duration> {
        let setting = text("FUSORLINT_WORKER_DELAY")?;
        let (millis, end) = setting.split_once(':')?;
        let name = path.file_name()?.to_string_lossy();
        if end.is_empty() || !name.ends_with(end) {
            return None;
        }
        millis.parse().ok().map(Duration::from_millis)
    }
}

#[cfg(not(debug_assertions))]
mod imp {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    pub fn worker_stack() -> Option<usize> {
        None
    }

    pub fn time_limit() -> Option<Duration> {
        None
    }

    pub fn worker_program() -> Option<PathBuf> {
        None
    }

    pub fn delay_for(_: &Path) -> Option<Duration> {
        None
    }
}
