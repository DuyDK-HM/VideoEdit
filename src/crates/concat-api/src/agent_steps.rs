// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: whose steps sit on top of the window's undo history.
//!
//! In live mode the window and a script share one history. A script's
//! `edit.undo` must only ever take back the script's own edits: undoing
//! after the person has edited would quietly throw their work away. The
//! window counts every change to the document (its revision), so it is
//! enough to remember the revision the script's last step left behind. If
//! the document is still at that revision, nothing happened in between and
//! the steps on top are the script's; if it has moved, someone else changed
//! the project and the script's steps are no longer the top of anything.
//!
//! Plain numbers in, a yes or a sentence out, so the bookkeeping is tested
//! here and the window only feeds it revisions.

/// The script's steps on top of the window's history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentSteps {
    /// The script's edits on top of the undo stack, newest first.
    on_top: usize,
    /// The script's edits undone and still waiting on the redo stack.
    undone: usize,
    /// The revision the script's last step left the document at; `None`
    /// before the script's first step.
    left_at: Option<u64>,
}

/// The reason a script may not step the history just now.
pub const SINCE: &str =
    "the person at the window has changed the project since your last edit, so undo or redo would change their work: ask them, or make a new edit instead";

impl AgentSteps {
    /// A script's edit landed: the document went from `before` to `after`.
    /// An edit on top of the script's own extends its run; on top of
    /// anyone else's it starts a new one. Either way the redo stack is gone.
    pub fn note_edit(&mut self, before: u64, after: u64) {
        self.on_top = if self.left_at == Some(before) {
            self.on_top + 1
        } else {
            1
        };
        self.undone = 0;
        self.left_at = Some(after);
    }

    /// A script's edit landed but recorded no undo step - a value already
    /// in place, a view-state change - while the document went from
    /// `before` to `after`. Nothing new sits on the stack, so the run is
    /// kept as it was, and only carried forward when it was still on top.
    pub fn note_quiet(&mut self, before: u64, after: u64) {
        if self.left_at == Some(before) {
            self.left_at = Some(after);
        }
    }

    /// Whether the script may undo with the document at `now`.
    pub fn may_undo(&self, now: u64) -> Result<(), String> {
        if self.left_at != Some(now) {
            return Err(SINCE.to_owned());
        }
        if self.on_top == 0 {
            return Err("none of your edits is left to undo".to_owned());
        }
        Ok(())
    }

    /// The script's undo landed, leaving the document at `after`.
    pub fn note_undo(&mut self, after: u64) {
        self.on_top = self.on_top.saturating_sub(1);
        self.undone += 1;
        self.left_at = Some(after);
    }

    /// Whether the script may redo with the document at `now`.
    pub fn may_redo(&self, now: u64) -> Result<(), String> {
        if self.left_at != Some(now) {
            return Err(SINCE.to_owned());
        }
        if self.undone == 0 {
            return Err("none of your edits is waiting to be redone".to_owned());
        }
        Ok(())
    }

    /// The script's redo landed, leaving the document at `after`.
    pub fn note_redo(&mut self, after: u64) {
        self.undone = self.undone.saturating_sub(1);
        self.on_top += 1;
        self.left_at = Some(after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_undoes_its_own_edits_and_no_more() {
        let mut steps = AgentSteps::default();
        steps.note_edit(10, 11);
        steps.note_edit(11, 12);
        assert_eq!(steps.may_undo(12), Ok(()));
        steps.note_undo(13);
        assert_eq!(steps.may_undo(13), Ok(()));
        steps.note_undo(14);
        assert!(steps.may_undo(14).unwrap_err().contains("none of your edits"));
    }

    #[test]
    fn an_edit_by_the_person_in_between_stops_undo_and_redo() {
        let mut steps = AgentSteps::default();
        steps.note_edit(1, 2);
        // The person edits: the revision moves past what the script left.
        assert_eq!(steps.may_undo(3), Err(SINCE.to_owned()));
        steps.note_undo(2);
        assert_eq!(steps.may_redo(5), Err(SINCE.to_owned()));
    }

    #[test]
    fn an_edit_after_the_person_s_starts_a_new_run() {
        let mut steps = AgentSteps::default();
        steps.note_edit(1, 2);
        steps.note_edit(2, 3);
        // The person edits (3 -> 4), then the script edits again.
        steps.note_edit(4, 5);
        steps.note_undo(6);
        assert!(steps.may_undo(6).unwrap_err().contains("none of your edits"));
    }

    #[test]
    fn redo_follows_undo_and_a_new_edit_drops_it() {
        let mut steps = AgentSteps::default();
        steps.note_edit(1, 2);
        assert!(steps.may_redo(2).is_err(), "nothing undone yet");
        steps.note_undo(3);
        assert_eq!(steps.may_redo(3), Ok(()));
        steps.note_redo(4);
        assert_eq!(steps.may_undo(4), Ok(()));
        steps.note_undo(5);
        steps.note_edit(5, 6);
        assert!(steps.may_redo(6).is_err(), "a new edit drops the redo stack");
    }

    #[test]
    fn an_edit_that_records_no_step_never_lets_undo_reach_the_person_s() {
        let mut steps = AgentSteps::default();
        // The person's step is on top; the script's no-op bumps the
        // revision but records nothing.
        steps.note_quiet(7, 8);
        assert_eq!(steps.may_undo(8), Err(SINCE.to_owned()));
        // After a real edit, a no-op keeps the run and undo takes back
        // exactly the one real step.
        steps.note_edit(8, 9);
        steps.note_quiet(9, 10);
        assert_eq!(steps.may_undo(10), Ok(()));
        steps.note_undo(11);
        assert!(steps.may_undo(11).unwrap_err().contains("none of your edits"));
    }

    #[test]
    fn nothing_is_the_script_s_before_its_first_edit() {
        let steps = AgentSteps::default();
        assert_eq!(steps.may_undo(0), Err(SINCE.to_owned()));
    }
}
