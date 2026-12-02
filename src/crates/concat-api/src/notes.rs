// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: notes the person at the window leaves for the agent.
//!
//! An agent over MCP only ever asks; nothing can be pushed to it. So a note
//! waits here until the agent next asks for anything: the MCP server reads
//! `feedback.read` after every tool call and hands what it got over with
//! that call's result. A note is handed over once.

use serde::{Deserialize, Serialize};

/// The most notes held. Past it the oldest delivered go first, then the
/// oldest of all: a person typing faster than an agent reads loses the
/// oldest, never the newest.
pub const HELD: usize = 100;

/// One note from the person at the window.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    /// Counts up from 1 for the window's life.
    pub id: u64,
    /// What they wrote.
    pub text: String,
    /// The playhead when they wrote it, in seconds, when they attached it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    /// The clips selected when they wrote it, when they attached them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clip_ids: Vec<String>,
    /// The project open in the window when they wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// When they wrote it, in milliseconds since the Unix epoch.
    pub written: u64,
}

/// [`crate::Request::FeedbackRead`]'s reply: the notes not handed over
/// before, oldest first.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Notes {
    /// Oldest first.
    pub notes: Vec<Note>,
}

/// The notes the window holds, and which of them were handed over.
#[derive(Debug, Default)]
pub struct NoteBook {
    /// Oldest first, each with whether it was handed over.
    notes: Vec<(Note, bool)>,
    next: u64,
}

impl NoteBook {
    /// Keeps a new note; its id is filled in. Returns the id.
    pub fn push(&mut self, mut note: Note) -> u64 {
        self.next += 1;
        note.id = self.next;
        self.notes.push((note, false));
        while self.notes.len() > HELD {
            let oldest = self
                .notes
                .iter()
                .position(|(_, delivered)| *delivered)
                .unwrap_or(0);
            self.notes.remove(oldest);
        }
        self.next
    }

    /// The notes not handed over yet, oldest first, now counted as handed
    /// over.
    pub fn take_undelivered(&mut self) -> Vec<Note> {
        self.notes
            .iter_mut()
            .filter(|(_, delivered)| !*delivered)
            .map(|(note, delivered)| {
                *delivered = true;
                note.clone()
            })
            .collect()
    }

    /// Every note held, oldest first, with whether it was handed over: for
    /// the window to show.
    pub fn all(&self) -> impl Iterator<Item = (&Note, bool)> {
        self.notes.iter().map(|(note, delivered)| (note, *delivered))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str) -> Note {
        Note {
            id: 0,
            text: text.to_owned(),
            time: None,
            clip_ids: Vec::new(),
            project: None,
            written: 0,
        }
    }

    #[test]
    fn a_note_is_handed_over_once_in_the_order_written() {
        let mut book = NoteBook::default();
        assert_eq!(book.push(note("first")), 1);
        assert_eq!(book.push(note("second")), 2);
        let taken: Vec<_> = book.take_undelivered().into_iter().map(|n| n.text).collect();
        assert_eq!(taken, ["first", "second"]);
        assert!(book.take_undelivered().is_empty());
        book.push(note("third"));
        assert_eq!(book.take_undelivered()[0].id, 3);
        assert_eq!(book.all().filter(|(_, delivered)| *delivered).count(), 3);
    }

    #[test]
    fn past_the_cap_the_oldest_delivered_go_first() {
        let mut book = NoteBook::default();
        book.push(note("read"));
        book.take_undelivered();
        for index in 0..HELD {
            book.push(note(&format!("new {index}")));
        }
        assert_eq!(book.all().count(), HELD);
        assert!(book.all().all(|(note, _)| note.text != "read"));
        assert_eq!(book.take_undelivered().len(), HELD);
    }

    #[test]
    fn a_note_reads_as_camel_case_and_leaves_out_what_was_not_attached() {
        let mut with = note("tighter cut here");
        with.time = Some(12.5);
        with.clip_ids = vec!["c1".to_owned()];
        let json = serde_json::to_value(&with).expect("JSON");
        assert_eq!(json["clipIds"][0], "c1");
        assert_eq!(json["time"], 12.5);
        let bare = serde_json::to_value(note("x")).expect("JSON");
        assert!(bare.get("time").is_none() && bare.get("clipIds").is_none());
    }
}
