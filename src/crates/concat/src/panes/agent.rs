// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: the Agent panel - what an agent did to the project on screen, the
//! pause that turns its edits down, and the notes left for it.
//!
//! The list is `Studio::agent_log`, filled by `crate::live` on the event
//! loop; the pause and the notes are the `Desk` the server's thread reads.
//! The panel is set on the `ForkAgent` global only when something it shows
//! may have changed - an agent's call, a click here, and once a second
//! while it is open, for the "12 s ago" and a note turning "delivered" -
//! never on the window's own publish, so playback pays nothing for it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use concat_api::notes::Note;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::agent_log::AgentEntry;
use crate::host::Shell;
use crate::i18n::{t, tf};
use crate::studio::Studio;
use crate::ui::{AgentEntryData, AgentNoteData, App, ForkAgent};

/// The most entries the list shows.
const SHOWN: usize = 100;

/// The most of the person's notes shown under the box.
const NOTES_SHOWN: usize = 4;

/// What a drawn list showed: the log's generation, and how many notes
/// there were and how many were handed over.
type Shown = (u64, (usize, usize));

/// How often an open panel is redrawn with nothing new, for the ages.
const AGES: Duration = Duration::from_secs(15);

thread_local! {
    /// Refreshes the open panel once a second.
    static TICK: slint::Timer = slint::Timer::default();
    /// The log's generation the person last saw with the panel open.
    static SEEN: Cell<u64> = const { Cell::new(0) };
    /// The panel opened by itself once already this session.
    static OPENED: Cell<bool> = const { Cell::new(false) };
    /// When the list was last drawn, and what it showed.
    static DRAWN: Cell<(Instant, Shown)> = Cell::new((Instant::now(), (0, (0, 0))));
}

/// Connects the panel's callbacks; once, as the window starts.
pub fn wire(app: &App) {
    let panel = app.global::<ForkAgent>();
    panel.on_toggled(|| {
        Shell::with(|shell, app| {
            let panel = app.global::<ForkAgent>();
            panel.set_open(!panel.get_open());
            publish(&shell.studio.borrow(), &app);
        });
    });
    panel.on_pause_toggled(|| {
        Shell::with(|shell, app| {
            let studio = shell.studio.borrow();
            let paused = &studio.host.desk.paused;
            let now = !paused.load(Ordering::Relaxed);
            paused.store(now, Ordering::Relaxed);
            log::info!("agent: {} by the person", if now { "paused" } else { "resumed" });
            publish(&studio, &app);
        });
    });
    panel.on_entry_clicked(|index| {
        Shell::with(|shell, app| {
            let jumped = jump(&mut shell.studio.borrow_mut(), usize::try_from(index).unwrap_or(0));
            if jumped {
                shell.studio.borrow().publish(&app, &shell.models);
            }
        });
    });
    panel.on_note_sent(|text, with_time, with_clips| {
        Shell::with(|shell, app| {
            let studio = shell.studio.borrow();
            if let Some(note) = note(&studio, &text, with_time, with_clips) {
                studio.host.desk.leave(note);
            }
            publish(&studio, &app);
        });
    });
    TICK.with(|tick| {
        tick.start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
            Shell::with(|shell, app| tick_once(&shell.studio.borrow(), &app));
        });
    });
}

/// Once a second: the pill follows the server and the pause whether or not
/// the panel is open, and an open panel is redrawn when its list or notes
/// changed, or every [`AGES`] for the "12 s ago". Redrawing only then keeps
/// a row from being replaced under a click.
fn tick_once(studio: &Studio, app: &App) {
    let panel = app.global::<ForkAgent>();
    let available = studio.host.server.is_some();
    if panel.get_available() != available {
        panel.set_available(available);
    }
    let paused = studio.host.desk.paused.load(Ordering::Relaxed);
    if panel.get_paused() != paused {
        panel.set_paused(paused);
    }
    if !panel.get_open() {
        return;
    }
    let state = (studio.agent_log.generation, delivered(studio));
    let due = DRAWN.with(|drawn| {
        let (at, was) = drawn.get();
        was != state || at.elapsed() >= AGES
    });
    if due {
        publish(studio, app);
    }
}

/// How many of the person's notes there are, and how many were handed over.
fn delivered(studio: &Studio) -> (usize, usize) {
    let book = studio
        .host
        .desk
        .notes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let all: Vec<_> = book.all().collect();
    (all.len(), all.iter().filter(|(_, handed)| *handed).count())
}

/// Sets the panel from the studio: after an agent's call, and on the
/// panel's own changes.
pub fn publish(studio: &Studio, app: &App) {
    let panel = app.global::<ForkAgent>();
    let log = &studio.agent_log;
    // The first thing an agent does opens the panel, once a session: the
    // person should see that someone else is editing.
    if log.entries().next().is_some() && !OPENED.get() {
        OPENED.set(true);
        panel.set_open(true);
    }
    if panel.get_open() {
        SEEN.set(log.generation);
    }
    panel.set_unseen(log.generation != SEEN.get());
    panel.set_available(studio.host.server.is_some());
    panel.set_paused(studio.host.desk.paused.load(Ordering::Relaxed));
    let now = SystemTime::now();
    let clips = clip_ids(studio);
    let entries: Vec<AgentEntryData> = log
        .entries()
        .rev()
        .take(SHOWN)
        .map(|entry| AgentEntryData {
            words: entry.words.as_str().into(),
            why: entry.refused.as_deref().unwrap_or_default().into(),
            ago: ago(entry.at, now).into(),
            clickable: entry.clip_ids.iter().any(|id| clips.contains(&id.as_str())),
        })
        .collect();
    panel.set_entries(ModelRc::from(Rc::new(VecModel::from(entries))));
    let notes: Vec<AgentNoteData> = {
        let book = studio
            .host
            .desk
            .notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let all: Vec<_> = book.all().collect();
        all.into_iter()
            .rev()
            .take(NOTES_SHOWN)
            .map(|(note, delivered)| AgentNoteData {
                text: note.text.as_str().into(),
                delivered,
            })
            .collect()
    };
    panel.set_notes(ModelRc::from(Rc::new(VecModel::from(notes))));
    DRAWN.set((Instant::now(), (log.generation, delivered(studio))));
}

/// Selects the clips the `index`th entry (newest first) touched that are
/// still there, and puts the playhead where the first of them starts.
/// Whether anything moved.
fn jump(studio: &mut Studio, index: usize) -> bool {
    let Some(entry) = studio.agent_log.entries().rev().nth(index).cloned() else {
        return false;
    };
    let (ids, start) = still_there(studio, &entry);
    if ids.is_empty() {
        return false;
    }
    studio.selection = ids;
    if let Some(start) = start {
        studio.seek(start as f32);
    }
    true
}

/// The entry's clips that are still on the timeline on screen, and where
/// the earliest of them starts.
fn still_there(studio: &Studio, entry: &AgentEntry) -> (Vec<String>, Option<f64>) {
    let timeline = studio.project().active();
    let mut start: Option<f64> = None;
    let ids = entry
        .clip_ids
        .iter()
        .filter(|id| {
            let found = timeline.clips.iter().find(|clip| &clip.id == *id);
            if let Some(clip) = found {
                start = Some(start.map_or(clip.start, |at| at.min(clip.start)));
            }
            found.is_some()
        })
        .cloned()
        .collect();
    (ids, start)
}

fn clip_ids(studio: &Studio) -> Vec<&str> {
    studio
        .project()
        .active()
        .clips
        .iter()
        .map(|clip| clip.id.as_str())
        .collect()
}

/// The note the box makes, with the playhead and the selection when the
/// person ticked them; none for an empty box.
fn note(studio: &Studio, text: &SharedString, with_time: bool, with_clips: bool) -> Option<Note> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(Note {
        id: 0,
        text: text.to_owned(),
        time: with_time.then_some(f64::from(studio.playhead)),
        clip_ids: if with_clips {
            studio.selection.clone()
        } else {
            Vec::new()
        },
        project: studio
            .session
            .as_ref()
            .map(|session| session.path().to_owned()),
        written: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0),
    })
}

/// How long ago `at` was, in a few words.
fn ago(at: SystemTime, now: SystemTime) -> String {
    let seconds = now.duration_since(at).map(|elapsed| elapsed.as_secs()).unwrap_or(0);
    match seconds {
        0..5 => t("agent.justNow"),
        5..60 => tf("agent.secondsAgo", &[&seconds]),
        _ => tf("agent.minutesAgo", &[&(seconds / 60)]),
    }
}
