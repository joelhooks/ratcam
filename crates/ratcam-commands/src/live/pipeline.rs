//! Two pixel buffers, one in the renderer and one in the encoder. Never
//! queue stale video behind a slow encoder. Measure deadlines at publication.
use super::*;
use ratcam_avatar::speech::Mouth;

impl LiveStats {
    fn record_timing(&mut self, elapsed: Duration, period: Duration, late: bool) {
        self.late_frames += u64::from(late);
        self.over_budget_frames += u64::from(elapsed > period);
        self.max_frame_ms = self.max_frame_ms.max(elapsed.as_secs_f64() * 1000.);
    }
}

#[test]
fn publication_deadline_and_elapsed_budget_are_distinct() {
    let mut stats = LiveStats::default();
    let period = Duration::from_secs_f64(1. / 30.);
    stats.record_timing(period, period, false);
    assert_eq!((stats.late_frames, stats.over_budget_frames), (0, 0));
    stats.record_timing(Duration::from_millis(39), period, true);
    // Catch-up can miss the scheduled deadline despite a short frame.
    stats.record_timing(Duration::from_millis(20), period, true);
    stats.record_timing(Duration::from_millis(16), period, false);
    assert_eq!((stats.late_frames, stats.over_budget_frames), (2, 1));
    assert_eq!(stats.max_frame_ms, 39.);
}

pub(super) struct Frame {
    pub pixels: Vec<u8>,
    pub start: Instant,
    pub deadline: Instant,
    pub render: Duration,
    pub cue: Option<Mouth>,
}

pub(super) struct Pipeline {
    jobs: mpsc::SyncSender<Frame>,
    buffers: mpsc::Receiver<Result<(Vec<u8>, LiveStats), String>>,
}

impl Pipeline {
    pub fn new(frames: Arc<Frames>, stats: LiveStats, quality: u8, epoch: Instant, period: Duration) -> Self {
        let (jobs, rx) = mpsc::sync_channel::<Frame>(1);
        let (tx, buffers) = mpsc::sync_channel(1);
        let (w, h) = (stats.width, stats.height);
        tx.send(Ok((vec![0; w * h * 4], stats.clone()))).unwrap();
        std::thread::spawn(move || {
            interactive();
            let mut stats = stats;
            let mut window = epoch;
            let mut totals = [0.; 4];
            let mut jpeg = Vec::with_capacity(256 * 1024);
            for job in rx {
                let start = Instant::now();
                jpeg.clear();
                if let Err(e) = jpeg_encoder::Encoder::new(&mut jpeg, quality).encode(
                    &job.pixels,
                    w as u16,
                    h as u16,
                    jpeg_encoder::ColorType::Rgba,
                ) {
                    let _ = tx.send(Err(format!("jpeg: {e}")));
                    return;
                }
                let encode = start.elapsed();
                stats.frames += 1;
                *frames.latest.lock().unwrap() = (stats.frames, Arc::new(jpeg.clone()));
                frames.cv.notify_all();
                let now = Instant::now();
                let elapsed = now - job.start;
                let late = now > job.deadline;
                stats.record_timing(elapsed, period, late);
                if let Some(cue) = job.cue {
                    eprintln!(
                        "{}",
                        serde_json::json!({
                            "frame":stats.frames, "t":(job.start-epoch).as_secs_f64(),
                            "ms":elapsed.as_secs_f64()*1000., "late":late,
                            "render_ms":job.render.as_secs_f64()*1000., "encode_ms":encode.as_secs_f64()*1000.,
                            "jaw":cue.jaw,"aa":cue.weights[0],"oh":cue.weights[2]
                        })
                    );
                }
                totals[0] += 1.;
                totals[1] += job.render.as_secs_f64();
                totals[2] += encode.as_secs_f64();
                totals[3] += jpeg.len() as f64;
                let span = (now - window).as_secs_f64();
                if span >= 1. {
                    let [n, render, encode, bytes] = totals;
                    stats.fps = (n / span) as f32;
                    stats.render_ms = (render / n * 1000.) as f32;
                    stats.encode_ms = (encode / n * 1000.) as f32;
                    stats.jpeg_kb = (bytes / n / 1024.) as f32;
                    stats.clients = frames.clients.load(Ordering::Relaxed);
                    totals = [0.; 4];
                    window = now;
                }
                if tx.send(Ok((job.pixels, stats.clone()))).is_err() {
                    break;
                }
            }
        });
        Self { jobs, buffers }
    }

    pub fn submit(&self, frame: Frame) -> Result<(Vec<u8>, LiveStats), String> {
        // The initial spare is ready immediately; thereafter this waits only
        // if encoding the previous frame took longer than rendering this one.
        let spare = self.buffers.recv().map_err(|_| "encoder stopped")??;
        self.jobs.send(frame).map_err(|_| "encoder stopped")?;
        Ok(spare)
    }
}

pub(super) fn interactive() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
        }
        // Darwin <sys/qos.h>: QOS_CLASS_USER_INTERACTIVE, no relative offset.
        if unsafe { pthread_set_qos_class_self_np(0x21, 0) } != 0 {
            eprintln!("interactive scheduling unavailable; keeping default priority");
        }
    }
}

pub(super) struct Timer {
    #[cfg(target_os = "macos")]
    queue: Option<std::os::fd::OwnedFd>,
}

impl Timer {
    pub fn new() -> Self {
        #[cfg(target_os = "macos")]
        let queue = {
            use std::os::fd::FromRawFd;
            // SAFETY: kqueue creates a fresh descriptor on success.
            let fd = unsafe { libc::kqueue() };
            (fd >= 0).then(|| unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
        };
        Self {
            #[cfg(target_os = "macos")]
            queue,
        }
    }

    pub fn wait_until(&self, deadline: Instant) {
        #[cfg(target_os = "macos")]
        if let Some(queue) = &self.queue {
            use std::os::fd::AsRawFd;
            // Darwin can coalesce ordinary waits by over 100 ms in a
            // background session. Restrict critical wakeups to camera ticks.
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            let arm = libc::kevent {
                ident: 1,
                filter: libc::EVFILT_TIMER,
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_NSECONDS | libc::NOTE_CRITICAL,
                data: remaining.as_nanos() as isize,
                udata: std::ptr::null_mut(),
            };
            let mut event = arm;
            // SAFETY: one valid change, one writable result, owned queue;
            // the one-shot event stores no borrowed user data.
            let count = unsafe {
                libc::kevent(queue.as_raw_fd(), &arm, 1, &mut event, 1, std::ptr::null())
            };
            if count == 1 && event.flags & libc::EV_ERROR == 0 {
                return;
            }
        }
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    }
}
