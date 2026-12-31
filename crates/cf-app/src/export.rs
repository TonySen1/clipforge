//! Export worker.
//!
//! Runs one job at a time on a background thread. Two shapes:
//!
//! * **Lossless, one segment** — a single `-c copy` invocation.
//! * **Lossless, many segments** — each segment is copied into a native
//!   intermediate, then the `concat` demuxer joins them with `-c copy`.
//! * **Precise** — one invocation with a `-filter_complex` graph.
//!
//! Invariants for every shape:
//!
//! 1. writes to `<output>.part` so a cancelled job never leaves a file that
//!    looks finished;
//! 2. reads `-progress pipe:1` on its own thread for the progress bar;
//! 3. drains `stderr` on *another* thread — if nobody reads it, a chatty
//!    FFmpeg fills the pipe buffer and blocks forever;
//! 4. on success renames `.part` to the final path; on cancel or failure
//!    deletes it.

use crate::cover::Attachment;
use cf_core::media::export::{
    build_lossless_command_with_chapters, build_precise_command_for,
    build_precise_command_with_chapters, cleanup_temp, container_for, finalize_output, temp_path,
    write_ffmetadata_file, ExportChapter, GraphStreams, LosslessCut, LosslessPlan, PrecisePlan,
    PreciseSettings, Segment, SmartCutPlan, TimelinePiece, VideoCodecChoice,
};
use cf_core::media::ffmpeg::{hidden_command, FfmpegInstall};
use cf_core::media::progress::{percent, stderr_summary, ProgressParser};
use cf_core::time::Time;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};

/// A source file the job needs to read.
#[derive(Clone, Debug)]
pub struct JobSource {
    pub id: cf_core::SourceId,
    pub path: PathBuf,
    pub has_audio: bool,
}

/// Everything the worker needs to run one job.
#[derive(Debug)]
pub enum ExportJob {
    /// One clip, stream copy.
    LosslessSingle {
        label: String,
        install: Arc<FfmpegInstall>,
        source: PathBuf,
        whole_mp4: bool,
        output: PathBuf,
        plan: LosslessPlan,
        has_audio: bool,
    },
    /// Several segments, each stream-copied then concatenated.
    LosslessConcat {
        label: String,
        install: Arc<FfmpegInstall>,
        sources: Vec<JobSource>,
        /// One entry per output segment; order is export order.
        segments: Vec<LosslessCut>,
        output: PathBuf,
        total: Time,
    },
    /// Re-encode the timeline window.
    Precise {
        label: String,
        install: Arc<FfmpegInstall>,
        sources: Vec<JobSource>,
        output: PathBuf,
        plan: PrecisePlan,
        /// Set when keyframe-aligned copying can replace most of the encode.
        smart: Option<SmartCutPlan>,
    },
}

impl ExportJob {
    pub fn output(&self) -> &Path {
        match self {
            Self::LosslessSingle { output, .. } => output,
            Self::LosslessConcat { output, .. } => output,
            Self::Precise { output, .. } => output,
        }
    }

    fn label(&self) -> &str {
        match self {
            Self::LosslessSingle { label, .. } => label,
            Self::LosslessConcat { label, .. } => label,
            Self::Precise { label, .. } => label,
        }
    }
}

/// Messages the worker posts back.
#[derive(Debug)]
pub enum ExportEvent {
    Stage(&'static str),
    /// Periodic progress. `stage` texts are i18n keys.
    Progress {
        done: Time,
        total: Time,
        percent: f32,
        speed: Option<u32>,
    },
    Succeeded {
        output: PathBuf,
        /// Last lines of FFmpeg's stderr, for the "details" disclosure.
        log_tail: String,
    },
    Failed {
        detail: String,
        log_tail: String,
    },
    Cancelled,
}

#[derive(Default)]
struct ExportControl {
    stopped: AtomicBool,
    #[cfg(windows)]
    job: std::sync::OnceLock<std::os::windows::io::OwnedHandle>,
}

impl ExportControl {
    fn cancelled(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        if let Some(job) = self.job.get() {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: the shared control owns the job throughout this call.
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(job.as_raw_handle(), 1)
            };
        }
    }

    // Only the export thread spawns processes. All waves, audio and remuxes
    // share one non-inheritable job so a crash closes its last handle.
    #[cfg(windows)]
    fn job(&self) -> std::io::Result<&std::os::windows::io::OwnedHandle> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::*;
        if let Some(job) = self.job.get() {
            return Ok(job);
        }
        // SAFETY: null selects default security and an unnamed job. Transfer
        // the only handle to OwnedHandle before any fallible configuration.
        let job = unsafe {
            let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if raw.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let job = OwnedHandle::from_raw_handle(raw);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            job
        };
        Ok(self.job.get_or_init(|| job))
    }

    fn spawn(&self, command: &mut Command) -> std::io::Result<Child> {
        if self.cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        #[cfg(windows)]
        let job = self.job()?;
        let mut child = command.spawn()?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
            // SAFETY: both handles are live and borrowed for the call.
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
            {
                let err = std::io::Error::last_os_error();
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        }
        // Cancellation can race with spawn or job assignment.
        if self.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        Ok(child)
    }
}

/// Handle to the running export.
pub struct ExportWorker {
    thread: Option<std::thread::JoinHandle<()>>,
    cancel: Arc<ExportControl>,
    events: Receiver<ExportEvent>,
    started_at: std::time::Instant,
    separate_cover_pass: bool,
    writing_cover: bool,
}

impl Drop for ExportWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl ExportWorker {
    /// Starts a job. Returns immediately; poll `drain` for progress.
    pub fn start(
        job: ExportJob,
        cover: Option<Attachment>,
        chapters: Vec<ExportChapter>,
        ctx: egui::Context,
    ) -> Self {
        let cancel = Arc::new(ExportControl::default());
        let separate_cover_pass = cover.is_some()
            && !matches!(
                &job,
                ExportJob::LosslessSingle {
                    whole_mp4: true,
                    ..
                }
            );
        let cancel_flag = cancel.clone();
        let (tx, events) = mpsc::channel();

        let thread = std::thread::Builder::new()
            .name("clipforge-export".to_owned())
            .spawn(move || run_job(job, cover, chapters, cancel_flag, tx, ctx))
            .expect("spawning the export worker");

        Self {
            thread: Some(thread),
            cancel,
            events,
            started_at: std::time::Instant::now(),
            separate_cover_pass,
            writing_cover: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_channel() -> (Self, Sender<ExportEvent>) {
        let (tx, events) = mpsc::channel();
        (
            Self {
                thread: None,
                cancel: Arc::default(),
                events,
                started_at: std::time::Instant::now(),
                separate_cover_pass: false,
                writing_cover: false,
            },
            tx,
        )
    }

    /// Wall-clock time elapsed since the export started.
    pub fn elapsed(&self) -> std::time::Duration {
        self.started_at.elapsed()
    }

    /// Asks the child process to stop.
    pub fn cancel(&mut self) {
        self.cancel.stop();
        if let Some(thread) = &self.thread {
            thread.thread().unpark();
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.cancel.stop();
            thread.thread().unpark();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !thread.is_finished() {
                if std::time::Instant::now() >= deadline {
                    log::warn!("Timed out waiting for export cleanup");
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = thread.join();
        }
    }

    pub fn is_cancelling(&self) -> bool {
        self.cancel.cancelled()
    }

    /// Drains events, keeping the newest progress update.
    pub fn drain(&mut self) -> ExportDrained {
        let mut stage = None;
        let mut newest_progress = None;
        let mut outcome = None;

        loop {
            match self.events.try_recv() {
                Ok(ExportEvent::Progress {
                    done,
                    total,
                    percent,
                    speed,
                }) => {
                    let percent = if !self.separate_cover_pass {
                        percent
                    } else if self.writing_cover {
                        90.0 + percent * 0.1
                    } else {
                        percent * 0.9
                    };
                    newest_progress = Some((done, total, percent, speed));
                }
                Ok(ExportEvent::Stage(key)) => {
                    self.writing_cover = key == "stage.cover";
                    stage = Some(key);
                }
                Ok(other) => outcome = Some(other),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        ExportDrained {
            stage,
            progress: newest_progress,
            outcome,
        }
    }
}

pub struct ExportDrained {
    pub stage: Option<&'static str>,
    pub progress: Option<(Time, Time, f32, Option<u32>)>,
    pub outcome: Option<ExportEvent>,
}

fn run_job(
    job: ExportJob,
    cover: Option<Attachment>,
    chapters: Vec<ExportChapter>,
    cancel: Arc<ExportControl>,
    events: Sender<ExportEvent>,
    ctx: egui::Context,
) {
    let output = job.output().to_path_buf();
    let temp = temp_path(&output);

    // Make sure the parent directory exists before ffmpeg fails on us.
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                fail(
                    &events,
                    &ctx,
                    format!("cannot create {}: {err}", parent.display()),
                    String::new(),
                );
                return;
            }
        }
    }

    let (_chapters_dir, chapters_meta) = if !chapters.is_empty() {
        match tempfile::Builder::new().prefix("cf-chapters-").tempdir() {
            Ok(dir) => match write_ffmetadata_file(dir.path(), &chapters) {
                Ok(path) => (Some(dir), Some(path)),
                Err(err) => {
                    fail(
                        &events,
                        &ctx,
                        format!("cannot write chapter metadata: {err}"),
                        String::new(),
                    );
                    return;
                }
            },
            Err(err) => {
                fail(
                    &events,
                    &ctx,
                    format!("cannot create chapter temp dir: {err}"),
                    String::new(),
                );
                return;
            }
        }
    } else {
        (None, None)
    };
    let chapters_ref = chapters_meta.as_deref();

    log::info!("export start: {} => {}", job.label(), output.display());

    let engine = match &job {
        ExportJob::LosslessSingle { install, .. }
        | ExportJob::LosslessConcat { install, .. }
        | ExportJob::Precise { install, .. } => install.clone(),
    };
    let duration = match &job {
        ExportJob::LosslessSingle { plan, .. } => plan.real_duration,
        ExportJob::LosslessConcat { total, .. } => *total,
        ExportJob::Precise { plan, .. } => plan.duration,
    };
    let mut cover = cover;
    let stage = match &job {
        ExportJob::LosslessSingle {
            whole_mp4: true, ..
        } if cover.is_some() => "stage.cover",
        ExportJob::Precise { smart: Some(_), .. } => "stage.smart",
        ExportJob::Precise { .. } => "stage.encode",
        _ => "stage.copy",
    };
    let _ = events.send(ExportEvent::Stage(stage));
    ctx.request_repaint();
    let result = match job {
        ExportJob::LosslessSingle {
            source,
            whole_mp4: true,
            plan,
            ..
        } => {
            // A cover-only edit must not seek, truncate, or transcode the original streams.
            let attachment = cover.take();
            let cmd = cover_command(
                &engine,
                &source,
                attachment.as_ref(),
                Some(chapters_ref),
                &temp,
            );
            run_ffmpeg_with_offset(cmd, plan.real_duration, Time::ZERO, &cancel, &events, &ctx)
        }
        ExportJob::LosslessSingle {
            install,
            source,
            plan,
            has_audio,
            ..
        } => run_lossless_single(
            &install,
            &source,
            &temp,
            &output,
            &plan,
            has_audio,
            chapters_ref,
            &cancel,
            &events,
            &ctx,
        ),
        ExportJob::LosslessConcat {
            install,
            sources,
            segments,
            total,
            ..
        } => run_lossless_concat(
            &install,
            &sources,
            &segments,
            total,
            &temp,
            &output,
            chapters_ref,
            &cancel,
            &events,
            &ctx,
        ),
        ExportJob::Precise {
            install,
            sources,
            plan,
            smart,
            ..
        } => run_precise(
            &install,
            &sources,
            &plan,
            smart.as_ref(),
            &temp,
            &output,
            chapters_ref,
            &cancel,
            &events,
            &ctx,
        ),
    };

    // Keep both temporary files on the destination volume. Only publish a complete MP4.
    let mut final_path = temp.clone();
    let mut staging = None;
    let mut result = result;
    if let (JobResult::Succeeded { .. }, Some(attachment)) = (&result, cover) {
        match tempfile::Builder::new()
            .prefix(".cf-cover-")
            .tempdir_in(output.parent().unwrap_or(Path::new(".")))
        {
            Ok(dir) => {
                let _ = events.send(ExportEvent::Stage("stage.cover"));
                ctx.request_repaint();
                final_path = dir.path().join("out.mp4");
                staging = Some(dir);
                let cmd = cover_command(&engine, &temp, Some(&attachment), None, &final_path);
                result = run_ffmpeg_span(cmd, duration, (0.0, 100.0), &cancel, &events, &ctx);
                cleanup_temp(&temp);
            }
            Err(e) => {
                result = JobResult::Failed {
                    detail: e.to_string(),
                    log_tail: String::new(),
                }
            }
        }
    }
    if cancel.cancelled() {
        result = JobResult::Cancelled;
    }
    match result {
        JobResult::Succeeded { log_tail } => match finalize_output(&final_path, &output) {
            Ok(()) => {
                let _ = events.send(ExportEvent::Succeeded { output, log_tail });
            }
            Err(err) => {
                cleanup_temp(&temp);
                let _ = events.send(ExportEvent::Failed {
                    detail: err.detail(),
                    log_tail,
                });
            }
        },
        JobResult::Cancelled => {
            cleanup_temp(&temp);
            let _ = events.send(ExportEvent::Cancelled);
        }
        JobResult::Failed { detail, log_tail } => {
            cleanup_temp(&temp);
            let _ = events.send(ExportEvent::Failed { detail, log_tail });
        }
    }

    drop(staging);
    ctx.request_repaint();
}

fn cover_command(
    install: &FfmpegInstall,
    video: &Path,
    cover: Option<&Attachment>,
    chapters_override: Option<Option<&Path>>,
    output: &Path,
) -> Command {
    let mut cmd = hidden_command(&install.ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"]).arg(video);
    let mut next_input = 1usize;
    let map = match cover {
        Some(Attachment::Custom(dir)) => {
            cmd.arg("-i").arg(dir.path().join("cover.jpg"));
            let idx = next_input;
            next_input += 1;
            Some(format!("{idx}:0"))
        }
        Some(Attachment::Original(path, index)) => {
            if path == video {
                Some(format!("0:{index}"))
            } else {
                cmd.arg("-i").arg(path);
                let idx = next_input;
                next_input += 1;
                Some(format!("{idx}:{index}"))
            }
        }
        None => None,
    };
    let chapters_arg = match chapters_override {
        Some(Some(meta)) => {
            cmd.args(["-f", "ffmetadata", "-i"]).arg(meta);
            let idx = next_input;
            next_input += 1;
            idx.to_string()
        }
        Some(None) => "-1".to_owned(),
        None => "0".to_owned(),
    };
    let _ = next_input;
    cmd.args(["-map", "0:V:0", "-map", "0:a?", "-map", "0:s?"]);
    if chapters_override.is_none() {
        cmd.args(["-map", "0:d?"]);
    }
    if let Some(spec) = map {
        cmd.args(["-map", &spec, "-disposition:v:1", "attached_pic"]);
    }
    cmd.args([
        "-progress",
        "pipe:1",
        "-nostats",
        "-movflags",
        "+faststart",
        "-map_metadata",
        "0",
        "-map_chapters",
        &chapters_arg,
        "-c",
        "copy",
        "-f",
        "mp4",
    ])
    .arg(output)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    cmd
}

enum JobResult {
    Succeeded { log_tail: String },
    Failed { detail: String, log_tail: String },
    Cancelled,
}

fn fail(events: &Sender<ExportEvent>, ctx: &egui::Context, detail: String, log_tail: String) {
    let _ = events.send(ExportEvent::Failed { detail, log_tail });
    ctx.request_repaint();
}

#[allow(clippy::too_many_arguments)]
fn run_lossless_single(
    install: &FfmpegInstall,
    source: &Path,
    temp: &Path,
    output: &Path,
    plan: &LosslessPlan,
    has_audio: bool,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let command = build_lossless_command_with_chapters(
        install,
        source,
        temp,
        plan,
        has_audio,
        output,
        chapters_meta,
    );
    run_ffmpeg_with_offset(command, plan.real_duration, Time::ZERO, cancel, events, ctx)
}

#[allow(clippy::too_many_arguments)]
fn run_lossless_concat(
    install: &FfmpegInstall,
    sources: &[JobSource],
    segments: &[LosslessCut],
    total: Time,
    temp: &Path,
    output: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let paths: HashMap<cf_core::SourceId, &Path> = sources
        .iter()
        .map(|source| (source.id, source.path.as_path()))
        .collect();
    let audio: HashMap<cf_core::SourceId, bool> = sources
        .iter()
        .map(|source| (source.id, source.has_audio))
        .collect();

    // Intermediates live next to the output so they land on the same volume.
    let work_dir = temp.with_extension("segments");
    if let Err(err) = std::fs::create_dir_all(&work_dir) {
        return JobResult::Failed {
            detail: format!("cannot create {}: {err}", work_dir.display()),
            log_tail: String::new(),
        };
    }

    let mut list = String::new();
    let mut log = String::new();
    let mut completed = Time::ZERO;

    let format = match container_for(output) {
        Some("mp4" | "mov") => "mp4",
        Some("matroska") => "matroska",
        Some("webm") => "webm",
        _ => "mpegts",
    };
    for (index, segment) in segments.iter().enumerate() {
        if cancel.cancelled() {
            let _ = std::fs::remove_dir_all(&work_dir);
            return JobResult::Cancelled;
        }

        let Some(path) = paths.get(&segment.requested.source_id) else {
            let _ = std::fs::remove_dir_all(&work_dir);
            return JobResult::Failed {
                detail: format!("segment {index} refers to an unknown source"),
                log_tail: log,
            };
        };
        let has_audio = audio
            .get(&segment.requested.source_id)
            .copied()
            .unwrap_or(false);

        let segment_path = work_dir.join(format!("seg{index:03}.{format}"));
        let mut cmd = hidden_command(&install.ffmpeg);
        cmd.args(["-hide_banner", "-nostdin", "-y", "-ss"])
            .arg(format!("{:.6}", segment.start.as_secs_f64()))
            .arg("-i")
            .arg(path);
        segment.limit_command(&mut cmd);
        // Input seeking may include audio from the video decoder's preroll.
        // Do not let those packets move the concat origin ahead of the video.
        if has_audio {
            cmd.args(["-bsf:a", "noise=drop='lt(pts,0)'"]);
        }
        cmd.args(["-map", "0:v:0", "-map_chapters", "-1"]);

        if has_audio {
            cmd.args(["-map", "0:a:0?"]);
        }

        cmd.args([
            "-c",
            "copy",
            "-f",
            format,
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(&segment_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        match run_ffmpeg_with_offset(cmd, total, completed, cancel, events, ctx) {
            JobResult::Succeeded { log_tail } => {
                log.push_str(&log_tail);
                completed = completed.saturating_add(segment.duration());
                // AAC packet rounding must not set the next video origin.
                list.push_str(&format!(
                    "file '{}'\nduration {:.6}\n",
                    concat_escape(&segment_path),
                    segment.duration().as_secs_f64()
                ));
            }
            other => {
                let _ = std::fs::remove_dir_all(&work_dir);
                return other;
            }
        }
    }

    if list.is_empty() {
        let _ = std::fs::remove_dir_all(&work_dir);
        return JobResult::Failed {
            detail: "no segments were produced".to_owned(),
            log_tail: log,
        };
    }

    let list_path = work_dir.join("concat.txt");
    if let Err(err) = std::fs::write(&list_path, list) {
        let _ = std::fs::remove_dir_all(&work_dir);
        return JobResult::Failed {
            detail: format!("cannot write the concat list: {err}"),
            log_tail: log,
        };
    }

    let _ = events.send(ExportEvent::Stage("stage.join"));
    // Final join: one more stream copy over the intermediates.
    let mut cmd = hidden_command(&install.ffmpeg);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-y",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ])
    .arg(&list_path);
    if let Some(meta) = chapters_meta {
        cmd.args(["-f", "ffmetadata", "-i"]).arg(meta);
        cmd.args(["-map", "0:v:0", "-map", "0:a?", "-map_chapters", "1"]);
    } else {
        cmd.args(["-map_chapters", "-1"]);
    }
    cmd.args(["-c", "copy", "-progress", "pipe:1", "-nostats"]);

    if let Some(container) = container_for(output) {
        cmd.args(["-f", container]);
    }

    cmd.arg(temp)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let result = run_ffmpeg_with_offset(cmd, total, completed, cancel, events, ctx);
    let _ = std::fs::remove_dir_all(&work_dir);

    match result {
        JobResult::Succeeded { log_tail } => JobResult::Succeeded {
            log_tail: format!("{log}\n{log_tail}"),
        },
        other => other,
    }
}

/// Escapes a path for FFmpeg's concat list format.
///
/// The list is single-quoted and has no escape sequences, so an embedded quote
/// is written as `'\''`. Backslashes must become forward slashes or FFmpeg
/// treats them as escapes.
fn concat_escape(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace('\'', "'\\''")
}

#[allow(clippy::too_many_arguments)]
fn run_precise(
    install: &FfmpegInstall,
    sources: &[JobSource],
    plan: &PrecisePlan,
    smart: Option<&SmartCutPlan>,
    temp: &Path,
    output: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let container = container_for(output).unwrap_or("mp4");
    // Smart cut is the biggest win: most of the timeline is stream-copied.
    if let Some(smart) = smart {
        log::info!(
            "precise export: smart cut, {} copied of {} ({} pieces)",
            smart.copied,
            plan.duration,
            smart.pieces.len()
        );
        return run_precise_smart(
            install,
            sources,
            plan,
            smart,
            container,
            temp,
            chapters_meta,
            cancel,
            events,
            ctx,
        );
    }
    let chunks = precise_chunk_count(plan, container);
    log::info!("precise export: {} chunk(s) for {}", chunks, plan.duration);
    if chunks > 1 {
        return run_precise_chunked(
            install,
            sources,
            plan,
            chunks,
            container,
            temp,
            chapters_meta,
            cancel,
            events,
            ctx,
        );
    }

    let paths: HashMap<cf_core::SourceId, &Path> = sources
        .iter()
        .map(|source| (source.id, source.path.as_path()))
        .collect();

    // Input order must match the filter graph, which numbers inputs by
    // position among the *real* segments (gaps have no input).
    let mut inputs = Vec::new();
    let mut any_audio = false;
    for segment in plan.segments() {
        let Some(path) = paths.get(&segment.source_id) else {
            return JobResult::Failed {
                detail: "a segment refers to an unknown source".to_owned(),
                log_tail: String::new(),
            };
        };
        inputs.push(path.to_path_buf());
        any_audio |= sources
            .iter()
            .find(|s| s.id == segment.source_id)
            .map(|s| s.has_audio)
            .unwrap_or(false);
    }

    let cmd = match build_precise_command_with_chapters(
        install,
        plan,
        &inputs,
        temp,
        output,
        any_audio,
        chapters_meta,
    ) {
        Ok(cmd) => cmd,
        Err(blocker) => {
            return JobResult::Failed {
                detail: format!("{blocker:?}"),
                log_tail: String::new(),
            }
        }
    };

    run_ffmpeg_with_offset(cmd, plan.duration, Time::ZERO, cancel, events, ctx)
}

/// Shortest export worth splitting into chunks.
const CHUNK_MIN_DURATION: Time = Time(60_000_000);

/// How many parallel chunks a precise export should use.
///
/// A single x264 process leaves roughly half of a many-core CPU idle (frame
/// threading saturates on dependencies), so long exports are split into
/// independent chunks that encode concurrently. Short exports keep one process
/// because process startup and extra keyframes would outweigh the gain.
fn precise_chunk_count(plan: &PrecisePlan, container: &str) -> usize {
    let logical = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    chunk_count_for(logical, plan.duration, plan.settings.codec, container)
}

fn chunk_count_for(
    logical_cores: usize,
    duration: Time,
    codec: VideoCodecChoice,
    container: &str,
) -> usize {
    if duration < CHUNK_MIN_DURATION {
        return 1;
    }
    // MPEG-TS intermediates cannot hold VP9, and webm is not a TS target.
    if matches!(codec, VideoCodecChoice::Vp9) || !matches!(container, "mp4" | "mov" | "matroska") {
        return 1;
    }
    if logical_cores < 8 {
        return 1;
    }
    (logical_cores / 8).clamp(2, 4)
}

/// Encodes a precise export as parallel video chunks plus one continuous audio
/// pass, then joins them with stream copy.
///
/// Splitting audio off is deliberate: AAC chunks re-encoded independently pick
/// up encoder priming at every join (audible as a tiny gap), so audio is
/// encoded once over the whole timeline while the expensive video work runs in
/// parallel.
#[allow(clippy::too_many_arguments)]
fn run_precise_chunked(
    install: &FfmpegInstall,
    sources: &[JobSource],
    plan: &PrecisePlan,
    chunks: usize,
    container: &str,
    temp: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let work = temp.with_extension("chunks");
    if let Err(err) = std::fs::create_dir_all(&work) {
        return JobResult::Failed {
            detail: format!("cannot create {}: {err}", work.display()),
            log_tail: String::new(),
        };
    }

    let result = run_precise_chunked_inner(
        install,
        sources,
        plan,
        chunks,
        container,
        &work,
        temp,
        chapters_meta,
        cancel,
        events,
        ctx,
    );
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// One video piece to encode or copy before the final join.
struct VideoPiece {
    command: Command,
    path: PathBuf,
    duration: Time,
}

#[allow(clippy::too_many_arguments)]
fn run_precise_chunked_inner(
    install: &FfmpegInstall,
    sources: &[JobSource],
    plan: &PrecisePlan,
    chunks: usize,
    container: &str,
    work: &Path,
    temp: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let paths: HashMap<cf_core::SourceId, &Path> = sources
        .iter()
        .map(|source| (source.id, source.path.as_path()))
        .collect();
    let any_audio = !plan.sources_with_audio.is_empty();

    let window_start = plan.start();
    let mut pieces = Vec::new();

    for index in 0..chunks {
        let from = plan.duration.micros() * index as i64 / chunks as i64;
        let to = plan.duration.micros() * (index + 1) as i64 / chunks as i64;
        if to <= from {
            continue;
        }
        let sub = plan.slice(
            window_start.saturating_add(Time(from)),
            window_start.saturating_add(Time(to)),
        );

        let mut inputs = Vec::with_capacity(sub.segments().len());
        for segment in sub.segments() {
            let Some(path) = paths.get(&segment.source_id) else {
                return JobResult::Failed {
                    detail: "a segment refers to an unknown source".to_owned(),
                    log_tail: String::new(),
                };
            };
            inputs.push(path.to_path_buf());
        }

        let chunk_path = work.join(format!("v{index:03}.ts"));
        match build_precise_command_for(
            install,
            &sub,
            &inputs,
            &chunk_path,
            "mpegts",
            any_audio,
            GraphStreams::VideoOnly,
        ) {
            Ok(command) => pieces.push(VideoPiece {
                command,
                path: chunk_path,
                duration: Time(to - from),
            }),
            Err(blocker) => {
                return JobResult::Failed {
                    detail: format!("{blocker:?}"),
                    log_tail: String::new(),
                }
            }
        }
    }

    if pieces.is_empty() {
        return JobResult::Failed {
            detail: "no chunks were planned".to_owned(),
            log_tail: String::new(),
        };
    }

    run_parallel_batch(
        install,
        sources,
        plan,
        pieces,
        container,
        work,
        temp,
        chapters_meta,
        cancel,
        events,
        ctx,
    )
}

/// Stream-copy fast path: copies keyframe-aligned spans and only re-encodes the
/// short pieces around each cut point.
#[allow(clippy::too_many_arguments)]
fn run_precise_smart(
    install: &FfmpegInstall,
    sources: &[JobSource],
    plan: &PrecisePlan,
    smart: &SmartCutPlan,
    container: &str,
    temp: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let work = temp.with_extension("smart");
    if let Err(err) = std::fs::create_dir_all(&work) {
        return JobResult::Failed {
            detail: format!("cannot create {}: {err}", work.display()),
            log_tail: String::new(),
        };
    }

    let result = run_precise_smart_inner(
        install,
        sources,
        plan,
        smart,
        container,
        &work,
        temp,
        chapters_meta,
        cancel,
        events,
        ctx,
    );
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[allow(clippy::too_many_arguments)]
fn run_precise_smart_inner(
    install: &FfmpegInstall,
    sources: &[JobSource],
    plan: &PrecisePlan,
    smart: &SmartCutPlan,
    container: &str,
    work: &Path,
    temp: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let mut pieces = Vec::with_capacity(smart.pieces.len());

    for (index, piece) in smart.pieces.iter().enumerate() {
        let Some(source_path) = sources
            .iter()
            .find(|source| source.id == piece.source_id)
            .map(|source| source.path.clone())
        else {
            return JobResult::Failed {
                detail: "a smart-cut piece refers to an unknown source".to_owned(),
                log_tail: String::new(),
            };
        };
        let duration = piece.source_out.saturating_sub(piece.source_in);
        if duration <= Time::ZERO {
            continue;
        }
        let piece_path = work.join(format!("p{index:03}.ts"));
        let command = if piece.encode {
            let Some(info) = smart.source(piece.source_id) else {
                return JobResult::Failed {
                    detail: "a smart-cut piece has no source parameters".to_owned(),
                    log_tail: String::new(),
                };
            };
            let settings = PreciseSettings {
                codec: info.codec,
                crf: plan.settings.crf,
                frame_rate: Some(info.frame_rate),
                size: Some((info.width, info.height)),
                audio_bitrate_kbps: plan.settings.audio_bitrate_kbps,
                fill_gaps: true,
                speed: plan.settings.speed,
            };
            let sub_plan = PrecisePlan {
                pieces: vec![TimelinePiece::Clip(Segment {
                    source_id: piece.source_id,
                    source_in: piece.source_in,
                    source_out: piece.source_out,
                    timeline_start: Time::ZERO,
                    timeline_end: duration,
                })],
                sources_with_audio: Vec::new(),
                duration,
                width: info.width,
                height: info.height,
                frame_rate: info.frame_rate,
                settings,
                blocker: None,
            };
            match build_precise_command_for(
                install,
                &sub_plan,
                &[source_path],
                &piece_path,
                "mpegts",
                false,
                GraphStreams::VideoOnly,
            ) {
                Ok(command) => command,
                Err(blocker) => {
                    return JobResult::Failed {
                        detail: format!("{blocker:?}"),
                        log_tail: String::new(),
                    }
                }
            }
        } else {
            // Frame-exact: a packet count keeps the piece's span identical to
            // what the plan promised. `-t` rounds to the container and made
            // every join lose or repeat a few frames.
            let frames = match smart.source(piece.source_id) {
                Some(info) => info.frame_rate.frame_at(duration),
                None => 0,
            };
            build_copy_piece_command(install, &source_path, piece.source_in, frames, &piece_path)
        };

        pieces.push(VideoPiece {
            command,
            path: piece_path,
            duration,
        });
    }

    if pieces.is_empty() {
        return JobResult::Failed {
            detail: "no smart-cut pieces were planned".to_owned(),
            log_tail: String::new(),
        };
    }

    run_parallel_batch(
        install,
        sources,
        plan,
        pieces,
        container,
        work,
        temp,
        chapters_meta,
        cancel,
        events,
        ctx,
    )
}

/// Stream-copy command for one smart-cut span.
///
/// Cuts by packet count rather than by `-t`: a duration is rounded by the
/// container, and the concat join then lays the next piece down at the
/// declared length, leaving a hole or a repeat whenever the two disagree.
fn build_copy_piece_command(
    install: &FfmpegInstall,
    source: &Path,
    from: Time,
    frames: i64,
    out: &Path,
) -> Command {
    let mut cmd = hidden_command(&install.ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-ss"])
        .arg(format!("{:.6}", from.as_secs_f64()))
        .arg("-i")
        .arg(source)
        .args(["-frames:v"])
        .arg(frames.to_string())
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-c",
            "copy",
            "-avoid_negative_ts",
            "make_zero",
        ])
        .args(["-progress", "pipe:1", "-nostats", "-f", "mpegts"])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// Runs video pieces in bounded waves, encodes audio once in parallel, then
/// joins every piece with stream copy and muxes the audio.
#[allow(clippy::too_many_arguments)]
fn run_parallel_batch(
    install: &FfmpegInstall,
    sources: &[JobSource],
    plan: &PrecisePlan,
    pieces: Vec<VideoPiece>,
    container: &str,
    work: &Path,
    temp: &Path,
    chapters_meta: Option<&Path>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let paths: HashMap<cf_core::SourceId, &Path> = sources
        .iter()
        .map(|source| (source.id, source.path.as_path()))
        .collect();
    let any_audio = !plan.sources_with_audio.is_empty();

    // --- one continuous audio pass ---------------------------------------
    let audio_path = work.join("audio.m4a");
    let audio_command = {
        let mut inputs = Vec::new();
        for segment in plan.segments() {
            let Some(path) = paths.get(&segment.source_id) else {
                return JobResult::Failed {
                    detail: "a segment refers to an unknown source".to_owned(),
                    log_tail: String::new(),
                };
            };
            inputs.push(path.to_path_buf());
        }
        match build_precise_command_for(
            install,
            plan,
            &inputs,
            &audio_path,
            "ipod",
            any_audio,
            GraphStreams::AudioOnly,
        ) {
            Ok(command) => Some(command),
            Err(blocker) => {
                return JobResult::Failed {
                    detail: format!("{blocker:?}"),
                    log_tail: String::new(),
                }
            }
        }
    };

    // --- video pieces, in bounded waves ----------------------------------
    let logical = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    let max_concurrent = (logical / 4).clamp(2, 8);

    let piece_paths: Vec<PathBuf> = pieces.iter().map(|piece| piece.path.clone()).collect();
    let mut all_log = String::new();
    let mut base = Time::ZERO;

    // Audio runs alongside every wave; it is cheap compared with video, but its
    // progress is still counted so the bar does not stall while it finishes.
    let audio_cell = Arc::new(Mutex::new(Time::ZERO));
    let mut audio_child = match audio_command {
        Some(command) => match spawn_batch(cancel, command, Some(audio_cell.clone()), false) {
            Ok(child) => Some(child),
            Err(err) => {
                return JobResult::Failed {
                    detail: format!("cannot start ffmpeg: {err}"),
                    log_tail: String::new(),
                }
            }
        },
        None => None,
    };

    let mut remaining = pieces;
    while !remaining.is_empty() {
        let take = max_concurrent.min(remaining.len());
        let wave: Vec<VideoPiece> = remaining.drain(..take).collect();

        let mut children = Vec::new();
        let wave_duration = wave
            .iter()
            .fold(Time::ZERO, |acc, piece| acc.saturating_add(piece.duration));
        for piece in wave {
            match spawn_batch(
                cancel,
                piece.command,
                Some(Arc::new(Mutex::new(Time::ZERO))),
                true,
            ) {
                Ok(child) => children.push(child),
                Err(err) => {
                    kill_batch(children.iter_mut());
                    kill_batch(audio_child.iter_mut());
                    return JobResult::Failed {
                        detail: format!("cannot start ffmpeg: {err}"),
                        log_tail: all_log,
                    };
                }
            }
        }

        match wait_batch(
            &mut children,
            plan.duration,
            base,
            audio_child.is_some().then_some(&audio_cell),
            cancel,
            events,
            ctx,
        ) {
            BatchOutcome::Cancelled => {
                kill_batch(audio_child.iter_mut());
                return JobResult::Cancelled;
            }
            BatchOutcome::Failed { detail, log } => {
                kill_batch(audio_child.iter_mut());
                return JobResult::Failed {
                    detail,
                    log_tail: all_log + &log,
                };
            }
            BatchOutcome::Finished { log } => {
                all_log.push_str(&log);
                base = base.saturating_add(wave_duration);
            }
        }
    }

    if let Some(audio) = audio_child.take() {
        let mut single = vec![audio];
        match wait_batch(
            &mut single,
            plan.duration,
            plan.duration,
            Some(&audio_cell),
            cancel,
            events,
            ctx,
        ) {
            BatchOutcome::Cancelled => return JobResult::Cancelled,
            BatchOutcome::Failed { detail, log } => {
                return JobResult::Failed {
                    detail,
                    log_tail: all_log + &log,
                }
            }
            BatchOutcome::Finished { log } => all_log.push_str(&log),
        }
    }

    // --- join video pieces and mux the audio ------------------------------
    let list_path = work.join("concat.txt");
    let mut list = String::new();
    for path in &piece_paths {
        list.push_str(&format!("file '{}'\n", concat_escape(path)));
    }
    if let Err(err) = std::fs::write(&list_path, list) {
        return JobResult::Failed {
            detail: format!("cannot write the concat list: {err}"),
            log_tail: all_log,
        };
    }

    let audio_ready = std::fs::metadata(&audio_path)
        .map(|meta| meta.len() > 0)
        .unwrap_or(false);

    let _ = events.send(ExportEvent::Stage("stage.join"));
    let _ = events.send(ExportEvent::Progress {
        done: plan.duration,
        total: plan.duration,
        percent: 95.0,
        speed: None,
    });
    ctx.request_repaint();

    let mut cmd = hidden_command(&install.ffmpeg);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-y",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ])
    .arg(&list_path);
    let mut next_input = 1usize;
    if audio_ready {
        cmd.arg("-i").arg(&audio_path);
        next_input += 1;
    }
    let chapters_input = chapters_meta.map(|meta| {
        cmd.args(["-f", "ffmetadata", "-i"]).arg(meta);
        let idx = next_input;
        next_input += 1;
        idx
    });
    let _ = next_input;
    if audio_ready {
        cmd.args(["-map", "0:v:0", "-map", "1:a:0"]);
    } else {
        cmd.args(["-map", "0:v:0"]);
    }
    if let Some(idx) = chapters_input {
        cmd.args(["-map_chapters", &idx.to_string()]);
    } else {
        cmd.args(["-map_chapters", "-1"]);
    }
    cmd.args(["-c", "copy", "-avoid_negative_ts", "make_zero"]);
    cmd.args(["-progress", "pipe:1", "-nostats"]);
    cmd.args(["-f", container]);
    cmd.arg(temp)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // The join is a stream copy: it rewrites the whole file, so track it on the
    // bar (95–100 %) instead of leaving the user at 99 until it finishes.
    match run_ffmpeg_span(cmd, plan.duration, (95.0, 100.0), cancel, events, ctx) {
        JobResult::Succeeded { log_tail } => {
            all_log.push_str(&log_tail);
            JobResult::Succeeded { log_tail: all_log }
        }
        other => other,
    }
}

/// One child in a parallel batch.
struct BatchChild {
    child: Child,
    /// Video pieces report their own encoded duration here.
    done: Option<Arc<Mutex<Time>>>,
    /// Whether `done` contributes to the video fraction. The audio pass has a
    /// cell of its own but must not be summed into video duration.
    counts_as_video: bool,
    stderr: Option<std::thread::JoinHandle<String>>,
    progress: Option<std::thread::JoinHandle<()>>,
    status: Option<std::process::ExitStatus>,
}

enum BatchOutcome {
    Finished { log: String },
    Failed { detail: String, log: String },
    Cancelled,
}

fn spawn_batch(
    cancel: &ExportControl,
    mut command: Command,
    done: Option<Arc<Mutex<Time>>>,
    counts_as_video: bool,
) -> std::io::Result<BatchChild> {
    let mut child = cancel.spawn(&mut command)?;
    let stderr = drain_stderr(&mut child);
    let progress = child.stdout.take().map(|stdout| {
        let cell = done
            .clone()
            .unwrap_or_else(|| Arc::new(Mutex::new(Time::ZERO)));
        progress_into(stdout, cell)
    });
    Ok(BatchChild {
        child,
        done,
        counts_as_video,
        stderr,
        progress,
        status: None,
    })
}

/// Reads `-progress pipe:1` from a child into a shared duration cell.
fn progress_into(
    stdout: std::process::ChildStdout,
    cell: Arc<Mutex<Time>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut parser = ProgressParser::new();
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Some(update) = parser.push(&buf[..n]) {
                        if let Some(out_time) = update.out_time {
                            if let Ok(mut cell) = cell.lock() {
                                *cell = out_time;
                            }
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })
}

/// Kills children that are still running (used when an unrelated piece fails).
fn kill_batch<'a, I: IntoIterator<Item = &'a mut BatchChild>>(children: I) {
    for child in children {
        let _ = child.child.kill();
        let _ = child.child.wait();
        if let Some(handle) = child.progress.take() {
            let _ = handle.join();
        }
        if let Some(handle) = child.stderr.take() {
            let _ = handle.join();
        }
    }
}

/// Waits for a parallel batch, reporting aggregate progress and handling
/// cancellation.
///
/// `base` is the progress already reported by earlier waves, so a multi-wave
/// job advances monotonically. Video fills 0–85 %, the concurrent audio pass
/// 85–95 %, and the final join 95–100 %; without audio, video fills 0–95 %.
fn wait_batch(
    children: &mut [BatchChild],
    total: Time,
    base: Time,
    audio: Option<&Arc<Mutex<Time>>>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> BatchOutcome {
    let mut reported = 0.0f32;

    loop {
        if cancel.cancelled() {
            for child in children.iter_mut() {
                let _ = child.child.kill();
                let _ = child.child.wait();
            }
            break;
        }

        let mut all_done = true;
        for child in children.iter_mut() {
            if child.status.is_none() {
                match child.child.try_wait() {
                    Ok(Some(status)) => child.status = Some(status),
                    Ok(None) | Err(_) => all_done = false,
                }
            }
        }

        let done = children
            .iter()
            .filter(|child| child.counts_as_video)
            .filter_map(|child| child.done.as_ref())
            .map(|cell| cell.lock().map(|value| *value).unwrap_or(Time::ZERO))
            .fold(base, |acc, value| acc.saturating_add(value))
            .min(total);

        let video_fraction = percent(done, total) / 100.0;
        let (video_cap, audio_share) = if audio.is_some() {
            (85.0, 10.0)
        } else {
            (95.0, 0.0)
        };
        let audio_fraction = audio
            .and_then(|cell| cell.lock().ok().map(|value| *value))
            .map(|value| percent(value, total) / 100.0)
            .unwrap_or(1.0);
        let percent_done = video_cap * video_fraction + audio_share * audio_fraction;

        if percent_done > reported + 0.05 {
            reported = percent_done;
            let _ = events.send(ExportEvent::Progress {
                done,
                total,
                percent: percent_done.min(95.0),
                speed: None,
            });
            ctx.request_repaint();
        }

        if all_done {
            break;
        }
        std::thread::park_timeout(std::time::Duration::from_millis(80));
    }

    let mut log = String::new();
    for child in children.iter_mut() {
        if let Some(handle) = child.progress.take() {
            let _ = handle.join();
        }
        if let Some(handle) = child.stderr.take() {
            if let Ok(stderr) = handle.join() {
                log.push_str(&stderr_summary(&stderr, 10));
                log.push('\n');
            }
        }
    }

    if cancel.cancelled() {
        return BatchOutcome::Cancelled;
    }

    if let Some(failed) = children
        .iter()
        .find(|child| child.status.map(|status| !status.success()).unwrap_or(true))
    {
        let code = failed
            .status
            .and_then(|status| status.code())
            .map(|code| code.to_string())
            .unwrap_or_else(|| "a signal".to_owned());
        return BatchOutcome::Failed {
            detail: format!("ffmpeg exited with {code}"),
            log,
        };
    }

    BatchOutcome::Finished { log }
}

/// Runs a command, reporting progress as `offset + out_time` out of `total`.
///
/// Multi-stage jobs use this so the bar advances across stages instead of
/// restarting at zero.
fn run_ffmpeg_with_offset(
    command: Command,
    total: Time,
    offset: Time,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    run_ffmpeg_mapped(command, total, offset, None, cancel, events, ctx)
}

/// Runs a command whose progress maps onto an explicit percent range.
///
/// Used for the final join of a chunked/smart export: it is a stream copy, so
/// its `out_time` climbs steadily while the whole file is rewritten.
fn run_ffmpeg_span(
    command: Command,
    total: Time,
    span: (f32, f32),
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    run_ffmpeg_mapped(command, total, Time::ZERO, Some(span), cancel, events, ctx)
}

#[allow(clippy::too_many_arguments)]
fn run_ffmpeg_mapped(
    mut command: Command,
    total: Time,
    offset: Time,
    percent_span: Option<(f32, f32)>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> JobResult {
    let mut child = match cancel.spawn(&mut command) {
        Ok(child) => child,
        Err(err) => {
            return JobResult::Failed {
                detail: format!("cannot start ffmpeg: {err}"),
                log_tail: String::new(),
            }
        }
    };

    let stderr_handle = drain_stderr(&mut child);
    let progress_handle =
        forward_progress(&mut child, offset, total, percent_span, cancel, events, ctx);

    let status = loop {
        if cancel.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => std::thread::park_timeout(std::time::Duration::from_millis(50)),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return JobResult::Failed {
                    detail: format!("lost track of ffmpeg: {err}"),
                    log_tail: String::new(),
                };
            }
        }
    };

    if let Some(handle) = progress_handle {
        let _ = handle.join();
    }
    let log_full = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let log_tail = stderr_summary(&log_full, 20);

    match status {
        None => JobResult::Cancelled,
        Some(status) if status.success() => JobResult::Succeeded { log_tail },
        Some(status) => JobResult::Failed {
            detail: format!(
                "ffmpeg exited with {}",
                status
                    .code()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "a signal".to_owned())
            ),
            log_tail,
        },
    }
}

/// Drains stderr on its own thread; an unread pipe deadlocks FFmpeg.
fn drain_stderr(child: &mut Child) -> Option<std::thread::JoinHandle<String>> {
    child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut collected = String::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                collected.push_str(&line);
                line.clear();
            }
            collected
        })
    })
}

/// Parses `-progress pipe:1` and posts updates.
fn forward_progress(
    child: &mut Child,
    offset: Time,
    total: Time,
    percent_span: Option<(f32, f32)>,
    cancel: &Arc<ExportControl>,
    events: &Sender<ExportEvent>,
    ctx: &egui::Context,
) -> Option<std::thread::JoinHandle<()>> {
    let stdout = child.stdout.take()?;
    let events = events.clone();
    let ctx = ctx.clone();
    let cancel = cancel.clone();

    Some(std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut parser = ProgressParser::new();
        let mut buf = [0u8; 4096];

        loop {
            if cancel.cancelled() {
                break;
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Some(update) = parser.push(&buf[..n]) {
                        let done = offset.saturating_add(update.out_time.unwrap_or(Time::ZERO));
                        let fraction = percent(done, total) / 100.0;
                        let value = match percent_span {
                            Some((low, high)) => low + (high - low) * fraction,
                            None => fraction * 100.0,
                        };
                        let _ = events.send(ExportEvent::Progress {
                            done,
                            total,
                            percent: value,
                            speed: update.speed,
                        });
                        ctx.request_repaint();
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame_checksums(engine: &FfmpegInstall, file: &Path) -> Vec<String> {
        let result = hidden_command(&engine.ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(file)
            .args([
                "-map",
                "0:v:0",
                "-fps_mode",
                "passthrough",
                "-f",
                "framecrc",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| line.split(',').nth(5).unwrap().trim().to_owned())
            .collect()
    }

    #[test]
    #[ignore = "requires FFmpeg, libx264 and AAC"]
    fn lossless_gop_seams() {
        use cf_core::media::{discover, export::plan_lossless_segments, keyframes, probe};
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(discover(None).unwrap().0);
        let step = 1001.0 / 30000.0;
        for bf in [0, 2] {
            let path = dir.path().join(format!("src-{bf}.mp4"));
            assert!(hidden_command(&engine.ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=320x180:rate=30000/1001:duration=4.004",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=sample_rate=48000:duration=4.004",
                    "-c:v",
                    "libx264",
                    "-g",
                    "30",
                    "-sc_threshold",
                    "0",
                    "-bf",
                    &bf.to_string(),
                    "-c:a",
                    "aac"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success());
            let info = probe::probe(&engine, &path).unwrap();
            assert_eq!(info.video.has_b_frames, bf);
            let mut project = cf_core::Project::empty();
            let id = project.alloc_source_id();
            project.add_source(cf_core::MediaSource::new(
                id,
                info,
                keyframes::probe(&engine, &path).unwrap(),
            ));
            let original = frame_checksums(&engine, &path);
            for (start, n) in [(0., 3), (1.001, 2), (1.001, 1), (3.003, 2)] {
                let output = dir.path().join(format!("out-{bf}-{start}-{n}.mp4"));
                let length = if start == 0. { 0.72 } else { 0.86 };
                let parts = (0..n)
                    .map(|i| Segment {
                        source_id: id,
                        source_in: Time::from_secs(if start == 0. { 0.14 } else { start }),
                        source_out: Time::from_secs(start + 0.86),
                        timeline_start: Time::from_secs(i as f64 * length),
                        timeline_end: Time::from_secs((i + 1) as f64 * length),
                    })
                    .collect::<Vec<_>>();
                let plan = plan_lossless_segments(&project, &parts, &output).unwrap();
                let job = if n == 1 {
                    ExportJob::LosslessSingle {
                        label: "single".into(),
                        install: engine.clone(),
                        source: path.clone(),
                        whole_mp4: false,
                        output: output.clone(),
                        plan,
                        has_audio: true,
                    }
                } else {
                    ExportJob::LosslessConcat {
                        label: "concat".into(),
                        install: engine.clone(),
                        sources: vec![JobSource {
                            id,
                            path: path.clone(),
                            has_audio: true,
                        }],
                        segments: plan.cuts,
                        output: output.clone(),
                        total: plan.real_duration,
                    }
                };
                let (tx, rx) = mpsc::channel();
                let mut chapters = vec![];
                let cover = if n == 2 && start < 2. {
                    let image = dir.path().join("cover.png");
                    image::RgbImage::new(320, 180).save(&image).unwrap();
                    chapters.push(ExportChapter {
                        start: Time::ZERO,
                        end: Time::from_secs(2.002),
                        title: "Test".into(),
                    });
                    Some(Attachment::Custom(
                        crate::cover::prepare(crate::cover::Input::File(image))
                            .unwrap()
                            .folder,
                    ))
                } else {
                    None
                };
                run_job(
                    job,
                    cover,
                    chapters,
                    Arc::new(ExportControl::default()),
                    tx,
                    egui::Context::default(),
                );
                let last = rx.try_iter().last().unwrap();
                let ExportEvent::Succeeded { log_tail, .. } = last else {
                    panic!("{last:?}")
                };
                assert!(
                    !log_tail.to_lowercase().contains("non-monoton"),
                    "timestamp discontinuity on bf={bf} start={start}"
                );
                let result = hidden_command(&engine.ffprobe)
                    .args(["-v","error","-show_entries",
                        "frame=media_type,key_frame,pts_time,duration_time:stream=codec_type,duration",
                        "-of","json"])
                    .arg(&output).output().unwrap();
                assert!(
                    result.status.success() && result.stderr.is_empty(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
                let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
                let frames = json["frames"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|f| f["media_type"] == "video" && !f["pts_time"].is_null())
                    .collect::<Vec<_>>();
                let streams = json["streams"].as_array().unwrap();
                let duration = |kind: &str| {
                    streams.iter().find(|s| s["codec_type"] == kind).unwrap()["duration"]
                        .as_str()
                        .unwrap()
                        .parse::<f64>()
                        .unwrap()
                };
                let drift = (duration("video") - duration("audio")).abs();
                eprintln!(
                    "bf={bf} start={start} n={n} frames={} drift={drift}",
                    frames.len()
                );
                assert_eq!(frames.len(), 30 * n);
                assert!(drift < step);
                let base = (start / step).round() as usize;
                let decoded = frame_checksums(&engine, &output);
                assert_eq!(decoded.len(), frames.len());
                for (i, checksum) in decoded.iter().enumerate() {
                    assert_eq!(
                        checksum,
                        &original[base + i % 30],
                        "unexpected picture at frame {i}"
                    );
                }
                let first = frames[0]["pts_time"]
                    .as_str()
                    .unwrap()
                    .parse::<f64>()
                    .unwrap();
                for (i, f) in frames.iter().enumerate() {
                    assert_eq!(f["key_frame"] == 1, i % 30 == 0, "frame {i}");
                    let pts = f["pts_time"].as_str().unwrap().parse::<f64>().unwrap();
                    let d = f["duration_time"].as_str().unwrap().parse::<f64>().unwrap();
                    assert!(
                        (pts - first - i as f64 * step).abs() < 0.001 && (d - step).abs() < 0.001,
                        "{i} {pts} {d}"
                    );
                }
                if n == 2 && start < 2. {
                    let info = probe::probe(&engine, &output).unwrap();
                    assert_eq!(info.chapters.len(), 1);
                    assert!(info.cover_index().is_some());
                }
            }
        }
    }

    #[test]
    #[ignore = "requires FFmpeg and libx264"]
    fn mp4_cover_and_smart_cut_roundtrip() {
        use cf_core::{
            media::{
                discover,
                export::{analyze_smart_cut, plan_precise},
                keyframes, probe,
            },
            MediaSource, Project,
        };
        let temp = tempfile::tempdir().unwrap();
        let dir = std::env::var_os("CF_SAMPLE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| temp.path().to_owned());
        std::fs::create_dir_all(&dir).unwrap();
        let source = temp.path().join("input.mp4");
        let (engine, _) = discover(None).unwrap();
        let engine = Arc::new(engine);
        assert!(hidden_command(&engine.ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                // The marker moves two pixels per frame, including across both joins.
                "color=blue:s=640x360:r=25:d=8[bg];color=white:s=32x32:r=25:d=8[mark];[bg][mark]overlay=x=2*n:y=160",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=8",
                "-c:v",
                "libx264",
                "-g",
                "50",
                "-bf",
                "0",
                "-c:a",
                "aac"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success());
        let picture = temp.path().join("red.png");
        image::RgbImage::from_fn(640, 360, |x, y| {
            image::Rgb(
                if (x as i32 - 320).pow(2) + (y as i32 - 180).pow(2) < 11000 {
                    [255, 235, 0]
                } else {
                    [230, 10, 10]
                },
            )
        })
        .save(&picture)
        .unwrap();
        let snapshot = crate::cover::prepare(crate::cover::Input::File(picture)).unwrap();
        let cover = Attachment::Custom(snapshot.folder);
        let mut project = Project::empty();
        let id = project.alloc_source_id();
        let info = probe::probe(&engine, &source).unwrap();
        let index = keyframes::probe(&engine, &source).unwrap();
        let clip = project.add_source(MediaSource::new(id, info, index));
        let frame = crate::cover::prepare(crate::cover::Input::Frame(
            engine.clone(),
            source.clone(),
            project.sources[0].info.clone(),
            Time::from_secs(1.0),
        ))
        .unwrap();
        assert!(frame.preview.pixels[0].b() > 200);
        for (name, precise, attachment) in [
            ("01-plain", false, None),
            ("02-cover", false, Some(cover.clone())),
            ("03-smart", true, Some(cover)),
            ("04-frame", false, Some(Attachment::Custom(frame.folder))),
            ("05-removed", false, None),
            (
                "06-preserved",
                false,
                Some(Attachment::Original(dir.join("02-cover.mp4"), 2)),
            ),
        ] {
            let output = dir.join(format!("{name}.mp4"));
            assert!(!output.exists());
            let job = if precise {
                let (start, end) = (Time::from_secs(1.), Time::from_secs(7.));
                let settings = PreciseSettings::default();
                let smart = analyze_smart_cut(&project, start, end, &settings).unwrap();
                assert_eq!(smart.copied, Time::from_secs(4.));
                ExportJob::Precise {
                    label: name.into(),
                    install: engine.clone(),
                    sources: vec![JobSource {
                        id,
                        path: source.clone(),
                        has_audio: true,
                    }],
                    output: output.clone(),
                    plan: plan_precise(&project, start, end, settings),
                    smart: Some(smart),
                }
            } else {
                ExportJob::LosslessSingle {
                    label: name.into(),
                    install: engine.clone(),
                    source: if name >= "04" {
                        dir.join("02-cover.mp4")
                    } else {
                        source.clone()
                    },
                    output: output.clone(),
                    whole_mp4: true,
                    plan: cf_core::media::export::plan_lossless(
                        project.clip(clip).unwrap().clip,
                        &project.sources[0],
                        &project.sources[0].keyframes,
                        &output,
                    ),
                    has_audio: true,
                }
            };
            let (tx, rx) = mpsc::channel();
            run_job(
                job,
                attachment,
                Vec::new(),
                Arc::new(ExportControl::default()),
                tx,
                egui::Context::default(),
            );
            let events = rx.try_iter().collect::<Vec<_>>();
            assert!(
                matches!(events.last(), Some(ExportEvent::Succeeded { .. })),
                "{events:?}"
            );
            let info = probe::probe(&engine, &output).unwrap();
            assert!(info.has_audio());
            if precise {
                let decoded = hidden_command(&engine.ffmpeg)
                    .args(["-v", "error", "-i"])
                    .arg(&output)
                    .args([
                        "-map",
                        "0:V:0",
                        "-vf",
                        "crop=640:2:0:176,format=gray",
                        "-fps_mode",
                        "passthrough",
                        "-f",
                        "rawvideo",
                        "-",
                    ])
                    .output()
                    .unwrap();
                assert!(
                    decoded.status.success(),
                    "{}",
                    String::from_utf8_lossy(&decoded.stderr)
                );
                assert_eq!(decoded.stdout.len(), 150 * 1280);
                for (i, row) in decoded.stdout.as_chunks::<1280>().0.iter().enumerate() {
                    let x = row.iter().position(|&pixel| pixel > 180).unwrap();
                    assert_eq!(x, 2 * (26 + i), "wrong source frame at output frame {i}");
                }
            }
            assert_eq!(info.video.nb_frames, Some(if precise { 150 } else { 200 }));
            assert_eq!(
                info.extra_streams
                    .iter()
                    .filter(|s| s.codec == "mjpeg")
                    .count(),
                usize::from(!matches!(name, "01-plain" | "05-removed"))
            );
        }
    }

    #[test]
    fn temp_path_is_next_to_the_output() {
        let p = temp_path(std::path::Path::new("C:/videos/out.mp4"));
        assert!(p.to_string_lossy().contains(".out.mp4.part"));
    }

    #[test]
    fn progress_percent_matches_the_plan_duration() {
        assert_eq!(percent(Time::from_secs(5.0), Time::from_secs(10.0)), 50.0);
    }

    #[test]
    #[cfg(windows)]
    fn cancelling_job_stops_parallel_video_and_audio_without_polling() {
        let install = cf_core::media::discover(None).unwrap().0;
        let control = ExportControl::default();
        let mut children = Vec::new();
        for video in [false, true, true] {
            let mut cmd = hidden_command(&install.ffmpeg);
            let filter = if video {
                "color=size=16x16"
            } else {
                "anullsrc"
            };
            cmd.args([
                "-re", "-f", "lavfi", "-i", filter, "-t", "20", "-f", "null", "-",
            ])
            .stderr(Stdio::null());
            children.push(spawn_batch(&control, cmd, None, video).unwrap());
        }
        control.stop();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        for child in &mut children {
            while child.child.try_wait().unwrap().is_none() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        assert!(control.spawn(&mut hidden_command(&install.ffmpeg)).is_err());
    }

    #[test]
    fn worker_stops_live_ffmpeg_and_cleans_staging() {
        use std::time::{Duration, Instant};
        let install = Arc::new(cf_core::media::discover(None).unwrap().0);
        for cancel_first in [true, false] {
            // Hold the input open without sending data. The connection is
            // both a spawn barrier and an observable process-lifetime check.
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("out.mp4");
            std::fs::write(&output, b"original").unwrap();
            let temp = temp_path(&output);
            let id = cf_core::SourceId(1);
            let total = Time::from_secs(5.);
            let job = ExportJob::LosslessConcat {
                install: install.clone(),
                label: "shutdown".into(),
                sources: vec![JobSource {
                    id,
                    path: format!("tcp://{}", listener.local_addr().unwrap()).into(),
                    has_audio: false,
                }],
                segments: vec![LosslessCut {
                    requested: cf_core::media::export::Segment {
                        source_id: id,
                        source_in: Time::ZERO,
                        source_out: total,
                        timeline_start: Time::ZERO,
                        timeline_end: total,
                    },
                    start: Time::ZERO,
                    end: total,
                    video_cutoff: None,
                }],
                output: output.clone(),
                total,
            };
            let mut worker = ExportWorker::start(job, None, vec![], egui::Context::default());
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("ffmpeg did not connect: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            assert!(temp.with_extension("segments").is_dir());
            std::fs::write(&temp, b"partial").unwrap();
            if cancel_first {
                worker.cancel();
                worker.shutdown();
                assert!(matches!(
                    worker.drain().outcome,
                    Some(ExportEvent::Cancelled)
                ));
            }
            drop(worker);
            match socket.read(&mut [0]) {
                Ok(0) => {}
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => panic!("ffmpeg still connected: {other:?}"),
            }
            assert!(!temp.exists());
            assert!(!temp.with_extension("segments").exists());
            assert_eq!(std::fs::read(output).unwrap(), b"original");
        }
    }

    #[test]
    fn cancel_flag_is_observable() {
        let cancel = Arc::new(ExportControl::default());
        assert!(!cancel.cancelled());
        cancel.stop();
        assert!(cancel.cancelled());
    }

    #[test]
    fn chunking_scales_with_cores_and_only_for_long_exports() {
        let long = Time::from_secs(200.0);
        let short = Time::from_secs(30.0);

        assert_eq!(chunk_count_for(32, long, VideoCodecChoice::H264, "mp4"), 4);
        assert_eq!(chunk_count_for(16, long, VideoCodecChoice::H264, "mp4"), 2);
        assert_eq!(
            chunk_count_for(8, long, VideoCodecChoice::H264, "matroska"),
            2
        );
        // Too few cores: one process already uses the whole machine.
        assert_eq!(chunk_count_for(4, long, VideoCodecChoice::H264, "mp4"), 1);
        // Short exports do not amortise process startup.
        assert_eq!(chunk_count_for(32, short, VideoCodecChoice::H264, "mp4"), 1);
        // TS chunks cannot carry VP9, and webm is out of scope.
        assert_eq!(chunk_count_for(32, long, VideoCodecChoice::Vp9, "webm"), 1);
        assert_eq!(chunk_count_for(32, long, VideoCodecChoice::H264, "webm"), 1);
    }

    #[test]
    #[ignore = "requires FFmpeg"]
    fn chapter_metadata_roundtrips_through_lossless_and_precise_exports() {
        use cf_core::media::{discover, keyframes, probe};
        let (install, _) = discover(None).expect("FFmpeg must be installed");
        let engine = Arc::new(install);
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/media/sample_h264.mp4");
        let info = probe::probe(&engine, &fixture).unwrap();
        let kf = keyframes::probe(&engine, &fixture).unwrap();
        let mut project = cf_core::Project::empty();
        let src_id = project.alloc_source_id();
        let clip_id = project.add_source(cf_core::MediaSource::new(src_id, info, kf));

        let chapters = vec![
            ExportChapter {
                start: Time::ZERO,
                end: Time::from_secs(1.5),
                title: "开场 Intro".into(),
            },
            ExportChapter {
                start: Time::from_secs(1.5),
                end: Time::from_secs(4.0),
                title: "核心部分 Part 2".into(),
            },
        ];

        let dir = tempfile::tempdir().unwrap();
        let clip = project.clip(clip_id).unwrap().clip.clone();
        let source = &project.sources[0];

        // 1. Lossless single MP4 (whole_mp4 = true, cover_command path)
        let out_whole = dir.path().join("whole.mp4");
        let plan_whole =
            cf_core::media::export::plan_lossless(&clip, source, &source.keyframes, &out_whole);
        let (tx, rx) = mpsc::channel();
        run_job(
            ExportJob::LosslessSingle {
                label: "whole".into(),
                install: engine.clone(),
                source: fixture.clone(),
                whole_mp4: true,
                output: out_whole.clone(),
                plan: plan_whole,
                has_audio: true,
            },
            None,
            chapters.clone(),
            Arc::new(ExportControl::default()),
            tx,
            egui::Context::default(),
        );
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            matches!(events.last(), Some(ExportEvent::Succeeded { .. })),
            "whole_mp4 export failed: {events:?}"
        );
        let probed = probe::probe(&engine, &out_whole).unwrap();
        assert_eq!(
            probed.chapters.len(),
            2,
            "whole_mp4 chapters: {:?}",
            probed.chapters
        );
        assert_eq!(probed.chapters[0].title, "开场 Intro");
        assert_eq!(probed.chapters[1].title, "核心部分 Part 2");

        // 2. Lossless single MKV (build_lossless_command_with_chapters path)
        let out_mkv = dir.path().join("lossless.mkv");
        let plan_mkv =
            cf_core::media::export::plan_lossless(&clip, source, &source.keyframes, &out_mkv);
        let (tx, rx) = mpsc::channel();
        run_job(
            ExportJob::LosslessSingle {
                label: "mkv".into(),
                install: engine.clone(),
                source: fixture.clone(),
                whole_mp4: false,
                output: out_mkv.clone(),
                plan: plan_mkv,
                has_audio: true,
            },
            None,
            chapters.clone(),
            Arc::new(ExportControl::default()),
            tx,
            egui::Context::default(),
        );
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            matches!(events.last(), Some(ExportEvent::Succeeded { .. })),
            "lossless mkv export failed: {events:?}"
        );
        let probed_mkv = probe::probe(&engine, &out_mkv).unwrap();
        assert_eq!(probed_mkv.chapters.len(), 2);
        assert_eq!(probed_mkv.chapters[0].title, "开场 Intro");
        assert_eq!(probed_mkv.chapters[1].title, "核心部分 Part 2");

        // 3. Precise single-pass MP4 (build_precise_command_with_chapters path)
        let out_precise = dir.path().join("precise.mp4");
        let settings = PreciseSettings::for_container("mp4", &engine);
        let precise_plan = cf_core::media::export::plan_precise(
            &project,
            Time::ZERO,
            project.duration(),
            settings,
        );
        let (tx, rx) = mpsc::channel();
        run_job(
            ExportJob::Precise {
                label: "precise".into(),
                install: engine.clone(),
                sources: vec![JobSource {
                    id: src_id,
                    path: fixture.clone(),
                    has_audio: true,
                }],
                output: out_precise.clone(),
                plan: precise_plan,
                smart: None,
            },
            None,
            chapters,
            Arc::new(ExportControl::default()),
            tx,
            egui::Context::default(),
        );
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            matches!(events.last(), Some(ExportEvent::Succeeded { .. })),
            "precise mp4 export failed: {events:?}"
        );
        let probed_precise = probe::probe(&engine, &out_precise).unwrap();
        assert_eq!(probed_precise.chapters.len(), 2);
        assert_eq!(probed_precise.chapters[0].title, "开场 Intro");
        assert_eq!(probed_precise.chapters[1].title, "核心部分 Part 2");
    }
}
