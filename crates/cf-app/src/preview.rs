//! Cancellable single-frame seeks and bounded timeline playback.
use crate::frame_cache::FrameCache;
use cf_core::media::preview::{decode_cancellable, DecodeCancel, SeekMode};
use cf_core::media::{preview_size, FfmpegInstall, Frame, MediaInfo, PlaybackProcess, PreviewSize};
use cf_core::time::Time;
use cf_core::SourceId;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;

type StripKey = (SourceId, usize);
type Sample = (StripKey, Arc<Frame>);
type StripJob = (StripKey, Arc<cf_core::media::KeyframeStrip>);

/// Independent of FFmpeg so a cold seek never stalls pointer feedback.
pub struct Samples {
    jobs: Sender<StripJob>,
    ready: Receiver<Sample>,
    wanted: Option<StripKey>,
}
impl Samples {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (jobs, rx) = mpsc::channel::<StripJob>();
        let (tx, ready) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("clipforge-samples".into())
            .spawn(move || {
                let mut cache = std::collections::VecDeque::<Sample>::new();
                let mut bytes = 0;
                let mut previous = None;
                while let Ok(job) = rx.recv() {
                    let ((id, index), strip) = rx.try_iter().last().unwrap_or(job);
                    let neighbor = match previous {
                        Some((source, last)) if source == id && last > index => {
                            index.checked_sub(1)
                        }
                        _ => index.checked_add(1),
                    };
                    previous = Some((id, index));
                    for n in [Some(index), neighbor]
                        .into_iter()
                        .flatten()
                        .filter(|n| *n < strip.len())
                    {
                        let key = (id, n);
                        let frame = if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
                            cache.remove(pos).unwrap().1
                        } else {
                            let Ok(frame) = strip.decode(n) else {
                                continue;
                            };
                            bytes += frame.byte_len();
                            Arc::new(frame)
                        };
                        cache.push_back((key, frame.clone()));
                        while bytes > 32 * 1024 * 1024 {
                            bytes -= cache.pop_front().unwrap().1.byte_len();
                        }
                        if n == index {
                            if tx.send((key, frame)).is_err() {
                                return;
                            }
                            ctx.request_repaint();
                        }
                    }
                }
            })
            .expect("spawning sample worker");
        Self {
            jobs,
            ready,
            wanted: None,
        }
    }
    pub fn request(
        &mut self,
        id: SourceId,
        strip: Arc<cf_core::media::KeyframeStrip>,
        at: Time,
    ) -> bool {
        let Some(index) = strip.index_at_or_before(at) else {
            return false;
        };
        let key = (id, index);
        if self.wanted != Some(key) {
            let _ = self.jobs.send((key, strip));
        }
        self.wanted = Some(key);
        true
    }
    pub fn clear(&mut self) {
        self.wanted = None;
    }
    pub fn take(&mut self) -> Option<Sample> {
        self.ready
            .try_iter()
            .filter(|(k, _)| Some(*k) == self.wanted)
            .last()
    }
}

/// What the UI asks the worker to do.
#[derive(Debug)]
pub enum PreviewRequest {
    /// Decode a single preview frame.
    Seek {
        generation: u64,
        time: Time,
        mode: SeekMode,
    },
    Stop,
    /// Switch sources. `max_edge` caps the decoded resolution.
    Source {
        id: SourceId,
        install: Arc<FfmpegInstall>,
        path: PathBuf,
        info: Arc<MediaInfo>,
        max_edge: u32,
    },
    /// Drops cached frames, e.g. after the preview quality changed.
    ClearCache,
    Shutdown,
}

/// What the worker reports back.
#[derive(Debug)]
pub enum PreviewEvent {
    Frame {
        generation: u64,
        frame: Frame,
        size: PreviewSize,
    },
    Failed {
        generation: u64,
        detail: String,
    },
}

/// Handle to the worker thread.
pub struct PreviewWorker {
    tx: Sender<(PreviewRequest, DecodeCancel)>,
    active: DecodeCancel,
    ctx: egui::Context,
    events: Receiver<PreviewEvent>,
}

impl PreviewWorker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel::<PreviewEvent>();

        let repaint = ctx.clone();
        std::thread::Builder::new()
            .name("clipforge-preview".to_owned())
            .spawn(move || run_loop(rx, event_tx, repaint))
            .expect("spawning the preview worker");

        Self {
            tx,
            events,
            active: DecodeCancel::default(),
            ctx,
        }
    }

    pub fn wake_after(&self, delay: Duration) {
        self.ctx.request_repaint_after(delay);
    }
    pub fn send(&mut self, request: PreviewRequest) {
        self.active.cancel();
        self.active = DecodeCancel::default();
        let _ = self.tx.send((request, self.active.clone()));
    }

    /// Drains pending events, collapsing any burst of frames into the newest.
    pub fn drain(&self) -> DrainedEvents {
        let mut newest_frame = None;
        let mut failures = Vec::new();

        loop {
            match self.events.try_recv() {
                Ok(PreviewEvent::Frame {
                    generation,
                    frame,
                    size,
                }) => {
                    newest_frame = Some(IncomingFrame {
                        generation,
                        frame,
                        size,
                    });
                }
                Ok(PreviewEvent::Failed { generation, detail }) => {
                    failures.push((generation, detail));
                }

                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        DrainedEvents {
            newest_frame,
            failures,
        }
    }
}

/// One frame on its way to the UI.
pub struct IncomingFrame {
    pub generation: u64,
    pub frame: Frame,
    pub size: PreviewSize,
}

pub struct DrainedEvents {
    pub newest_frame: Option<IncomingFrame>,
    pub failures: Vec<(u64, String)>,
}

struct ActiveSource {
    id: SourceId,
    install: Arc<FfmpegInstall>,
    path: PathBuf,
    info: Arc<MediaInfo>,
    size: PreviewSize,
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        self.active.cancel();
    }
}

fn run_loop(
    rx: Receiver<(PreviewRequest, DecodeCancel)>,
    event_tx: Sender<PreviewEvent>,
    ctx: egui::Context,
) {
    let mut source: Option<ActiveSource> = None;
    let mut cache = FrameCache::default();
    while let Ok((request, cancel)) = rx.recv() {
        match request {
            PreviewRequest::Shutdown => break,
            PreviewRequest::Source {
                id,
                install,
                path,
                info,
                max_edge,
            } => {
                let size = preview_size(&info, max_edge);
                source = Some(ActiveSource {
                    id,
                    install,
                    path,
                    info,
                    size,
                });
            }
            PreviewRequest::ClearCache => {
                cache.clear();
            }
            PreviewRequest::Stop => {}
            PreviewRequest::Seek {
                generation,
                time,
                mode,
            } => {
                if cancel.cancelled() {
                    continue;
                }
                let Some(active) = &source else { continue };
                let rate = active.info.video.frame_rate;

                // A cached frame is indistinguishable from a decoded one, so
                // answer immediately — this is what keeps scrubbing responsive
                // on a clip the user has already looked at.
                if let Some(mut frame) = cache.get(active.id, rate, time) {
                    frame.time = time;
                    let _ = event_tx.send(PreviewEvent::Frame {
                        generation,
                        frame,
                        size: active.size,
                    });
                    ctx.request_repaint();
                    continue;
                }

                let result = decode_cancellable(
                    &active.install,
                    &active.path,
                    &active.info,
                    time,
                    active.size,
                    mode,
                    &cancel,
                );
                if cancel.cancelled() {
                    continue;
                }
                match result {
                    Ok(frame) => {
                        if mode != SeekMode::Keyframe {
                            cache.insert(active.id, rate, frame.clone());
                        }
                        let _ = event_tx.send(PreviewEvent::Frame {
                            generation,
                            frame,
                            size: active.size,
                        });
                    }
                    Err(err) => {
                        let _ = event_tx.send(PreviewEvent::Failed {
                            generation,
                            detail: err.detail(),
                        });
                    }
                }
                ctx.request_repaint();
            }
        }
    }
}

#[derive(Clone)]
pub struct Span {
    pub path: PathBuf,
    pub info: Arc<MediaInfo>,
    pub start: Time,
    pub end: Time,
    pub source_in: Time,
}

const AHEAD: usize = 5;
enum Packet {
    Picture(Frame),
    End(Time),
    Failed(String),
}

/// A private channel per transport run prevents late frames or EOF from
/// affecting a subsequent play. Dropping the receiver unblocks a full sender.
pub struct Playback {
    cancel: DecodeCancel,
    frames: Receiver<Packet>,
    recycle: mpsc::SyncSender<Vec<u8>>,
    pending: Option<Packet>,
    anchor: Option<(Instant, Time)>,
    started: Instant,
    shown: u64,
    skipped: u64,
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.cancel.cancel();
        log::debug!(
            "preview: {} presented, {} late frames skipped",
            self.shown,
            self.skipped
        );
    }
}

impl PreviewWorker {
    pub fn play(
        &mut self,
        install: Arc<FfmpegInstall>,
        spans: Vec<Span>,
        from: Time,
        edge: u32,
    ) -> Playback {
        self.send(PreviewRequest::Stop);
        let (tx, frames) = mpsc::sync_channel(AHEAD);
        let (recycle, buffers) = mpsc::sync_channel(AHEAD + 3);
        let cancel = DecodeCancel::default();
        let token = cancel.clone();
        let ctx = self.ctx.clone();
        let started = Instant::now();
        std::thread::Builder::new()
            .name("clipforge-playback".into())
            .spawn(move || {
                let send = |packet| {
                    if token.cancelled() || tx.send(packet).is_err() {
                        return false;
                    }
                    ctx.request_repaint();
                    true
                };
                let mut cursor = from;
                for span in spans {
                    if token.cancelled() {
                        return;
                    }
                    if span.start > cursor
                        && !send(Packet::Picture(Frame {
                            width: 2,
                            height: 2,
                            rgba: [0, 0, 0, 255].repeat(4),
                            time: cursor,
                        }))
                    {
                        return;
                    }
                    let size = preview_size(&span.info, edge);
                    let mut process = match PlaybackProcess::prefetch(
                        &install,
                        &span.path,
                        &span.info,
                        span.source_in,
                        size,
                        &token,
                    ) {
                        Ok(p) => p,
                        Err(e) => {
                            send(Packet::Failed(e.detail()));
                            return;
                        }
                    };
                    let rate = span.info.video.frame_rate;
                    let mut index = 0;
                    loop {
                        let at = span.start.saturating_add(rate.time_of_frame(index));
                        if at >= span.end || token.cancelled() {
                            break;
                        }
                        let mut buf = buffers.try_recv().unwrap_or_default();
                        let Some(mut frame) = process.next_frame(&mut buf) else {
                            if index == 0 {
                                send(Packet::Failed("preview decoder returned no frames".into()));
                                return;
                            }
                            break;
                        };
                        frame.time = at;
                        if !send(Packet::Picture(frame)) {
                            return;
                        }
                        index += 1;
                    }
                    cursor = span.end;
                }
                send(Packet::End(cursor));
            })
            .expect("spawning playback");
        Playback {
            cancel,
            frames,
            recycle,
            pending: None,
            anchor: None,
            started,
            shown: 0,
            skipped: 0,
        }
    }
}

pub enum Presentation {
    Picture(Frame),
    Wait,
    Finished(Time),
    Failed(String),
}
impl Playback {
    #[cfg(test)]
    pub fn presented(&self) -> u64 {
        self.shown
    }
    pub fn recycle(&self, frame: Frame) {
        let _ = self.recycle.try_send(frame.rgba);
    }
    pub fn position(&self, now: Instant) -> Option<Time> {
        self.anchor
            .map(|(at, t)| t.saturating_add(Time::from_secs(now.duration_since(at).as_secs_f64())))
    }
    pub fn poll(&mut self, ctx: &egui::Context, audio: Option<Time>, now: Instant) -> Presentation {
        let mut chosen = None;
        let mut position = self.position(now);
        if let Some(t) = audio {
            self.anchor = Some((now, t));
            position = Some(t);
        }
        for _ in 0..=AHEAD {
            let packet = match self
                .pending
                .take()
                .map(Ok)
                .unwrap_or_else(|| self.frames.try_recv())
            {
                Ok(p) => p,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Presentation::Failed("preview channel closed".into())
                }
            };
            let due = match &packet {
                Packet::Picture(f) => f.time,
                Packet::End(t) => *t,
                Packet::Failed(_) => Time::ZERO,
            };
            if let Some(t) = position {
                if due > t {
                    self.pending = Some(packet);
                    ctx.request_repaint_after(
                        Duration::from_micros((due.micros() - t.micros()) as u64)
                            .min(Duration::from_millis(33)),
                    );
                    break;
                }
            } else {
                self.anchor = Some((now, due));
                position = Some(due);
                log::debug!(
                    "preview first frame in {:?}",
                    now.duration_since(self.started)
                );
            }
            match packet {
                Packet::Picture(frame) => {
                    if let Some(old) = chosen.replace(frame) {
                        self.recycle(old);
                        self.skipped += 1;
                    }
                }
                terminal => {
                    if chosen.is_some() {
                        self.pending = Some(terminal);
                        ctx.request_repaint();
                        break;
                    }
                    return match terminal {
                        Packet::End(t) => Presentation::Finished(t),
                        Packet::Failed(e) => Presentation::Failed(e),
                        _ => unreachable!(),
                    };
                }
            }
        }
        if let Some(frame) = chosen {
            self.shown += 1;
            if self.pending.is_none() {
                ctx.request_repaint();
            }
            Presentation::Picture(frame)
        } else {
            Presentation::Wait
        }
    }
}

/// Maps a timeline position and frame rate to the nearest frame boundary.
#[allow(dead_code)] // used by P3 scrubbing
pub fn snap_to_frame(time: Time, frame_rate: cf_core::FrameRate) -> Time {
    let frame = frame_rate.frame_at(time);
    let snapped = frame_rate.time_of_frame(frame.max(0));
    snapped.max(Time::ZERO)
}

/// Steps exactly one frame forward or backward.
pub fn step_frames(time: Time, frame_rate: cf_core::FrameRate, delta: i64, duration: Time) -> Time {
    let current = frame_rate.frame_at(time);
    let target = (current + delta).max(0);
    let stepped = frame_rate.time_of_frame(target);
    stepped.clamp(Time::ZERO, duration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::FrameRate;

    const FPS30: FrameRate = FrameRate { num: 30, den: 1 };

    #[test]
    fn scheduler_holds_early_frames_skips_late_and_waits_for_end() {
        let (tx, frames) = mpsc::sync_channel(AHEAD);
        let (recycle, pool) = mpsc::sync_channel(AHEAD);
        let now = Instant::now();
        let mut run = Playback {
            cancel: DecodeCancel::default(),
            frames,
            recycle,
            pending: None,
            anchor: None,
            started: now,
            shown: 0,
            skipped: 0,
        };
        let ctx = egui::Context::default();
        for i in 0..4 {
            tx.send(Packet::Picture(Frame {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
                time: FPS30.time_of_frame(i),
            }))
            .unwrap();
        }
        let end = FPS30.time_of_frame(4);
        tx.send(Packet::End(end)).unwrap();
        assert!(matches!(run.poll(&ctx,None,now),Presentation::Picture(f) if f.time==Time::ZERO));
        assert!(matches!(
            run.poll(&ctx, None, now + Duration::from_millis(15)),
            Presentation::Wait
        ));
        assert!(
            matches!(run.poll(&ctx,Some(Time(72000)),now),Presentation::Picture(f) if f.time==FPS30.time_of_frame(2))
        );
        assert_eq!(run.skipped, 1);
        assert_eq!(pool.try_recv().unwrap().len(), 4);
        assert!(
            matches!(run.poll(&ctx,None,now+Duration::from_millis(30)),Presentation::Picture(f) if f.time==FPS30.time_of_frame(3))
        );
        assert!(
            matches!(run.poll(&ctx,None,now+Duration::from_millis(62)),Presentation::Finished(t) if t==end)
        );
    }

    #[test]
    #[ignore = "requires FFmpeg and video fixtures"]
    fn playback_trims_crosses_gap_and_switches_sources() {
        use cf_core::media::{discover, probe};
        let install = Arc::new(discover(None).unwrap().0);
        let span = |name: &str, start, end| {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/media")
                .join(name);
            let info = Arc::new(probe::probe(&install, &path).unwrap());
            Span {
                path,
                info,
                start: Time(start),
                end: Time(end),
                source_in: Time(300000),
            }
        };
        let spans = vec![
            span("sample_h264.mp4", 0, 100000),
            span("sample_noaudio.webm", 200000, 300000),
        ];
        let mut worker = PreviewWorker::spawn(egui::Context::default());
        let run = worker.play(install, spans, Time::ZERO, 360);
        let mut times = vec![];
        loop {
            match run.frames.recv_timeout(Duration::from_secs(5)).unwrap() {
                Packet::Picture(f) => {
                    if times.is_empty() {
                        eprintln!("first decoded frame {:?}", run.started.elapsed());
                    }
                    assert_eq!(f.width == 2, f.time == Time(100000));
                    times.push(f.time.micros());
                    run.recycle(f);
                }
                Packet::End(t) => {
                    assert_eq!(t, Time(300000));
                    break;
                }
                Packet::Failed(e) => panic!("{e}"),
            }
        }
        assert_eq!(&times[..5], &[0, 33333, 66666, 100000, 200000]);
        assert!(times.windows(2).all(|p| p[0] < p[1]));
        assert!(times.last().unwrap() < &300000);
    }

    /// Drives a real worker: a burst of seeks must be coalesced to the newest,
    /// so scrubbing never waits behind decodes the user has moved past.
    #[test]
    #[ignore = "requires a real FFmpeg and the sample fixture"]
    fn queued_seeks_are_coalesced_to_the_newest() {
        use cf_core::media::{discover, probe};

        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/media/sample_h264.mp4");
        let (install, _) = discover(None).expect("FFmpeg is required");
        let install = Arc::new(install);
        let info = Arc::new(probe::probe(&install, &fixture).expect("probe"));

        let mut worker = PreviewWorker::spawn(egui::Context::default());
        worker.send(PreviewRequest::Source {
            id: SourceId(1),
            install,
            path: fixture,
            info,
            max_edge: 360,
        });

        // A drag: one seek per pointer move, generations only ever increase.
        // The worker must answer the last one and skip the rest, otherwise the
        // picture lags behind the pointer by every queued decode.
        const SEEK_COUNT: u64 = 12;
        for generation in 1..=SEEK_COUNT {
            worker.send(PreviewRequest::Seek {
                generation,
                time: Time::from_micros(200_000 * generation as i64),
                mode: SeekMode::Fast,
            });
        }

        let mut answered = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            if let Some(frame) = worker.drain().newest_frame {
                answered.push(frame.generation);
                if frame.generation == SEEK_COUNT {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        worker.send(PreviewRequest::Shutdown);

        assert_eq!(
            answered.last().copied(),
            Some(SEEK_COUNT),
            "the newest seek must be answered, got {answered:?}"
        );
        assert!(
            answered.len() < SEEK_COUNT as usize,
            "stale seeks should be skipped, but every one was decoded: {answered:?}"
        );
    }

    #[test]
    fn snaps_to_nearest_frame() {
        // 16.5 ms is closer to frame 0 (0 ms) than to frame 1 (33.3 ms).
        assert_eq!(snap_to_frame(Time(16_500), FPS30), Time(0));
        assert_eq!(snap_to_frame(Time(20_000), FPS30), Time(33_333));
        assert_eq!(snap_to_frame(Time(0), FPS30), Time(0));
    }

    #[test]
    fn steps_forward_one_frame() {
        assert_eq!(step_frames(Time(0), FPS30, 1, Time::MAX), Time(33_333));
        assert_eq!(step_frames(Time(33_333), FPS30, 1, Time::MAX), Time(66_666));
    }

    #[test]
    fn steps_backward_one_frame() {
        assert_eq!(
            step_frames(Time(66_666), FPS30, -1, Time::MAX),
            Time(33_333)
        );
    }

    #[test]
    fn stepping_never_goes_negative() {
        assert_eq!(step_frames(Time(0), FPS30, -1, Time::MAX), Time::ZERO);
        assert_eq!(step_frames(Time(5_000), FPS30, -5, Time::MAX), Time::ZERO);
    }

    #[test]
    fn stepping_clamps_to_duration() {
        let duration = Time(1_000_000);
        assert_eq!(step_frames(Time(990_000), FPS30, 10, duration), duration);
    }

    #[test]
    fn ntsc_stepping_is_exact() {
        let ntsc = FrameRate {
            num: 30000,
            den: 1001,
        };
        let one = step_frames(Time(0), ntsc, 1, Time::MAX);
        assert_eq!(one, Time(33_366));
        let back = step_frames(one, ntsc, -1, Time::MAX);
        assert_eq!(back, Time::ZERO);
    }
}
