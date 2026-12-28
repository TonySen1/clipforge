//! FFmpeg `ffmetadata` chapter generation and export window remapping.

use crate::domain::Chapter;
use crate::time::Time;
use std::path::{Path, PathBuf};

/// One chapter mapped into an exported file's output timeline (`0..duration`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportChapter {
    pub start: Time,
    pub end: Time,
    pub title: String,
}

/// Maps project chapters onto the exported window `[window_start, window_end)`.
///
/// * Chapters inside the window are shifted by `-window_start`.
/// * If the export starts mid-timeline (`window_start > 0`) and no chapter
///   starts exactly at `window_start`, the active chapter spanning
///   `window_start` is carried into the export starting at `0`.
/// * Colliding timestamps (e.g. collapsed across removed gaps) keep the later
///   chapter so every emitted chapter has a strictly positive span.
pub fn resolve_export_chapters(
    chapters: &[Chapter],
    window_start: Time,
    window_end: Time,
    output_duration: Time,
) -> Vec<ExportChapter> {
    if chapters.is_empty() || output_duration <= Time::ZERO || window_end <= window_start {
        return Vec::new();
    }

    let mut points: Vec<(Time, String)> = Vec::new();

    if window_start > Time::ZERO {
        let has_at_start = chapters.iter().any(|ch| ch.time == window_start);
        if !has_at_start {
            if let Some(active) = chapters.iter().rfind(|ch| ch.time < window_start) {
                points.push((Time::ZERO, active.title.clone()));
            }
        }
    }

    for ch in chapters {
        if ch.time < window_start || ch.time >= window_end {
            continue;
        }
        let rel = ch.time.saturating_sub(window_start);
        if rel >= output_duration {
            continue;
        }
        if let Some(last) = points.last_mut() {
            if last.0 == rel {
                last.1 = ch.title.clone();
                continue;
            }
        }
        points.push((rel, ch.title.clone()));
    }

    let mut out = Vec::with_capacity(points.len());
    for i in 0..points.len() {
        let start = points[i].0;
        let end = points
            .get(i + 1)
            .map(|(t, _)| *t)
            .unwrap_or(output_duration)
            .min(output_duration);
        if end > start {
            out.push(ExportChapter {
                start,
                end,
                title: points[i].1.clone(),
            });
        }
    }
    out
}

/// Serializes chapters in FFmpeg's `;FFMETADATA1` format with microsecond
/// timebase (`1/1000000`).
pub fn format_ffmetadata(chapters: &[ExportChapter]) -> String {
    let mut out = String::from(";FFMETADATA1\n");
    for ch in chapters {
        out.push_str("\n[CHAPTER]\n");
        out.push_str("TIMEBASE=1/1000000\n");
        out.push_str(&format!("START={}\n", ch.start.micros().max(0)));
        out.push_str(&format!("END={}\n", ch.end.micros().max(0)));
        out.push_str("title=");
        out.push_str(&escape_ffmetadata(&ch.title));
        out.push('\n');
    }
    out
}

/// Writes an FFmpeg metadata file into `dir` and returns its path.
pub fn write_ffmetadata_file(dir: &Path, chapters: &[ExportChapter]) -> std::io::Result<PathBuf> {
    let path = dir.join("chapters.ffmeta");
    std::fs::write(&path, format_ffmetadata(chapters))?;
    Ok(path)
}

/// Escapes special characters per FFmpeg's ffmetadata specification.
fn escape_ffmetadata(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\r' => {}
            '\\' | '=' | ';' | '#' | '\n' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ChapterId;

    fn ch(id: u64, secs: f64, title: &str) -> Chapter {
        Chapter {
            id: ChapterId(id),
            time: Time::from_secs(secs),
            title: title.to_owned(),
        }
    }

    #[test]
    fn resolves_full_timeline_chapters() {
        let chapters = vec![
            ch(1, 0.0, "Intro"),
            ch(2, 12.5, "Demo"),
            ch(3, 30.0, "Outro"),
        ];
        let resolved = resolve_export_chapters(
            &chapters,
            Time::ZERO,
            Time::from_secs(60.0),
            Time::from_secs(60.0),
        );
        assert_eq!(
            resolved,
            vec![
                ExportChapter {
                    start: Time::ZERO,
                    end: Time::from_secs(12.5),
                    title: "Intro".into(),
                },
                ExportChapter {
                    start: Time::from_secs(12.5),
                    end: Time::from_secs(30.0),
                    title: "Demo".into(),
                },
                ExportChapter {
                    start: Time::from_secs(30.0),
                    end: Time::from_secs(60.0),
                    title: "Outro".into(),
                },
            ]
        );
    }

    #[test]
    fn trimmed_window_shifts_chapters_and_inherits_active_chapter() {
        let chapters = vec![
            ch(1, 0.0, "Intro"),
            ch(2, 10.0, "Part A"),
            ch(3, 25.0, "Part B"),
            ch(4, 50.0, "Outside"),
        ];
        let resolved = resolve_export_chapters(
            &chapters,
            Time::from_secs(15.0),
            Time::from_secs(40.0),
            Time::from_secs(25.0),
        );
        assert_eq!(
            resolved,
            vec![
                ExportChapter {
                    start: Time::ZERO,
                    end: Time::from_secs(10.0),
                    title: "Part A".into(),
                },
                ExportChapter {
                    start: Time::from_secs(10.0),
                    end: Time::from_secs(25.0),
                    title: "Part B".into(),
                },
            ]
        );
    }

    #[test]
    fn deduplicates_colliding_timestamps() {
        let chapters = vec![
            ch(1, 5.0, "Earlier"),
            ch(2, 5.0, "Later"),
            ch(3, 10.0, "Next"),
        ];
        let resolved = resolve_export_chapters(
            &chapters,
            Time::ZERO,
            Time::from_secs(20.0),
            Time::from_secs(20.0),
        );
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].title, "Later");
        assert_eq!(resolved[0].start, Time::from_secs(5.0));
        assert_eq!(resolved[0].end, Time::from_secs(10.0));
    }

    #[test]
    fn formats_and_escapes_ffmetadata() {
        let chapters = vec![ExportChapter {
            start: Time::ZERO,
            end: Time::from_secs(5.0),
            title: "A=B; #1 \\ end\nline2".into(),
        }];
        let text = format_ffmetadata(&chapters);
        assert!(text.starts_with(";FFMETADATA1\n"));
        assert!(text.contains("TIMEBASE=1/1000000\n"));
        assert!(text.contains("START=0\n"));
        assert!(text.contains("END=5000000\n"));
        assert!(text.contains("title=A\\=B\\; \\#1 \\\\ end\\\nline2\n"));
    }
}
