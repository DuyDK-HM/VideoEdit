// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: what an agent did to the project on screen, for the person to
//! follow - the Agent panel's list, and the clips it just touched, which
//! the timeline flashes for a moment.
//!
//! Filled on the event loop by `crate::live`, as each of the agent's calls
//! lands or is turned down; nothing here crosses a thread.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use concat_project::model::{Clip, Project};

/// The most entries kept; past it the oldest go.
const KEPT: usize = 200;

/// How long the clips an agent just touched stay marked.
pub const FLASH: Duration = Duration::from_millis(1500);

/// One of the agent's calls.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentEntry {
    /// When it was answered.
    pub at: SystemTime,
    /// What it did, in the words the window's history uses ("Trim clip").
    pub words: String,
    /// Turned down, and why; `None` when it landed.
    pub refused: Option<String>,
    /// The clips it added or changed, on the timeline on screen.
    pub clip_ids: Vec<String>,
    /// Where the first of those starts, for a click to jump to.
    pub time: Option<f64>,
}

/// The agent's calls on the project on screen, newest last.
#[derive(Debug, Default)]
pub struct AgentLog {
    entries: VecDeque<AgentEntry>,
    /// The clips to mark, and until when.
    flash: Vec<String>,
    flash_until: Option<Instant>,
    /// Bumped on every entry, so the panel knows to redraw.
    pub generation: u64,
}

impl AgentLog {
    /// Notes a call that landed, with the clips it changed.
    pub fn landed(&mut self, words: String, clip_ids: Vec<String>, time: Option<f64>) {
        if !clip_ids.is_empty() {
            self.flash = clip_ids.clone();
            self.flash_until = Some(Instant::now() + FLASH);
        }
        self.push(AgentEntry {
            at: SystemTime::now(),
            words,
            refused: None,
            clip_ids,
            time,
        });
    }

    /// Notes a call that was turned down, and why.
    pub fn refused(&mut self, words: String, why: String) {
        self.push(AgentEntry {
            at: SystemTime::now(),
            words,
            refused: Some(why),
            clip_ids: Vec::new(),
            time: None,
        });
    }

    fn push(&mut self, entry: AgentEntry) {
        self.entries.push_back(entry);
        while self.entries.len() > KEPT {
            self.entries.pop_front();
        }
        self.generation += 1;
    }

    /// Every entry, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &AgentEntry> {
        self.entries.iter()
    }

    /// The clips to mark just now; empty once [`FLASH`] has passed.
    pub fn flashing(&self, now: Instant) -> &[String] {
        match self.flash_until {
            Some(until) if now < until => &self.flash,
            _ => &[],
        }
    }

    /// Forgets everything: another project came on screen.
    pub fn clear(&mut self) {
        *self = AgentLog {
            generation: self.generation + 1,
            ..AgentLog::default()
        };
    }
}

/// The clips of the timeline on screen that `after` has and `before` did
/// not, or has changed - each clip is shared between versions of the
/// document until an edit replaces it, so a changed clip is a new `Arc`.
/// Ordered by where they start; with the earliest start.
pub fn touched(before: &Project, after: &Project) -> (Vec<String>, Option<f64>) {
    let was: HashMap<&str, &Arc<Clip>> = before
        .active()
        .clips
        .iter()
        .map(|clip| (clip.id.as_str(), clip))
        .collect();
    let mut changed: Vec<&Arc<Clip>> = after
        .active()
        .clips
        .iter()
        .filter(|clip| {
            was.get(clip.id.as_str())
                .is_none_or(|old| !Arc::ptr_eq(old, clip))
        })
        .collect();
    changed.sort_by(|a, b| a.start.total_cmp(&b.start));
    let time = changed.first().map(|clip| clip.start);
    (changed.into_iter().map(|clip| clip.id.clone()).collect(), time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landed_call_marks_its_clips_for_a_moment() {
        let mut log = AgentLog::default();
        log.landed("Trim clip".to_owned(), vec!["c1".to_owned()], Some(2.0));
        let now = Instant::now();
        assert_eq!(log.flashing(now), ["c1".to_owned()]);
        assert!(log.flashing(now + FLASH + Duration::from_millis(1)).is_empty());
        assert_eq!(log.generation, 1);
    }

    #[test]
    fn a_refusal_is_listed_and_marks_nothing() {
        let mut log = AgentLog::default();
        log.refused("Add clip".to_owned(), "paused".to_owned());
        assert!(log.flashing(Instant::now()).is_empty());
        let entry = log.entries().next().expect("one entry");
        assert_eq!(entry.refused.as_deref(), Some("paused"));
    }

    #[test]
    fn the_list_keeps_the_newest() {
        let mut log = AgentLog::default();
        for index in 0..KEPT + 5 {
            log.refused(format!("call {index}"), String::new());
        }
        assert_eq!(log.entries().count(), KEPT);
        assert_eq!(log.entries().next().expect("first").words, "call 5");
        log.clear();
        assert_eq!(log.entries().count(), 0);
    }
}
