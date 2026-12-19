//! Import metadata in request order. Full-file passes have their own
//! workers so neither scanning nor thumbnail generation gates the next file.
use cf_core::domain::{MediaSource, SourceId};
use cf_core::media::{ffmpeg, keyframes, probe, thumbs, DiscoverySource, FfmpegInstall};
use cf_core::media::{MediaInfo, SharedKeyframes};
use cf_core::CoreError;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Only timings and process-local IDs go to disk, never paths or filenames.
#[derive(Clone, Debug)]
pub struct Timing {
    submitted: Instant,
    id: u64,
    log: Sender<String>,
}
impl Timing {
    pub fn mark(&self, stage: &str, start: Instant) {
        let _ = self.log.send(format!(
            "{} pid={} id={} stage={} ms={} total_ms={}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            std::process::id(),
            self.id,
            stage,
            start.elapsed().as_millis(),
            self.submitted.elapsed().as_millis()
        ));
    }
}
fn timing_log() -> Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("clipforge-import-log".into())
        .spawn(move || {
            let Some(root) = std::env::var_os("LOCALAPPDATA") else {
                return;
            };
            let dir = PathBuf::from(root).join("ClipForge");
            let path = dir.join("import-timing.log");
            for line in rx {
                if std::fs::create_dir_all(&dir).is_err() {
                    continue;
                }
                let rotate = path.metadata().is_ok_and(|m| m.len() >= 512 * 1024);
                if let Ok(mut file) = std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(!rotate)
                    .truncate(rotate)
                    .open(&path)
                {
                    let _ = writeln!(file, "{line}");
                }
            }
        })
        .expect("starting timing log");
    tx
}

struct Analysis {
    install: Arc<FfmpegInstall>,
    info: std::sync::Weak<MediaInfo>,
    timing: Timing,
    queued: Instant,
}

fn background_pass(
    ctx: egui::Context,
    events: Sender<ImportEvent>,
    stage: &'static str,
    run: impl Fn(&Analysis) -> Option<ImportEvent> + Send + 'static,
) -> Sender<Analysis> {
    let (tx, rx) = mpsc::channel::<Analysis>();
    std::thread::Builder::new()
        .name(format!("clipforge-{stage}"))
        .spawn(move || {
            for job in rx {
                let start = Instant::now();
                job.timing.mark(&format!("{stage}_start"), job.queued);
                let event = run(&job);
                job.timing.mark(stage, start);
                if let Some(event) = event {
                    if events.send(event).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
        })
        .expect("starting background import pass");
    tx
}

/// Messages sent from the worker back to the UI.
#[derive(Debug)]
pub enum ImportEvent {
    /// The FFmpeg install was located (or failed to be located).
    Engine(Result<EngineInfo, Arc<CoreError>>),
    Started {
        path: PathBuf,
    },
    /// Metadata is available; the keyframe scan may still be running.
    Metadata {
        source: MediaSource,
        timing: Timing,
        ready: Instant,
    },
    Index {
        info: Arc<MediaInfo>,
        index: SharedKeyframes,
    },
    Thumbs {
        info: Arc<MediaInfo>,
        strip: Arc<cf_core::media::KeyframeStrip>,
    },
    Failed {
        path: PathBuf,
        error: Arc<CoreError>,
    },
}

/// What the UI needs to know about the FFmpeg installation.
#[derive(Clone, Debug)]
pub struct EngineInfo {
    pub install: Arc<FfmpegInstall>,
    pub source: DiscoverySource,
}

impl EngineInfo {
    pub fn version_label(&self) -> String {
        match self.install.version.major {
            Some(major) => format!("{major}.x"),
            None => "git".to_owned(),
        }
    }
}

/// Owns the worker thread and the receiving end of its channel.
pub struct ImportWorker {
    tx: Sender<Job>,
    log: Sender<String>,
    events: Receiver<ImportEvent>,
}

enum Job {
    Discover(Option<PathBuf>),
    Import { path: PathBuf, timing: Timing },
    Shutdown,
}

impl ImportWorker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (tx, job_rx) = mpsc::channel::<Job>();
        let (event_tx, events) = mpsc::channel::<ImportEvent>();

        let indexes = background_pass(ctx.clone(), event_tx.clone(), "keyframes", |job| {
            let path = job.info.upgrade()?.path.clone();
            let index = keyframes::probe(&job.install, &path).unwrap_or_else(|e| {
                log::warn!("keyframe scan failed: {}", e.detail());
                cf_core::KeyframeIndex::degraded()
            });
            if index.is_degraded() {
                job.timing.mark("keyframes_unavailable", job.queued);
            }
            Some(ImportEvent::Index {
                info: job.info.upgrade()?,
                index: Arc::new(index),
            })
        });
        let strips = background_pass(ctx.clone(), event_tx.clone(), "thumbs", |job| {
            let info = (*job.info.upgrade()?).clone();
            let start = Instant::now();
            match thumbs::build_while(
                &job.install,
                &info.path,
                &info,
                thumbs::STRIP_MAX_EDGE,
                thumbs::STRIP_BUDGET_BYTES,
                || job.info.strong_count() > 0,
            ) {
                Ok(strip) if !strip.is_empty() => {
                    job.timing.mark(strip.backend(), start);
                    Some(ImportEvent::Thumbs {
                        info: job.info.upgrade()?,
                        strip: Arc::new(strip),
                    })
                }
                _ => {
                    job.timing.mark(
                        if job.info.strong_count() == 0 {
                            "thumbs_cancelled"
                        } else {
                            "thumbs_unavailable"
                        },
                        start,
                    );
                    None
                }
            }
        });
        std::thread::Builder::new()
            .name("clipforge-import".to_owned())
            .spawn(move || {
                let mut engine: Option<Arc<FfmpegInstall>> = None;

                while let Ok(job) = job_rx.recv() {
                    match job {
                        Job::Shutdown => break,
                        Job::Discover(explicit) => {
                            let result = ffmpeg::discover(explicit.as_deref())
                                .map(|(install, source)| EngineInfo {
                                    install: Arc::new(install),
                                    source,
                                })
                                .map_err(Arc::new);

                            if let Ok(info) = &result {
                                engine = Some(info.install.clone());
                            }
                            let _ = event_tx.send(ImportEvent::Engine(result));
                            ctx.request_repaint();
                        }
                        Job::Import { path, timing } => {
                            timing.mark("queue", timing.submitted);
                            let _ = event_tx.send(ImportEvent::Started { path: path.clone() });
                            ctx.request_repaint();

                            let Some(install) = engine.clone() else {
                                let error = Arc::new(CoreError::ffmpeg_not_found(Vec::new()));
                                let _ = event_tx.send(ImportEvent::Failed { path, error });
                                ctx.request_repaint();
                                continue;
                            };

                            let start = Instant::now();
                            let info = match probe::probe(&install, &path) {
                                Ok(info) => info,
                                Err(error) => {
                                    timing.mark("probe_failed", start);
                                    let _ = event_tx.send(ImportEvent::Failed {
                                        path,
                                        error: Arc::new(error),
                                    });
                                    ctx.request_repaint();
                                    continue;
                                }
                            };

                            timing.mark("probe", start);
                            let source = MediaSource::new(
                                SourceId(timing.id),
                                info,
                                cf_core::KeyframeIndex::pending(),
                            );
                            let info = source.info.clone();
                            let ready = Instant::now();
                            if event_tx
                                .send(ImportEvent::Metadata {
                                    source,
                                    timing: timing.clone(),
                                    ready,
                                })
                                .is_err()
                            {
                                break;
                            }
                            ctx.request_repaint();
                            for pass in [&indexes, &strips] {
                                let _ = pass.send(Analysis {
                                    install: install.clone(),
                                    info: Arc::downgrade(&info),
                                    timing: timing.clone(),
                                    queued: ready,
                                });
                            }
                        }
                    }
                }
            })
            .expect("spawning the import worker");

        Self {
            tx,
            events,
            log: timing_log(),
        }
    }

    pub fn discover(&self, explicit: Option<PathBuf>) {
        let _ = self.tx.send(Job::Discover(explicit));
    }

    pub fn import(&self, path: PathBuf, next_id: u64) {
        let timing = Timing {
            submitted: Instant::now(),
            id: next_id,
            log: self.log.clone(),
        };
        timing.mark("queued", timing.submitted);
        let _ = self.tx.send(Job::Import { path, timing });
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Job::Shutdown);
    }

    pub fn try_recv(&self) -> Option<ImportEvent> {
        self.events.try_recv().ok()
    }
}

impl Drop for ImportWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Job::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_label_prefers_major_release() {
        let info = EngineInfo {
            install: Arc::new(FfmpegInstall {
                ffmpeg: PathBuf::from("ffmpeg"),
                ffprobe: PathBuf::from("ffprobe"),
                version: cf_core::media::FfmpegVersion {
                    banner: String::new(),
                    major: Some(7),
                    git_build: false,
                    gpl: true,
                    encoders: Default::default(),
                },
            }),
            source: DiscoverySource::Path,
        };
        assert_eq!(info.version_label(), "7.x");
    }

    #[test]
    fn version_label_marks_git_builds() {
        let info = EngineInfo {
            install: Arc::new(FfmpegInstall {
                ffmpeg: PathBuf::from("ffmpeg"),
                ffprobe: PathBuf::from("ffprobe"),
                version: cf_core::media::FfmpegVersion {
                    banner: String::new(),
                    major: None,
                    git_build: true,
                    gpl: true,
                    encoders: Default::default(),
                },
            }),
            source: DiscoverySource::Path,
        };
        assert_eq!(info.version_label(), "git");
    }
}
