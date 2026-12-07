// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fork: the export sheet's saved defaults, filling what an agent's export
//! request leaves out.
//!
//! The window keeps them in its settings file under `export`
//! (`concat::prefs::ExportPrefs`); this reads the few fields an export
//! request has, and nothing else of that file. A file that is not there,
//! or that cannot be read, leaves the request as it came.

use std::path::Path;

use serde::Deserialize;

use crate::message::ExportSpec;

/// The fields of the saved defaults an export request has.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedExport {
    pub short_side: Option<u32>,
    /// A codec's label, which `VideoCodec::parse` reads.
    pub codec: Option<String>,
    pub sdr: bool,
    pub ten_bit: bool,
    pub crf: Option<u8>,
    pub preset: Option<String>,
}

#[derive(Default, Deserialize)]
struct Settings {
    #[serde(default)]
    export: Option<SavedExport>,
}

/// The defaults saved in the settings file under `config`, if any.
pub fn saved_export_defaults(config: &Path) -> Option<SavedExport> {
    let text = std::fs::read_to_string(config.join("settings.json")).ok()?;
    serde_json::from_str::<Settings>(&text).ok()?.export
}

/// `spec` with what it leaves out taken from `saved`. A size is filled
/// only when neither side was asked for, and only downward from the
/// timeline's, along its aspect.
pub fn with_saved_defaults(
    spec: &ExportSpec,
    saved: &Option<SavedExport>,
    (timeline_width, timeline_height): (u32, u32),
) -> ExportSpec {
    let Some(saved) = saved else {
        return spec.clone();
    };
    let mut filled = spec.clone();
    if spec.width.is_none()
        && spec.height.is_none()
        && let Some(short) = saved.short_side
        && let Some((width, height)) = scaled(timeline_width, timeline_height, short)
    {
        filled.width = Some(width);
        filled.height = Some(height);
    }
    filled.codec = filled.codec.or_else(|| saved.codec.clone());
    filled.hdr = filled.hdr.or(saved.sdr.then_some(false));
    filled.ten_bit = filled.ten_bit.or(saved.ten_bit.then_some(true));
    filled.crf = filled.crf.or(saved.crf);
    filled.preset = filled.preset.or_else(|| saved.preset.clone());
    filled
}

/// `width` x `height` with its short side brought down to `short`, both
/// sides even; None when that is not smaller.
fn scaled(width: u32, height: u32, short: u32) -> Option<(u32, u32)> {
    let own = width.min(height);
    if short == 0 || short >= own {
        return None;
    }
    let even = |side: f64| ((side / 2.0).round() as u32 * 2).max(2);
    let long = even(width.max(height) as f64 * short as f64 / own as f64);
    Some(if width >= height {
        (long, short)
    } else {
        (short, long)
    })
}

#[cfg(test)]
mod tests {
    use super::*;


    fn timeline(width: u32, height: u32) -> (u32, u32) {
        (width, height)
    }


    #[test]
    fn a_4k_portrait_edit_goes_out_at_1080_with_the_saved_quality() {
        let saved = Some(SavedExport {
            short_side: Some(1080),
            codec: Some("H.264".into()),
            sdr: true,
            crf: Some(18),
            preset: Some("slow".into()),
            ..SavedExport::default()
        });
        let spec = ExportSpec {
            output: "a.mp4".into(),
            ..ExportSpec::default()
        };
        let filled = with_saved_defaults(&spec, &saved, timeline(2160, 3840));
        assert_eq!((filled.width, filled.height), (Some(1080), Some(1920)));
        assert_eq!(filled.codec.as_deref(), Some("H.264"));
        assert_eq!((filled.hdr, filled.crf), (Some(false), Some(18)));
        assert_eq!(filled.preset.as_deref(), Some("slow"));
    }

    #[test]
    fn what_the_request_says_stands_and_a_size_never_grows() {
        let saved = Some(SavedExport {
            short_side: Some(1080),
            crf: Some(18),
            ..SavedExport::default()
        });
        let spec = ExportSpec {
            output: "a.mp4".into(),
            width: Some(2160),
            crf: Some(14),
            ..ExportSpec::default()
        };
        let filled = with_saved_defaults(&spec, &saved, timeline(2160, 3840));
        assert_eq!((filled.width, filled.height, filled.crf), (Some(2160), None, Some(14)));
        let small = ExportSpec {
            output: "a.mp4".into(),
            ..ExportSpec::default()
        };
        let filled = with_saved_defaults(&small, &saved, timeline(720, 1280));
        assert_eq!((filled.width, filled.height), (None, None));
        assert_eq!(with_saved_defaults(&small, &None, timeline(720, 1280)), small);
    }

    #[test]
    fn the_settings_file_is_read_for_its_export_alone() {
        let scratch = tempfile::tempdir().expect("scratch");
        assert_eq!(saved_export_defaults(scratch.path()), None);
        std::fs::write(
            scratch.path().join("settings.json"),
            r#"{"dark": true, "export": {"shortSide": 1080, "crf": 18, "folder": "x"}}"#,
        )
        .expect("written");
        let saved = saved_export_defaults(scratch.path()).expect("read");
        assert_eq!((saved.short_side, saved.crf), (Some(1080), Some(18)));
    }
}
