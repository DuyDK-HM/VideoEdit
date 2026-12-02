// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Live mode (#337): the project on screen, lent to the API's server.
//!
//! The server runs the API on a thread of its own; the window's state never
//! leaves the event-loop thread. So a request naming the project on screen
//! is not run where it arrives: the server's thread hands it to the event
//! loop with `slint::invoke_from_event_loop`, the window runs it against
//! its own session the way one of its own edits runs - one undo step, the
//! caches and the monitor brought up to date, the state published - and
//! the answer goes back over a channel while the server's thread waits.
//!
//! The window never waits on the server, so the wait cannot turn around
//! into a deadlock; it is bounded all the same, so a window that is
//! closing, or stuck, costs a caller [`PATIENCE`] and an error rather than
//! the server's thread.
//!
//! Fork: an edit never lands in the middle of one of the person's - a drag,
//! a gesture previewed on the echo - since landing would drop theirs. It waits
//! on the event loop, looking again every [`RETRY`], for up to
//! [`GESTURE_PATIENCE`], and is then turned down as busy. And a script's
//! undo or redo only steps the script's own edits ([`AgentSteps`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use concat_api::agent_steps::AgentSteps;
use concat_api::{ApiError, ErrorCode, WindowLink};
use concat_host::Session;
use concat_host::session::EditorView;
use concat_project::Command;
use concat_project::model::VideoSettings;

use concat_api::notes::{Note, NoteBook};

use crate::agent_log;
use crate::host::Shell;
use crate::studio::{Studio, command_words, same_folder};

/// How long a caller waits for the window to answer. Longer than
/// [`GESTURE_PATIENCE`], so a wait for the person is answered, not cut off.
const PATIENCE: Duration = Duration::from_secs(10);

/// Fork: how long a script's edit waits for the person to finish a drag.
const GESTURE_PATIENCE: Duration = Duration::from_secs(8);

/// Fork: how often a waiting edit looks again.
const RETRY: Duration = Duration::from_millis(40);

/// Fork: past this, a call no longer runs at all - its caller is about to
/// hear it timed out, and a change landing after that would land twice
/// when the caller tries again. Short of [`PATIENCE`] by the time a reply
/// takes to travel.
const TOO_LATE: Duration = Duration::from_millis(9_500);

/// What a call does to the window's state, once it gets there.
type Body<T> = Box<dyn FnOnce(&mut Studio) -> Result<T, ApiError> + Send>;

/// Fork: the person's side of working with an agent, kept by the window
/// and read by the server's thread: the Agent panel's pause, and the notes
/// left for the agent until it next asks for anything.
#[derive(Debug, Default)]
pub struct Desk {
    /// The person paused the agent: its changes to the project on screen
    /// are turned down until they resume. Reads still answer.
    pub paused: AtomicBool,
    /// The notes for the agent.
    pub notes: Mutex<NoteBook>,
}

impl Desk {
    /// Keeps a note for the agent; returns its id.
    pub fn leave(&self, note: Note) -> u64 {
        self.notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(note)
    }
}

/// What a paused agent hears.
const PAUSED: &str = "Paused: the person at the Concat window paused you, so changes to the project on screen are turned down until they resume. Reads still work. Wait, and call feedback_read to see whether they left a note.";

/// The window's side of [`WindowLink`], made for each server the
/// Automation page starts.
pub struct Live {
    /// The Automation page's switch, shared with the window.
    switch: Arc<AtomicBool>,
    /// Fork: the script's steps on top of the window's history. Only
    /// touched on the event loop; the lock is for the type, not a race.
    steps: Arc<Mutex<AgentSteps>>,
    /// Fork: the pause and the notes.
    desk: Arc<Desk>,
}

impl Live {
    /// The window's project, lent while `switch` is on.
    pub fn new(switch: Arc<AtomicBool>, desk: Arc<Desk>) -> Live {
        Live {
            switch,
            steps: Arc::default(),
            desk,
        }
    }

    /// Reads the window's state; nothing is published.
    fn read<T: Send + 'static>(
        &self,
        path: &str,
        body: impl FnOnce(&Studio) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.on_window(path, false, |studio| body(studio))
    }

    /// Changes the window's state, and publishes it, so the change is on
    /// screen as the caller hears it landed.
    fn change<T: Send + 'static>(
        &self,
        path: &str,
        body: impl FnOnce(&mut Studio) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.on_window(path, true, body)
    }

    /// An edit, counted as the script's own step on top of the history
    /// (fork).
    fn edit(
        &self,
        path: &str,
        command: impl FnOnce(&Studio) -> Result<Command, ApiError> + Send + 'static,
    ) -> Result<EditorView, ApiError> {
        let steps = Arc::clone(&self.steps);
        let desk = Arc::clone(&self.desk);
        self.change(path, move |studio| {
            let command = command(studio)?;
            let words = command_words(&command);
            if desk.paused.load(Ordering::Relaxed) {
                studio.agent_log.refused(words, PAUSED.to_owned());
                return Err(ApiError::new(ErrorCode::Refused, PAUSED));
            }
            let before = studio.revision();
            let recorded = session(studio)?.steps_recorded();
            let was = session(studio)?.project().clone();
            let view = match apply_as_script(studio, command) {
                Ok(view) => view,
                Err(error) => {
                    studio.agent_log.refused(words, error.message.clone());
                    return Err(error);
                }
            };
            let (clip_ids, time) = agent_log::touched(&was, session(studio)?.project());
            studio.agent_log.landed(words, clip_ids, time);
            let after = studio.revision();
            // Only an edit that became an undo step is the script's to
            // take back; a no-op or a view-state change left the person's
            // step on top.
            if session(studio)?.steps_recorded() != recorded {
                lock(&steps).note_edit(before, after);
            } else {
                lock(&steps).note_quiet(before, after);
            }
            Ok(view)
        })
    }

    /// One step of the window's history, back or forward - only over the
    /// script's own edits (fork).
    fn step(&self, path: &str, back: bool) -> Result<EditorView, ApiError> {
        let steps = Arc::clone(&self.steps);
        let desk = Arc::clone(&self.desk);
        self.change(path, move |studio| {
            let words = if back { "Undo" } else { "Redo" }.to_owned();
            if desk.paused.load(Ordering::Relaxed) {
                studio.agent_log.refused(words, PAUSED.to_owned());
                return Err(ApiError::new(ErrorCode::Refused, PAUSED));
            }
            let now = studio.revision();
            let allowed = if back {
                lock(&steps).may_undo(now)
            } else {
                lock(&steps).may_redo(now)
            };
            if let Err(reason) = allowed {
                studio.agent_log.refused(words, reason.clone());
                return Err(ApiError::new(ErrorCode::Refused, reason));
            }
            let was = session(studio)?.project().clone();
            if back {
                studio.undo();
            } else {
                studio.redo();
            }
            let after = studio.revision();
            // The window's history had nothing there after all: say so, and
            // leave the count as it was.
            if after == now {
                return Err(ApiError::new(
                    ErrorCode::Refused,
                    "the window's history has nothing there to step to",
                ));
            }
            if back {
                lock(&steps).note_undo(after);
            } else {
                lock(&steps).note_redo(after);
            }
            let (clip_ids, time) = agent_log::touched(&was, session(studio)?.project());
            studio.agent_log.landed(words, clip_ids, time);
            studio.note_script_edit();
            Ok(session(studio)?.view())
        })
    }

    /// Runs `body` on the event loop against the window's state, when the
    /// window still has `path` open and the switch is still on by the time
    /// it gets there, and waits for the answer.
    fn on_window<T: Send + 'static>(
        &self,
        path: &str,
        publish: bool,
        body: impl FnOnce(&mut Studio) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let (reply, answer) = mpsc::channel();
        let job = Job {
            path: path.to_owned(),
            publish,
            switch: Arc::clone(&self.switch),
            give_up: Instant::now() + GESTURE_PATIENCE,
            too_late: Instant::now() + TOO_LATE,
            body: Box::new(body),
            reply,
        };
        slint::invoke_from_event_loop(move || job.land()).map_err(|_| closing())?;
        match answer.recv_timeout(PATIENCE) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(ApiError::failed(format!(
                "the window did not answer within {} s",
                PATIENCE.as_secs()
            ))),
            Err(RecvTimeoutError::Disconnected) => Err(closing()),
        }
    }
}

impl WindowLink for Live {
    fn live(&self) -> bool {
        self.switch.load(Ordering::Relaxed)
    }

    fn view(&self, path: &str) -> Result<EditorView, ApiError> {
        self.read(path, |studio| Ok(session(studio)?.view()))
    }

    fn snapshot(&self, path: &str) -> Result<Session, ApiError> {
        self.read(path, |studio| Ok(session(studio)?.snapshot()))
    }

    fn apply(&self, path: &str, command: Command) -> Result<EditorView, ApiError> {
        self.edit(path, move |_| Ok(command))
    }

    fn set_video(&self, path: &str, video: VideoSettings) -> Result<EditorView, ApiError> {
        // The timeline on screen, as the window's own frame setting picks
        // it, through the same edit and its HDR notice.
        self.edit(path, move |studio| {
            let timeline_id = session(studio)?.project().active_timeline_id.clone();
            Ok(Command::SetTimelineVideo { timeline_id, video })
        })
    }

    fn undo(&self, path: &str) -> Result<EditorView, ApiError> {
        self.step(path, true)
    }

    fn redo(&self, path: &str) -> Result<EditorView, ApiError> {
        self.step(path, false)
    }

    fn take_notes(&self) -> Vec<Note> {
        self.desk
            .notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_undelivered()
    }

    fn save(&self, path: &str) -> Result<(), ApiError> {
        // The window's save writes on a worker and says so if it fails; the
        // caller hears that it was asked for.
        self.change(path, |studio| {
            studio.save(false);
            Ok(())
        })
    }
}

/// One call on its way to the window's state: run when it gets there, or,
/// when it changes the project and the person is mid-gesture, again a
/// little later (fork).
struct Job<T> {
    path: String,
    publish: bool,
    switch: Arc<AtomicBool>,
    /// When a change still waiting on the person is turned down.
    give_up: Instant,
    /// When the call is dropped unrun, whatever it is: see [`TOO_LATE`].
    too_late: Instant,
    body: Body<T>,
    reply: Sender<Result<T, ApiError>>,
}

impl<T: Send + 'static> Job<T> {
    /// Runs on the event loop.
    fn land(self) {
        let mut job = Some(self);
        let mut outcome = None;
        Shell::with(|shell, app| {
            let Some(this) = job.take() else { return };
            let result = {
                let mut studio = shell.studio.borrow_mut();
                let open = studio
                    .session
                    .as_ref()
                    .is_some_and(|session| same_folder(session.path(), &this.path));
                if Instant::now() >= this.too_late {
                    Err(ApiError::failed(
                        "the window was too busy to take the call in time; nothing was changed",
                    ))
                } else if !open || !this.switch.load(Ordering::Relaxed) {
                    Err(not_open(&this.path))
                } else if this.publish && !studio.agent_may_land() {
                    if Instant::now() < this.give_up {
                        drop(studio);
                        slint::Timer::single_shot(RETRY, move || this.land());
                        return;
                    }
                    Err(ApiError::new(
                        ErrorCode::Busy,
                        "the person at the window is in the middle of a change (a drag or a held control): try again in a moment",
                    ))
                } else {
                    (this.body)(&mut studio)
                }
            };
            if this.publish && result.is_ok() {
                shell.studio.borrow().publish(&app, &shell.models);
                // Fork: the clips it touched lose their mark once it has
                // been seen.
                slint::Timer::single_shot(
                    agent_log::FLASH + Duration::from_millis(50),
                    || {
                        Shell::with(|shell, app| {
                            shell.studio.borrow().publish(&app, &shell.models);
                        });
                    },
                );
            }
            // Fork: the Agent panel hears of every call, landed or not.
            if this.publish {
                crate::panes::agent::publish(&shell.studio.borrow(), &app);
            }
            outcome = Some((result, this.reply));
        });
        // The receiver gone means the caller stopped waiting; nobody is
        // left to tell. No shell at all means the window is going.
        match (outcome, job) {
            (Some((result, reply)), _) => {
                let _ = reply.send(result);
            }
            (None, Some(this)) => {
                let _ = this.reply.send(Err(closing()));
            }
            // Handed to a timer to look again.
            (None, None) => {}
        }
    }
}

fn lock(steps: &Mutex<AgentSteps>) -> std::sync::MutexGuard<'_, AgentSteps> {
    steps.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An edit a script asked for, run as the window runs its own, with the
/// edit layer's no handed back to the script rather than shown.
fn apply_as_script(studio: &mut Studio, command: Command) -> Result<EditorView, ApiError> {
    let view = studio
        .try_apply(command)
        .ok_or_else(no_project)?
        .map_err(|message| ApiError::new(ErrorCode::Refused, message))?;
    studio.note_script_edit();
    Ok(view)
}

fn session(studio: &Studio) -> Result<&Session, ApiError> {
    studio.session.as_ref().ok_or_else(no_project)
}

fn not_open(path: &str) -> ApiError {
    ApiError::new(
        ErrorCode::NotOpen,
        format!("{path} is no longer open in the window, or no longer lent to scripts"),
    )
}

fn no_project() -> ApiError {
    ApiError::failed("the window has no project open")
}

fn closing() -> ApiError {
    ApiError::failed("the window is closing")
}
