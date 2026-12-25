use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use super::{next_png, Device};

#[cfg(target_os = "macos")]
mod h264;

static CAPTURE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
enum Encoding {
    Png,
    #[cfg(target_os = "macos")]
    H264 {
        seconds: u16,
    },
}

impl Encoding {
    fn command(self) -> String {
        match self {
            Self::Png => "( while screencap -p; do sleep 0.03; done )".into(),
            #[cfg(target_os = "macos")]
            Self::H264 { seconds } => {
                format!(
                    "screenrecord --output-format=h264 --bit-rate 6500000 --time-limit {seconds} -"
                )
            }
        }
    }
}

#[cfg(target_os = "macos")]
const H264_SESSION_SECONDS: u16 = 180;
#[cfg(target_os = "macos")]
const H264_RECONNECT_DELAY: Duration = Duration::from_millis(150);

#[cfg(target_os = "macos")]
struct H264Session {
    reader: h264::Reader<BufReader<Pipe>>,
    started: Instant,
    seconds: u16,
    delivered: bool,
}

#[cfg(target_os = "macos")]
impl H264Session {
    fn launch(device: &Device, cancellation: &Cancellation, seconds: u16) -> Result<Self, String> {
        let started = Instant::now();
        let reader = launch(device, Encoding::H264 { seconds }, cancellation)?;
        Ok(Self {
            reader: h264::Reader::new(reader),
            started,
            seconds,
            delivered: false,
        })
    }

    fn reached_limit(&self) -> bool {
        reached_limit(
            self.delivered,
            self.started.elapsed(),
            Duration::from_secs(self.seconds.into()),
        )
    }
}

#[cfg(target_os = "macos")]
fn reached_limit(delivered: bool, elapsed: Duration, limit: Duration) -> bool {
    let grace = (limit / 10).min(Duration::from_secs(2));
    delivered && elapsed >= limit.saturating_sub(grace)
}

struct Process {
    device: Device,
    child: Child,
    remote: Option<u32>,
    tag: String,
}

impl Process {
    fn stop(mut self) {
        drop(self.child.stdin.take());
        let mut capture = super::ChildCapture { child: self.child };
        capture.wait_for_exit(Duration::from_millis(750));
        let _ = capture.child.kill();
        let _ = capture.child.wait();
        if let Some(pid) = self.remote {
            // The PID is usable only while the matching capture shell still owns it.
            let script = format!(
                "if tr '\\000' '\\n' </proc/{pid}/cmdline 2>/dev/null | grep -Fxq '{}'; then kill -TERM {pid}; fi",
                self.tag
            );
            if let Ok(mut command) = self
                .device
                .process("adb", &["-s", &self.device.id, "shell", &script])
                && let Ok(child) = command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
            {
                let mut cleanup = super::ChildCapture { child };
                cleanup.wait_for_exit(Duration::from_secs(2));
                let _ = cleanup.child.kill();
                let _ = cleanup.child.wait();
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Cancellation {
    cancelled: AtomicBool,
    active: Mutex<Option<Process>>,
}

impl Cancellation {
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(process) = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            process.stop();
        }
    }

    #[cfg(target_os = "macos")]
    fn retire(&self) {
        if let Some(process) = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            process.stop();
        }
    }
}

pub(super) struct Output {
    #[cfg(target_os = "macos")]
    cancellation: Arc<Cancellation>,
    #[cfg(target_os = "macos")]
    device: Device,
    reader: Reader,
}

enum Reader {
    Png(BufReader<Pipe>),
    #[cfg(target_os = "macos")]
    H264(H264Session),
}

struct Pipe {
    reader: ChildStdout,
    startup_deadline: Option<Instant>,
}

impl Read for Pipe {
    fn read(&mut self, data: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        if let Some(deadline) = self.startup_deadline {
            use std::os::fd::AsRawFd;
            let mut socket = libc::pollfd {
                fd: self.reader.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // The producer may be missing, busy, or waiting for the first screen update.
            let remaining = deadline.saturating_duration_since(Instant::now());
            match unsafe { libc::poll(&mut socket, 1, remaining.as_millis() as libc::c_int) } {
                0 => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Android capture did not start",
                    ))
                }
                -1 => return Err(std::io::Error::last_os_error()),
                _ => {}
            }
        }
        self.reader.read(data)
    }
}

impl Output {
    pub(super) fn transport(&self) -> &'static str {
        match self.reader {
            Reader::Png(_) => "framebuffer",
            #[cfg(target_os = "macos")]
            Reader::H264(_) => "VideoToolbox H.264",
        }
    }

    pub(super) fn next(&mut self) -> Result<Vec<u8>, String> {
        #[cfg(not(target_os = "macos"))]
        {
            let Reader::Png(reader) = &mut self.reader;
            next_png(reader)
        }
        #[cfg(target_os = "macos")]
        loop {
            let error = match &mut self.reader {
                Reader::Png(reader) => return next_png(reader),
                Reader::H264(session) => match session.reader.next() {
                    Ok(Some(frame)) => {
                        session.delivered = true;
                        session.reader.input_mut().get_mut().startup_deadline = None;
                        return Ok(frame);
                    }
                    Ok(None) if session.reached_limit() => {
                        let seconds = session.seconds;
                        self.cancellation.retire();
                        if self.cancellation.cancelled.load(Ordering::Acquire) {
                            return Err("Screen capture was stopped".into());
                        }
                        std::thread::sleep(H264_RECONNECT_DELAY);
                        match H264Session::launch(&self.device, &self.cancellation, seconds) {
                            Ok(session) => {
                                self.reader = Reader::H264(session);
                                continue;
                            }
                            Err(error) => error,
                        }
                    }
                    Ok(None) => "Android screenrecord ended early".into(),
                    Err(error) => error,
                },
            };
            if self.cancellation.cancelled.load(Ordering::Acquire) {
                return Err("Screen capture was stopped".into());
            }
            log::debug!("Using Android framebuffer capture after H.264 stopped: {error}");
            self.cancellation.retire();
            self.reader = Reader::Png(launch(&self.device, Encoding::Png, &self.cancellation)?);
        }
    }
}

pub(super) fn start(device: &Device, cancellation: Arc<Cancellation>) -> Result<Output, String> {
    #[cfg(target_os = "macos")]
    if device.host.is_none() {
        match H264Session::launch(device, &cancellation, H264_SESSION_SECONDS) {
            Ok(session) => {
                return Ok(Output {
                    cancellation,
                    device: device.clone(),
                    reader: Reader::H264(session),
                });
            }
            Err(error) => log::debug!("Could not start Android H.264: {error}"),
        }
    }
    let reader = launch(device, Encoding::Png, &cancellation)?;
    Ok(Output {
        #[cfg(target_os = "macos")]
        cancellation,
        #[cfg(target_os = "macos")]
        device: device.clone(),
        reader: Reader::Png(reader),
    })
}

fn launch(
    device: &Device,
    encoding: Encoding,
    cancellation: &Cancellation,
) -> Result<BufReader<Pipe>, String> {
    let mut active = cancellation
        .active
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cancellation.cancelled.load(Ordering::Acquire) {
        return Err("Screen capture was stopped".into());
    }
    let tag = format!(
        "harness_capture_{}_{}",
        std::process::id(),
        CAPTURE_ID.fetch_add(1, Ordering::Relaxed)
    );
    let script = format!(
        r#"exec sh -c 'exec 3<&0; parent=$$;
         trap "kill \$capture \$watcher 2>/dev/null; wait; exit" TERM HUP INT;
         printf "%s\n" "$parent" || exit;
         {command} & capture=$!;
         ( read -r _; kill -TERM "$parent" 2>/dev/null ) <&3 & watcher=$!;
         wait "$capture"; kill "$watcher" 2>/dev/null' {tag}"#,
        command = encoding.command(),
    );
    let mut child = device
        .process("adb", &["-s", &device.id, "shell", "-T", &script])?
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().expect("piped Android capture");
    let mut process = Process {
        device: device.clone(),
        child,
        remote: None,
        tag,
    };
    let mut reader = BufReader::new(Pipe {
        reader: stdout,
        startup_deadline: Some(Instant::now() + Duration::from_secs(2)),
    });
    let registration = (|| {
        let mut line = Vec::new();
        (&mut reader)
            .take(16)
            .read_until(b'\n', &mut line)
            .map_err(|error| error.to_string())?;
        let text = std::str::from_utf8(&line).map_err(|error| error.to_string())?;
        let pid = text
            .strip_suffix('\n')
            .ok_or("Android capture did not report its process ID")?
            .trim()
            .parse::<u32>()
            .map_err(|_| "Android capture returned an invalid process ID")?;
        if pid < 2 {
            return Err("Android capture returned an invalid process ID".into());
        }
        Ok::<u32, String>(pid)
    })();
    match registration {
        Ok(pid) => process.remote = Some(pid),
        Err(error) => {
            process.stop();
            return Err(error);
        }
    }
    if cancellation.cancelled.load(Ordering::Acquire) {
        process.stop();
        return Err("Screen capture was stopped".into());
    }
    *active = Some(process);
    if matches!(encoding, Encoding::Png) {
        reader.get_mut().startup_deadline = None;
    }
    Ok(reader)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn short_sessions_rotate_after_delivering_frames_but_early_stops_fall_back() {
        let limit = Duration::from_millis(200);
        let started = Instant::now();
        assert!(!reached_limit(true, started.elapsed(), limit));
        std::thread::sleep(limit);
        assert!(reached_limit(true, started.elapsed(), limit));
        assert!(!reached_limit(false, started.elapsed(), limit));
        assert!(!reached_limit(true, Instant::now().elapsed(), limit));
    }
    #[test]
    #[ignore = "requires an isolated ADB fixture with a one-second H.264 recording and PNG fallback"]
    fn short_transport_rotates_and_early_restart_falls_back() {
        let device = Device {
            id: "emulator-stream-fixture".into(),
            name: "Synthetic Android stream".into(),
            version: String::new(),
            platform: super::super::Platform::Android,
            booted: true,
            frame_model: super::super::FrameModel::Generic,
            host: None,
        };
        let cancellation = Arc::new(Cancellation::default());
        let stop = cancellation.clone();
        let _stream = super::super::FrameStream::register(move || stop.cancel()).unwrap();
        let session = H264Session::launch(&device, &cancellation, 1).unwrap();
        let activity_tag = || {
            cancellation
                .active
                .lock()
                .unwrap()
                .as_ref()
                .map(|process| process.tag.clone())
        };
        let first = activity_tag().unwrap();
        let mut output = Output {
            cancellation: cancellation.clone(),
            device,
            reader: Reader::H264(session),
        };
        let mut reopened = false;
        for _ in 0..100 {
            let frame = output.next().unwrap();
            assert!(frame.starts_with(b"\x89PNG\r\n\x1a\n"));
            if output.transport() == "framebuffer" {
                assert!(reopened, "the healthy first session must reconnect");
                cancellation.cancel();
                assert!(activity_tag().is_none());
                return;
            }
            reopened |= activity_tag().as_deref() != Some(&first);
        }
        cancellation.cancel();
        panic!("the early H.264 exit did not switch to the framebuffer");
    }
}
