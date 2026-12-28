//! Timeline chapter markers.
//!
//! Chapters are timeline-anchored markers with a start timestamp and a title.
//! They participate in project undo/redo snapshots, snap targets, and FFmpeg
//! container metadata export (MP4, MOV, MKV, WebM).

use crate::time::Time;
use serde::{Deserialize, Serialize};

/// Stable identifier for a chapter within one project.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChapterId(pub u64);

/// One chapter marker placed on the timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    pub id: ChapterId,
    /// Timeline start position.
    pub time: Time,
    pub title: String,
}

/// Formats a chapter timestamp as `MM:SS` (or `H:MM:SS` when hours are needed).
pub fn format_chapter_timestamp(time: Time, include_hours: bool) -> String {
    let total_secs = (time.micros().max(0) + 500_000) / 1_000_000;
    let h = total_secs / 3_600;
    let m = (total_secs / 60) % 60;
    let s = total_secs % 60;
    if include_hours || h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Formats chapters as a plain-text timestamp list compatible with video
/// platforms (e.g. Bilibili / YouTube descriptions).
pub fn format_chapters_text(chapters: &[Chapter]) -> String {
    let include_hours = chapters
        .iter()
        .any(|c| c.time.micros() >= 3_600_i64 * 1_000_000);
    chapters
        .iter()
        .map(|ch| {
            let ts = format_chapter_timestamp(ch.time, include_hours);
            let title = ch.title.trim();
            if title.is_empty() {
                ts
            } else {
                format!("{ts} {title}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps_with_and_without_hours() {
        assert_eq!(format_chapter_timestamp(Time::ZERO, false), "00:00");
        assert_eq!(
            format_chapter_timestamp(Time::from_secs(83.0), false),
            "01:23"
        );
        assert_eq!(
            format_chapter_timestamp(Time::from_secs(83.0), true),
            "0:01:23"
        );
        assert_eq!(
            format_chapter_timestamp(Time::from_secs(3665.0), false),
            "1:01:05"
        );
    }

    #[test]
    fn formats_platform_text_list() {
        let chapters = vec![
            Chapter {
                id: ChapterId(1),
                time: Time::ZERO,
                title: "Intro".into(),
            },
            Chapter {
                id: ChapterId(2),
                time: Time::from_secs(95.0),
                title: "Demo".into(),
            },
        ];
        assert_eq!(format_chapters_text(&chapters), "00:00 Intro\n01:35 Demo");
    }

    #[test]
    fn uses_hours_for_all_rows_when_any_chapter_reaches_one_hour() {
        let chapters = vec![
            Chapter {
                id: ChapterId(1),
                time: Time::ZERO,
                title: "Start".into(),
            },
            Chapter {
                id: ChapterId(2),
                time: Time::from_secs(3600.0),
                title: "Part 2".into(),
            },
        ];
        assert_eq!(
            format_chapters_text(&chapters),
            "0:00:00 Start\n1:00:00 Part 2"
        );
    }
}
