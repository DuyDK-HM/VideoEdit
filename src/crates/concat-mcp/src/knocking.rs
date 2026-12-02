// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: the backend of an agent that asked a running window to let it in.
//!
//! An MCP client gives up on a slow start, so nothing here waits until the
//! agent's first call: the protocol is served at once, and the knock is
//! answered when there is something to ask. That call waits - up to
//! [`PATIENCE`] - for the person to click Allow, which starts the window's
//! server and lists it; then it, and every call after it, goes to the
//! window. "Not now" leaves the agent headless, as it was before knocking
//! existed, and it is told so. See `concat_server::knock`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use concat_api::{ApiError, AppDirs, Request};
use concat_server::knock;
use serde_json::{Value, json};

use crate::backend::{Backend, Headless, Window};

/// How long a call waits for the person to answer.
const PATIENCE: Duration = Duration::from_secs(60);

/// How often it looks.
const LOOK: Duration = Duration::from_millis(250);

/// A knock not yet answered, then whatever the answer made of it.
pub struct Knocking {
    knock: PathBuf,
    /// The window's server, or headless after "Not now"; none while the
    /// person has not answered.
    settled: Option<Box<dyn Backend>>,
    /// Told the agent it was turned away, once.
    told: bool,
}

impl Knocking {
    /// A knocking backend when a window runs - its presence lock is held -
    /// and none when no window does.
    pub fn if_window_runs() -> Option<Knocking> {
        let dirs = AppDirs::locate().ok()?;
        concat_host::lock::ProjectLock::holder(&knock::presence_in(&dirs.config))?;
        Some(Knocking {
            knock: knock::path_in(&dirs.config),
            settled: None,
            told: false,
        })
    }

    /// Knocks, and waits for the answer.
    fn wait(&mut self) -> Result<(), ApiError> {
        let asked = knock::ask(&self.knock).map_err(ApiError::failed)?;
        let give_up = Instant::now() + PATIENCE;
        loop {
            if let Ok(window) = Window::find() {
                knock::remove(&self.knock);
                eprintln!("concat mcp: let in; serving through {}", window.describe());
                self.settled = Some(Box::new(window));
                return Ok(());
            }
            if let Some(answer) = knock::read(&self.knock)
                && answer.asked == asked
                && answer.answer.as_deref() == Some(knock::DECLINED)
            {
                knock::remove(&self.knock);
                eprintln!("concat mcp: the person declined; working headless");
                self.settled = Some(Box::new(Headless::start().map_err(ApiError::failed)?));
                return Ok(());
            }
            if Instant::now() >= give_up {
                knock::withdraw(&self.knock);
                return Err(ApiError::failed(
                    "Concat is open, but nobody has let this agent in yet: ask the person to click Allow on the banner in the Concat window (or to turn on Settings > Automation). Then call again.",
                ));
            }
            std::thread::sleep(LOOK);
        }
    }
}

impl Backend for Knocking {
    fn call(&mut self, request: Request) -> Result<Value, ApiError> {
        if self.settled.is_none() {
            // The notes read after every call never wait on the person:
            // there are none before they let the agent in.
            if request == Request::FeedbackRead {
                return Ok(json!({ "notes": [] }));
            }
            self.wait()?;
        }
        let settled = self.settled.as_mut().expect("settled by the wait");
        let result = settled.call(request);
        if !self.told && settled.describe()["mode"] == "headless" {
            self.told = true;
            return result.map_err(|error| {
                ApiError::new(
                    error.code,
                    format!(
                        "{} (the person at the Concat window declined to let this agent in, so it works headless and cannot open the project on screen)",
                        error.message
                    ),
                )
            });
        }
        result
    }

    fn describe(&self) -> Value {
        match &self.settled {
            Some(settled) => settled.describe(),
            None => json!({ "mode": "knocking", "knock": self.knock.display().to_string() }),
        }
    }

    fn finish(&mut self) {
        match self.settled.as_mut() {
            Some(settled) => settled.finish(),
            None => knock::withdraw(&self.knock),
        }
    }
}
