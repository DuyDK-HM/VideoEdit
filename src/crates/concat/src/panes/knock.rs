// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: the banner that asks the person whether to let an agent in.
//!
//! An agent whose `concat --mcp` finds this window running but not serving
//! knocks (`concat_server::knock`). Once a second the window looks for an
//! unanswered knock and, while one is there and the agent could not yet
//! reach the project on screen, shows the banner. Allow goes the way the
//! Automation page's own switches go - scripts served, and the project on
//! screen lent to them - so nothing starts a server but that page's code.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use concat_server::knock;
use slint::ComponentHandle;

use crate::host::Shell;
use crate::panes::Msg;
use crate::panes::settings::SettingsMsg;
use crate::studio::Studio;
use crate::ui::{App, ForkKnock};

thread_local! {
    static WATCH: slint::Timer = slint::Timer::default();
}

/// Starts looking for knocks and connects the banner; once, as the window
/// starts.
pub fn wire(app: &App) {
    let banner = app.global::<ForkKnock>();
    banner.on_allowed(|| {
        Shell::with(|shell, app| {
            {
                let mut studio = shell.studio.borrow_mut();
                log::info!("agent: let in by the person");
                if !studio.prefs.server.enabled {
                    studio.handle(Msg::Settings(SettingsMsg::ServerEnabledChanged(true)));
                }
                if !studio.prefs.server.live {
                    studio.handle(Msg::Settings(SettingsMsg::ServerLiveChanged(true)));
                }
                // The agent connects once the listing is there; the knock
                // has done its work.
                knock::remove(&path_of(&studio));
            }
            app.global::<ForkKnock>().set_asking(false);
            shell.studio.borrow().publish(&app, &shell.models);
        });
    });
    banner.on_declined(|| {
        Shell::with(|shell, app| {
            log::info!("agent: turned away by the person");
            if let Err(error) = knock::decline(&path_of(&shell.studio.borrow())) {
                log::warn!("agent: {error}");
            }
            app.global::<ForkKnock>().set_asking(false);
        });
    });
    WATCH.with(|watch| {
        watch.start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
            Shell::with(|shell, app| look(&shell.studio.borrow(), &app));
        });
    });
}

/// Shows the banner while an unanswered knock is there and the agent could
/// not reach the project on screen yet.
fn look(studio: &Studio, app: &App) {
    let banner = app.global::<ForkKnock>();
    let waiting = knock::read(&path_of(studio)).is_some_and(|knock| knock.answer.is_none());
    let serving = studio.host.server.is_some();
    let live = studio.host.live.load(Ordering::Relaxed);
    let asking = waiting && !(serving && live);
    if banner.get_asking() != asking {
        banner.set_asking(asking);
    }
    if asking {
        banner.set_live_only(serving);
    }
}

fn path_of(studio: &Studio) -> PathBuf {
    knock::path_in(&studio.host.dirs.config)
}
