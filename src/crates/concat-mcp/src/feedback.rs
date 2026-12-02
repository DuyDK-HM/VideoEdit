// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: the person's notes, passed on with whatever the agent asked.
//!
//! An agent is only ever answered, never called, so a note the person at
//! the window writes waits until the agent's next tool call. After every
//! call this asks `feedback.read` and, when there are notes, adds them to
//! that call's result - as a text block the agent reads, and under
//! `userFeedback` in the structured result - failed calls included, since a
//! call turned down because the person paused the agent is exactly when a
//! note matters. A backend without the method (an older window) or without
//! a window (headless) answers nothing, and the result is left alone.

use concat_api::Request;
use concat_api::notes::Note;
use serde_json::{Value, json};

use crate::backend::Backend;

/// The tool that reads the notes itself; its own result is not added to.
pub const TOOL: &str = "feedback_read";

/// Adds the notes not yet handed over to `result`, a `tools/call` result.
pub fn attach(tool: &str, result: &mut Value, backend: &mut dyn Backend) {
    if tool == TOOL {
        return;
    }
    let Ok(reply) = backend.call(Request::FeedbackRead) else {
        return;
    };
    let notes: Vec<Note> = reply
        .get("notes")
        .cloned()
        .and_then(|notes| serde_json::from_value(notes).ok())
        .unwrap_or_default();
    if notes.is_empty() {
        return;
    }
    if let Some(content) = result.get_mut("content").and_then(Value::as_array_mut) {
        content.push(json!({ "type": "text", "text": words(&notes) }));
    }
    if let Some(structured) = result
        .get_mut("structuredContent")
        .and_then(Value::as_object_mut)
    {
        structured.insert("userFeedback".to_owned(), json!(notes));
    }
}

/// The notes as the agent reads them.
pub fn words(notes: &[Note]) -> String {
    let mut text = String::from(
        "The person at the Concat window left you a note (take it into account before you go on):",
    );
    for note in notes {
        text.push_str("\n- ");
        text.push_str(note.text.trim());
        let mut about = Vec::new();
        if let Some(time) = note.time {
            about.push(format!("at {time:.2} s"));
        }
        if !note.clip_ids.is_empty() {
            about.push(format!("clips {}", note.clip_ids.join(", ")));
        }
        if !about.is_empty() {
            text.push_str(&format!(" ({})", about.join("; ")));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use concat_api::ApiError;

    /// A window holding `notes`, handed over once.
    struct Window {
        notes: Vec<Note>,
        asked: usize,
    }

    impl Backend for Window {
        fn call(&mut self, request: Request) -> Result<Value, ApiError> {
            assert_eq!(request, Request::FeedbackRead);
            self.asked += 1;
            Ok(json!({ "notes": std::mem::take(&mut self.notes) }))
        }

        fn describe(&self) -> Value {
            json!({ "mode": "test" })
        }
    }

    fn note(text: &str, time: Option<f64>, clips: &[&str]) -> Note {
        Note {
            id: 1,
            text: text.to_owned(),
            time,
            clip_ids: clips.iter().map(|clip| (*clip).to_owned()).collect(),
            project: None,
            written: 0,
        }
    }

    fn result() -> Value {
        json!({ "content": [{ "type": "text", "text": "{}" }], "isError": false, "structuredContent": {} })
    }

    #[test]
    fn a_note_rides_on_the_next_result_once() {
        let mut window = Window {
            notes: vec![note("make the cut tighter", Some(12.5), &["c1"])],
            asked: 0,
        };
        let mut first = result();
        attach("clip_trim", &mut first, &mut window);
        let text = first["content"][1]["text"].as_str().expect("a block");
        assert!(text.contains("make the cut tighter (at 12.50 s; clips c1)"), "{text}");
        assert_eq!(first["structuredContent"]["userFeedback"][0]["clipIds"][0], "c1");
        let mut second = result();
        attach("clip_trim", &mut second, &mut window);
        assert_eq!(second, result(), "nothing left to hand over");
    }

    #[test]
    fn the_reading_tool_itself_is_left_alone() {
        let mut window = Window {
            notes: vec![note("x", None, &[])],
            asked: 0,
        };
        let mut read = result();
        attach(TOOL, &mut read, &mut window);
        assert_eq!(window.asked, 0);
        assert_eq!(read, result());
    }

    #[test]
    fn a_backend_that_cannot_answer_leaves_the_result_alone() {
        struct Old;
        impl Backend for Old {
            fn call(&mut self, _request: Request) -> Result<Value, ApiError> {
                Err(ApiError::failed("unknown method"))
            }
            fn describe(&self) -> Value {
                json!({})
            }
        }
        let mut answer = result();
        attach("clip_add", &mut answer, &mut Old);
        assert_eq!(answer, result());
    }
}
