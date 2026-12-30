//! The editable document.
//!
//! `Project` holds only what can be undone: sources, tracks, playhead. Theme
//! and locale live in `Preferences` because they are application settings, not
//! document state.

use crate::domain::chapter::{Chapter, ChapterId};
use crate::domain::clip::{Clip, ClipId, Track, TrackId, TrackKind};
use crate::domain::{MediaSource, SourceId};
use crate::time::{Time, TimeRange};

/// A clip plus the track it lives on; what the UI needs to draw one row.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ClipRef<'a> {
    pub track: &'a Track,
    pub clip: &'a Clip,
}

/// Not serializable yet: `MediaSource` owns caches that are rebuilt from disk
/// on load. Project files arrive in P7 as a separate on-disk format.
#[derive(Clone, Debug, Default)]
pub struct Project {
    pub sources: Vec<MediaSource>,
    pub tracks: Vec<Track>,
    pub chapters: Vec<Chapter>,
    pub playhead: Time,
    next_clip_id: u64,
    next_track_id: u64,
    next_source_id: u64,
    next_group_id: u64,
    next_chapter_id: u64,
}

// `MediaSource` holds `Arc<MediaInfo>` and `Arc<KeyframeIndex>`, neither of
// which is serializable by design. The project is not persisted yet (P7), so
// these impls only exist to keep the derive above honest about intent.
impl PartialEq for Project {
    fn eq(&self, other: &Self) -> bool {
        self.tracks == other.tracks
            && self.chapters == other.chapters
            && self.playhead == other.playhead
            && self.sources.len() == other.sources.len()
    }
}

impl Project {
    /// Creates an empty project with one video and one audio track.
    ///
    /// The audio track mirrors the video track in P3: it is rendered but not
    /// independently editable, which keeps the MVP free of A/V sync bugs.
    pub fn empty() -> Self {
        let mut project = Self {
            sources: Vec::new(),
            tracks: Vec::new(),
            chapters: Vec::new(),
            playhead: Time::ZERO,
            next_clip_id: 1,
            next_track_id: 1,
            next_source_id: 1,
            next_group_id: 1,
            next_chapter_id: 1,
        };

        let video = project.alloc_track(TrackKind::Video, 1);
        let audio = project.alloc_track(TrackKind::Audio, 1);
        project.tracks.push(video);
        project.tracks.push(audio);
        project
    }

    fn alloc_track(&mut self, kind: TrackKind, index: u32) -> Track {
        let id = TrackId(self.next_track_id);
        self.next_track_id += 1;
        Track::new(id, kind, index)
    }

    pub fn alloc_clip_id(&mut self) -> ClipId {
        let id = ClipId(self.next_clip_id);
        self.next_clip_id += 1;
        id
    }

    /// Group ids are never reused within a session; they only need to be
    /// unique among live groups.
    pub fn alloc_group_id(&mut self) -> u64 {
        let id = self.next_group_id;
        self.next_group_id += 1;
        id
    }

    pub fn alloc_source_id(&mut self) -> SourceId {
        let id = SourceId(self.next_source_id);
        self.next_source_id += 1;
        id
    }

    pub fn alloc_chapter_id(&mut self) -> ChapterId {
        let id = ChapterId(self.next_chapter_id);
        self.next_chapter_id += 1;
        id
    }

    /// Registers an imported source and appends a clip for it at the end of
    /// the video track.
    pub fn add_source(&mut self, source: MediaSource) -> ClipId {
        let source_id = source.id;
        let name = source.display_name();
        let duration = source.duration;
        let source_chapters = source.info.chapters.clone();
        let timeline_start = self.video_track().map(Track::end).unwrap_or(Time::ZERO);
        self.sources.push(source);

        let clip_id = ClipId(self.next_clip_id);
        self.next_clip_id += 1;
        let clip = Clip {
            id: clip_id,
            source_id,
            source_in: Time::ZERO,
            source_out: duration,
            timeline_start,
            group: None,
            name,
        };

        if let Some(track) = self.video_track_mut() {
            track.insert(clip);
        }

        for (index, ch) in source_chapters.into_iter().enumerate() {
            if ch.start >= duration {
                continue;
            }
            let title = if ch.title.trim().is_empty() {
                format!("Chapter {}", index + 1)
            } else {
                ch.title
            };
            self.add_chapter(timeline_start.saturating_add(ch.start), title);
        }

        clip_id
    }

    pub fn video_track(&self) -> Option<&Track> {
        self.tracks.iter().find(|t| t.kind == TrackKind::Video)
    }

    pub fn video_track_mut(&mut self) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.kind == TrackKind::Video)
    }

    pub fn audio_track(&self) -> Option<&Track> {
        self.tracks.iter().find(|t| t.kind == TrackKind::Audio)
    }

    /// Total editable length: the end of the last clip on the video track.
    pub fn duration(&self) -> Time {
        self.video_track().map(Track::end).unwrap_or(Time::ZERO)
    }

    pub fn source(&self, id: SourceId) -> Option<&MediaSource> {
        self.sources.iter().find(|s| s.id == id)
    }

    /// Resolves a timeline position to the source and time that should be
    /// shown there. Used by the preview to seek.
    pub fn resolve(&self, timeline: Time) -> Option<(&MediaSource, Time)> {
        let track = self.video_track()?;
        let clip = track.clip_at(timeline)?;
        let source = self.source(clip.source_id)?;
        Some((source, clip.source_time_at(timeline)))
    }

    /// Every clip on every track, in draw order (video first).
    pub fn clips(&self) -> impl Iterator<Item = ClipRef<'_>> {
        self.tracks
            .iter()
            .flat_map(|track| track.clips.iter().map(move |clip| ClipRef { track, clip }))
    }

    pub fn clip(&self, id: ClipId) -> Option<ClipRef<'_>> {
        self.clips().find(|entry| entry.clip.id == id)
    }

    /// Clips intersecting a timeline range, across all tracks.
    pub fn clips_in(&self, range: TimeRange) -> Vec<ClipRef<'_>> {
        self.clips()
            .filter(|entry| entry.clip.timeline_range().intersect(range).is_some())
            .collect()
    }

    /// Total duration of the media placed on the video track (excludes gaps).
    pub fn placed_duration(&self) -> Time {
        let mut total = Time::ZERO;
        if let Some(track) = self.video_track() {
            for clip in &track.clips {
                total = total.saturating_add(clip.duration());
            }
        }
        total
    }

    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// Removes a source and every clip that references it.
    ///
    /// Returns `false` when the id is unknown. Clips on all tracks go: a
    /// source that is no longer in the list must not be reachable from the
    /// timeline, or the preview and export would resolve a dangling id.
    pub fn remove_source(&mut self, id: SourceId) -> bool {
        let before = self.sources.len();
        self.sources.retain(|source| source.id != id);
        if self.sources.len() == before {
            return false;
        }

        for track in &mut self.tracks {
            track.clips.retain(|clip| clip.source_id != id);
        }

        // Groups that lost members may now hold a single clip; dissolve them
        // for the same reason delete_clip does.
        let orphans: Vec<u64> = {
            let mut groups: Vec<(u64, usize)> = Vec::new();
            for entry in self.clips() {
                if let Some(group) = entry.clip.group {
                    match groups.iter_mut().find(|(g, _)| *g == group) {
                        Some((_, count)) => *count += 1,
                        None => groups.push((group, 1)),
                    }
                }
            }
            groups
                .into_iter()
                .filter(|(_, count)| *count <= 1)
                .map(|(group, _)| group)
                .collect()
        };
        for track in &mut self.tracks {
            for clip in &mut track.clips {
                if clip.group.is_some_and(|group| orphans.contains(&group)) {
                    clip.group = None;
                }
            }
        }

        if self.sources.is_empty() {
            self.chapters.clear();
        } else {
            let max_end = self.duration();
            for ch in &mut self.chapters {
                ch.time = ch.time.clamp(Time::ZERO, max_end);
            }
            self.sort_chapters();
        }
        self.set_playhead(self.playhead);
        true
    }

    /// Removes every empty span by sliding clips left until they touch.
    ///
    /// Returns a copy so callers can plan an export without disturbing the
    /// user's timeline: the gaps are a view/export concern, not an edit.
    /// Clips keep their source in/out points, so nothing is trimmed.
    pub fn without_gaps(&self) -> Self {
        let mut out = self.clone();
        // Record the old -> new span mapping on the video track before moving
        // clips so chapter markers stay aligned with their scenes.
        let mut spans: Vec<(Time, Time, Time)> = Vec::new();
        if let Some(video) = self.video_track() {
            let mut cursor = Time::ZERO;
            for clip in &video.clips {
                spans.push((clip.timeline_start, clip.timeline_end(), cursor));
                cursor = cursor.saturating_add(clip.duration());
            }
        }
        for track in &mut out.tracks {
            let mut cursor = Time::ZERO;
            for clip in &mut track.clips {
                clip.timeline_start = cursor;
                cursor = clip.timeline_end();
            }
        }
        let packed_end = out.duration();
        for ch in &mut out.chapters {
            ch.time = remap_without_gaps(ch.time, &spans, packed_end);
        }
        out.sort_chapters();
        out
    }

    /// Half-open holes before video clips. Trailing workspace is never a gap.
    pub fn gaps(&self) -> impl Iterator<Item = (Time, Time)> + '_ {
        self.video_track()
            .into_iter()
            .flat_map(|track| &track.clips)
            .scan(Time::ZERO, |cursor, clip| {
                let start = *cursor;
                *cursor = clip.timeline_end();
                Some((start, clip.timeline_start))
            })
            .filter(|(start, end)| start < end)
    }

    pub fn gap_at(&self, time: Time) -> Option<(Time, Time)> {
        self.gaps()
            .find(|&(start, end)| start <= time && time < end)
    }

    pub fn close_gap_at(&mut self, time: Time) -> bool {
        let Some((start, end)) = self.gap_at(time) else {
            return false;
        };
        let shift = |t: Time| t.saturating_sub(t.clamp(start, end).saturating_sub(start));
        for track in &mut self.tracks {
            for clip in &mut track.clips {
                if clip.timeline_start >= end {
                    clip.timeline_start = shift(clip.timeline_start);
                }
            }
        }
        for chapter in &mut self.chapters {
            chapter.time = shift(chapter.time);
        }
        self.sort_chapters();
        self.set_playhead(shift(self.playhead));
        true
    }

    pub fn close_all_gaps(&mut self) {
        let playhead = self.gaps().fold(self.playhead, |time, (start, end)| {
            time.saturating_sub(self.playhead.clamp(start, end).saturating_sub(start))
        });
        *self = self.without_gaps();
        self.set_playhead(playhead);
    }

    pub fn chapter(&self, id: ChapterId) -> Option<&Chapter> {
        self.chapters.iter().find(|c| c.id == id)
    }

    /// Adds a chapter at `time` (clamped to the timeline) and returns its id.
    pub fn add_chapter(&mut self, time: Time, title: String) -> ChapterId {
        let id = self.alloc_chapter_id();
        let clamped = time.clamp(Time::ZERO, self.duration());
        self.chapters.push(Chapter {
            id,
            time: clamped,
            title,
        });
        self.sort_chapters();
        id
    }

    pub fn rename_chapter(&mut self, id: ChapterId, title: String) -> bool {
        let Some(ch) = self.chapters.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        if ch.title == title {
            return false;
        }
        ch.title = title;
        true
    }

    pub fn move_chapter(&mut self, id: ChapterId, time: Time) -> bool {
        let clamped = time.clamp(Time::ZERO, self.duration());
        let Some(ch) = self.chapters.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        if ch.time == clamped {
            return false;
        }
        ch.time = clamped;
        self.sort_chapters();
        true
    }

    pub fn delete_chapter(&mut self, id: ChapterId) -> bool {
        let before = self.chapters.len();
        self.chapters.retain(|c| c.id != id);
        self.chapters.len() != before
    }

    pub fn clear_chapters(&mut self) -> bool {
        if self.chapters.is_empty() {
            return false;
        }
        self.chapters.clear();
        true
    }

    /// Generates chapters at the start of every video clip that does not
    /// already have a chapter within 100 ms. Returns how many were added.
    pub fn chapters_from_clips(&mut self) -> usize {
        let Some(track) = self.video_track() else {
            return 0;
        };
        let to_add: Vec<(Time, String)> = track
            .clips
            .iter()
            .filter(|clip| {
                !self
                    .chapters
                    .iter()
                    .any(|ch| (ch.time.micros() - clip.timeline_start.micros()).abs() <= 100_000)
            })
            .map(|clip| {
                let stem = std::path::Path::new(&clip.name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| clip.name.clone());
                (clip.timeline_start, stem)
            })
            .collect();
        let added = to_add.len();
        for (time, title) in to_add {
            self.add_chapter(time, title);
        }
        added
    }

    fn sort_chapters(&mut self) {
        self.chapters.sort_by_key(|c| (c.time, c.id));
    }

    pub fn set_playhead(&mut self, t: Time) {
        self.playhead = t.clamp(Time::ZERO, self.duration());
    }

    /// Moves the playhead by `delta`, clamped to the timeline.
    pub fn nudge_playhead(&mut self, delta: Time) {
        self.set_playhead(self.playhead.saturating_add(delta));
    }
}

/// Maps a timeline timestamp across collapsed gaps using `(old_start, old_end, new_start)` spans.
fn remap_without_gaps(time: Time, spans: &[(Time, Time, Time)], packed_end: Time) -> Time {
    for &(old_start, old_end, new_start) in spans {
        if time < old_start {
            // Fell inside a gap right before this clip: collapse to the seam.
            return new_start;
        }
        if time < old_end {
            return new_start.saturating_add(time.saturating_sub(old_start));
        }
    }
    packed_end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{probe, KeyframeIndex};

    fn sample(name: &str, seconds: f64) -> MediaSource {
        let json = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/ffprobe/sample_h264.json"),
        )
        .unwrap();
        let mut info = probe::parse(std::path::Path::new(name), &json).unwrap();
        info.duration = Time::from_secs(seconds);
        MediaSource::new(
            SourceId(0),
            info,
            KeyframeIndex::new(vec![Time::ZERO, Time::from_secs(seconds)]),
        )
    }

    fn project_with(durations: &[f64]) -> Project {
        let mut project = Project::empty();
        for (index, seconds) in durations.iter().enumerate() {
            let id = project.alloc_source_id();
            let mut source = sample(&format!("clip{index}.mp4"), *seconds);
            source.id = id;
            project.add_source(source);
        }
        project
    }

    #[test]
    fn empty_project_has_two_tracks_and_no_duration() {
        let project = Project::empty();
        assert_eq!(project.tracks.len(), 2);
        assert_eq!(project.video_track().unwrap().label(), "V1");
        assert_eq!(project.audio_track().unwrap().label(), "A1");
        assert_eq!(project.duration(), Time::ZERO);
        assert!(project.is_empty());
    }

    #[test]
    fn sources_are_appended_end_to_end() {
        let project = project_with(&[3.0, 5.0, 2.0]);
        let track = project.video_track().unwrap();
        assert_eq!(track.clips.len(), 3);

        let starts: Vec<Time> = track.clips.iter().map(|c| c.timeline_start).collect();
        assert_eq!(
            starts,
            vec![Time::ZERO, Time::from_secs(3.0), Time::from_secs(8.0)]
        );
        assert_eq!(project.duration(), Time::from_secs(10.0));
        assert_eq!(project.placed_duration(), Time::from_secs(10.0));
    }

    #[test]
    fn resolves_timeline_positions_across_clips() {
        let project = project_with(&[3.0, 5.0]);

        let (source, t) = project.resolve(Time::from_secs(2.0)).unwrap();
        assert!(source.path().to_string_lossy().contains("clip0"));
        assert_eq!(t, Time::from_secs(2.0));

        // 7 s on the timeline is 4 s into the second clip (which starts at 3 s).
        let (source, t) = project.resolve(Time::from_secs(7.0)).unwrap();
        assert!(source.path().to_string_lossy().contains("clip1"));
        assert_eq!(t, Time::from_secs(4.0));

        // Past the end there is nothing to resolve.
        assert!(project.resolve(Time::from_secs(20.0)).is_none());
    }

    #[test]
    fn remove_source_drops_its_clips() {
        let mut project = project_with(&[3.0, 2.0]);
        let removed = project.sources[0].id;
        let kept = project.sources[1].id;

        assert!(project.remove_source(removed));

        assert_eq!(project.sources.len(), 1);
        assert_eq!(project.sources[0].id, kept);
        let remaining: Vec<_> = project
            .video_track()
            .unwrap()
            .clips
            .iter()
            .map(|clip| clip.source_id)
            .collect();
        assert_eq!(remaining, vec![kept]);
        // Every clip still points at a source that exists.
        for clip in project.video_track().unwrap().clips.iter() {
            assert!(project.source(clip.source_id).is_some());
        }
    }

    #[test]
    fn remove_unknown_source_is_a_no_op() {
        let mut project = project_with(&[3.0]);
        assert!(!project.remove_source(SourceId(9999)));
        assert_eq!(project.sources.len(), 1);
        assert_eq!(project.video_track().unwrap().clips.len(), 1);
    }

    #[test]
    fn removing_a_source_clamps_the_playhead() {
        let mut project = project_with(&[3.0, 2.0]);
        project.set_playhead(Time::from_secs(4.5));
        let first = project.sources[0].id;
        project.remove_source(first);
        // The timeline shrank to 2 s, so the playhead must follow.
        assert!(project.playhead <= project.duration());
    }

    #[test]
    fn without_gaps_butts_clips_together() {
        let mut project = project_with(&[3.0, 2.0]);
        let second = project.video_track().unwrap().clips[1].id;
        // Leave a 4 s hole between the two clips.
        project.move_clip(second, Time::from_secs(7.0)).unwrap();
        assert_eq!(project.duration(), Time::from_secs(9.0));

        let packed = project.without_gaps();
        let starts: Vec<Time> = packed
            .video_track()
            .unwrap()
            .clips
            .iter()
            .map(|c| c.timeline_start)
            .collect();
        assert_eq!(starts, vec![Time::ZERO, Time::from_secs(3.0)]);
        assert_eq!(packed.duration(), Time::from_secs(5.0));

        // Source ranges are untouched: this is a layout change, not a trim.
        let clip = &packed.video_track().unwrap().clips[1];
        assert_eq!(clip.source_in, Time::ZERO);
        assert_eq!(clip.source_out, Time::from_secs(2.0));

        // The original project still has its gap.
        assert_eq!(project.duration(), Time::from_secs(9.0));
    }

    #[test]
    fn without_gaps_keeps_a_contiguous_timeline_unchanged() {
        let project = project_with(&[4.0, 4.0]);
        assert_eq!(project.without_gaps(), project);
    }

    #[test]
    fn playhead_is_clamped_to_the_timeline() {
        let mut project = project_with(&[4.0]);
        project.set_playhead(Time::from_secs(10.0));
        assert_eq!(project.playhead, Time::from_secs(4.0));

        project.set_playhead(Time::from_secs(-5.0));
        assert_eq!(project.playhead, Time::ZERO);

        project.nudge_playhead(Time::from_secs(1.0));
        assert_eq!(project.playhead, Time::from_secs(1.0));
    }

    #[test]
    fn clips_in_range_crosses_tracks() {
        let project = project_with(&[3.0, 5.0]);
        let range = TimeRange::new(Time::from_secs(2.0), Time::from_secs(4.0)).unwrap();
        let found = project.clips_in(range);
        // The 0-3 s clip ends inside the range and the 3-8 s clip starts at
        // its edge, so both intersect a 2-4 s window.
        assert_eq!(found.len(), 2);
        assert!(found
            .iter()
            .all(|entry| entry.track.kind == TrackKind::Video));
    }

    #[test]
    fn clip_lookup_by_id() {
        let project = project_with(&[3.0, 5.0]);
        let first = project.video_track().unwrap().clips[0].id;
        assert_eq!(
            project.clip(first).unwrap().clip.duration(),
            Time::from_secs(3.0)
        );
        assert!(project.clip(ClipId(9999)).is_none());
    }

    #[test]
    fn chapters_crud_and_ordering() {
        let mut project = project_with(&[10.0]);
        let b = project.add_chapter(Time::from_secs(6.0), "Second".into());
        let a = project.add_chapter(Time::from_secs(2.0), "First".into());
        assert_eq!(project.chapters.len(), 2);
        assert_eq!(project.chapters[0].id, a);
        assert_eq!(project.chapters[1].id, b);

        assert!(project.rename_chapter(a, "Opening".into()));
        assert_eq!(project.chapter(a).unwrap().title, "Opening");

        assert!(project.move_chapter(b, Time::from_secs(1.0)));
        assert_eq!(project.chapters[0].id, b);
        assert_eq!(project.chapters[0].time, Time::from_secs(1.0));

        assert!(project.delete_chapter(a));
        assert_eq!(project.chapters.len(), 1);
        assert!(project.clear_chapters());
        assert!(project.chapters.is_empty());
    }

    #[test]
    fn close_gaps_handles_leading_interior_and_trailing_positions() {
        let mut p = project_with(&[3., 4.]);
        let t = Time::from_secs;
        let clips = &mut p.video_track_mut().unwrap().clips;
        clips[0].timeline_start = t(2.);
        clips[1].timeline_start = t(8.);
        p.set_playhead(t(10.));
        p.add_chapter(t(6.), "gap".into());
        p.add_chapter(t(9.), "scene".into());
        assert!(!p.close_gap_at(t(12.)));
        assert!(!p.close_gap_at(t(8.)));
        assert!(p.close_gap_at(t(5.)));
        assert_eq!(p.chapters[0].time, t(5.));
        assert_eq!(p.chapters[1].time, t(6.));
        assert_eq!(p.playhead, t(7.));
        p.close_all_gaps();
        assert_eq!(p.playhead, t(5.));
        assert_eq!(p.chapters[1].time, t(4.));
        assert!(p.gaps().next().is_none());
    }

    #[test]
    fn without_gaps_remaps_chapters_across_collapsed_holes() {
        let mut project = project_with(&[3.0, 4.0]);
        let second = project.video_track().unwrap().clips[1].id;
        // Move second clip to start at 7s (leaving a 4s gap [3, 7)).
        project.move_clip(second, Time::from_secs(7.0)).unwrap();

        project.add_chapter(Time::from_secs(1.0), "In first".into());
        project.add_chapter(Time::from_secs(5.0), "In gap".into());
        project.add_chapter(Time::from_secs(9.0), "In second".into());

        let packed = project.without_gaps();
        let times: Vec<(Time, &str)> = packed
            .chapters
            .iter()
            .map(|c| (c.time, c.title.as_str()))
            .collect();
        assert_eq!(
            times,
            vec![
                (Time::from_secs(1.0), "In first"),
                (Time::from_secs(3.0), "In gap"),
                (Time::from_secs(5.0), "In second"),
            ]
        );
    }

    #[test]
    fn chapters_from_clips_creates_non_duplicate_markers() {
        let mut project = project_with(&[3.0, 5.0]);
        let added = project.chapters_from_clips();
        assert_eq!(added, 2);
        assert_eq!(project.chapters[0].time, Time::ZERO);
        assert_eq!(project.chapters[0].title, "clip0");
        assert_eq!(project.chapters[1].time, Time::from_secs(3.0));
        assert_eq!(project.chapters[1].title, "clip1");
        // Calling again does not duplicate existing markers.
        assert_eq!(project.chapters_from_clips(), 0);
    }

    #[test]
    fn add_source_imports_embedded_chapters_offset_to_clip_start() {
        let mut project = project_with(&[4.0]);
        let id = project.alloc_source_id();
        let mut src = sample("part2.mp4", 6.0);
        src.id = id;
        let mut info = (*src.info).clone();
        info.chapters = vec![
            crate::media::SourceChapter {
                start: Time::ZERO,
                end: Time::from_secs(2.0),
                title: "Part 2 Start".into(),
            },
            crate::media::SourceChapter {
                start: Time::from_secs(2.5),
                end: Time::from_secs(6.0),
                title: "Part 2 Climax".into(),
            },
        ];
        src.info = std::sync::Arc::new(info);
        project.add_source(src);

        assert_eq!(project.chapters.len(), 2);
        assert_eq!(project.chapters[0].time, Time::from_secs(4.0));
        assert_eq!(project.chapters[0].title, "Part 2 Start");
        assert_eq!(project.chapters[1].time, Time::from_secs(6.5));
        assert_eq!(project.chapters[1].title, "Part 2 Climax");
    }
}
