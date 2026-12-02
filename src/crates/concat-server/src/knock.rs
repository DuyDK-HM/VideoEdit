// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: an agent asking the window to let it in.
//!
//! `concat --mcp` started by an agent finds the window's server through its
//! listing ([`crate::discovery`]). With the window open but not serving,
//! that used to mean working headless, unable to open the project on
//! screen. Now the agent knocks instead: it writes a small file beside the
//! listing, the window notices, and asks the person; their Allow turns
//! serving on, the listing appears, and the agent connects. Nothing gets
//! in without that click - a knock only asks.
//!
//! The window says it is running by holding a lock in [`presence_in`]
//! (`concat_host::lock`), which the system lets go of when it ends, crash
//! or not, so an agent never knocks on a window that is gone.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The layout this build writes and reads.
const VERSION: u32 = 1;

/// What the window answered "Not now" with.
pub const DECLINED: &str = "declined";

/// How long a knock is worth answering: a little past how long an agent
/// waits on one.
pub const FRESH: std::time::Duration = std::time::Duration::from_secs(70);

/// The knock: who asked, when, and the window's answer once it has one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Knock {
    /// The layout; see `VERSION`.
    pub version: u32,
    /// The agent's process.
    pub pid: u32,
    /// When it asked, in milliseconds since the Unix epoch.
    pub asked: u64,
    /// [`DECLINED`], or absent while nobody has answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// Where the knock lies, in the app's config folder.
pub fn path_in(config: &Path) -> PathBuf {
    config.join("automation-knock.json")
}

/// The folder whose lock the window holds while it runs.
pub fn presence_in(config: &Path) -> PathBuf {
    config.join("window")
}

/// Knocks: writes a new, unanswered knock. Returns when it asked.
pub fn ask(path: &Path) -> Result<u64, String> {
    let asked = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);
    write(
        path,
        &Knock {
            version: VERSION,
            pid: std::process::id(),
            asked,
            answer: None,
        },
    )?;
    Ok(asked)
}

/// The knock at `path`, if there is one this build reads.
pub fn read(path: &Path) -> Option<Knock> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<Knock>(&text)
        .ok()
        .filter(|knock| knock.version == VERSION)
}

/// Whether `knock` is recent enough that an agent may still be waiting.
pub fn fresh(knock: &Knock) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);
    now.saturating_sub(knock.asked) < FRESH.as_millis() as u64
}

/// Takes the knock away when this process wrote it: an agent that stops
/// waiting, or ends, leaves nothing behind for the window to ask about.
pub fn withdraw(path: &Path) {
    if read(path).is_some_and(|knock| knock.pid == std::process::id()) {
        remove(path);
    }
}

/// The person said "Not now".
pub fn decline(path: &Path) -> Result<(), String> {
    let Some(mut knock) = read(path) else {
        return Ok(());
    };
    knock.answer = Some(DECLINED.to_owned());
    write(path, &knock)
}

/// Takes the knock away: it was let in.
pub fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

fn write(path: &Path, knock: &Knock) -> Result<(), String> {
    let text = serde_json::to_string_pretty(knock)
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    crate::discovery::write_private(path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_knock_is_asked_declined_and_taken_away() {
        let scratch = tempfile::tempdir().expect("scratch");
        let path = path_in(scratch.path());
        assert_eq!(read(&path), None);
        let asked = ask(&path).expect("asks");
        let knock = read(&path).expect("there");
        assert_eq!((knock.asked, knock.answer.as_deref()), (asked, None));
        assert_eq!(knock.pid, std::process::id());
        decline(&path).expect("declines");
        assert_eq!(read(&path).expect("there").answer.as_deref(), Some(DECLINED));
        remove(&path);
        assert_eq!(read(&path), None);
        // Declining what is not there is nothing.
        decline(&path).expect("nothing to decline");
    }

    #[test]
    fn a_knock_goes_stale_and_only_its_writer_withdraws_it() {
        let scratch = tempfile::tempdir().expect("scratch");
        let path = path_in(scratch.path());
        ask(&path).expect("asks");
        assert!(fresh(&read(&path).expect("there")));
        let old = Knock {
            version: VERSION,
            pid: std::process::id().wrapping_add(1),
            asked: 1,
            answer: None,
        };
        assert!(!fresh(&old));
        write(&path, &old).expect("written");
        withdraw(&path);
        assert!(read(&path).is_some(), "another process's knock stays");
        ask(&path).expect("asks");
        withdraw(&path);
        assert_eq!(read(&path), None);
    }

    #[test]
    fn another_layout_is_not_read() {
        let scratch = tempfile::tempdir().expect("scratch");
        let path = path_in(scratch.path());
        std::fs::write(&path, r#"{"version":9,"pid":1,"asked":1}"#).expect("written");
        assert_eq!(read(&path), None);
    }
}
