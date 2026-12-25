use std::{
    collections::VecDeque,
    io::{BufReader, Read, Write},
    os::fd::AsRawFd,
    os::unix::process::CommandExt,
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{Arc, Condvar, Mutex},
    time::Instant,
};

use super::{Device, Platform};
use base64::Engine as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy)]
struct Event {
    phase: PointerPhase,
    x: u32,
    y: u32,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<Event>,
    pressed: Option<(u32, u32)>,
    closed: bool,
}

#[derive(Clone)]
pub struct DevicePointer {
    state: Arc<(Mutex<Queue>, Condvar)>,
}

impl DevicePointer {
    pub fn start(device: Device) -> (Self, async_channel::Receiver<String>) {
        let state = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (errors, receiver) = async_channel::unbounded();
        let worker = state.clone();
        std::thread::spawn(move || run(device, worker, errors));
        (Self { state }, receiver)
    }

    pub fn send(&self, phase: PointerPhase, x: u32, y: u32) {
        let (lock, wake) = &*self.state;
        let Ok(mut queue) = lock.lock() else { return };
        if queue.closed {
            return;
        }
        match phase {
            PointerPhase::Down if queue.pressed.is_some() => return,
            PointerPhase::Down if queue.events.len() >= 31 => return,
            PointerPhase::Move | PointerPhase::Up if queue.pressed.is_none() => return,
            _ => {}
        }
        if phase == PointerPhase::Move {
            if let Some(last) = queue
                .events
                .back_mut()
                .filter(|event| event.phase == PointerPhase::Move)
            {
                *last = Event { phase, x, y };
                queue.pressed = Some((x, y));
                wake.notify_one();
                return;
            }
            if queue.events.len() >= 32 {
                return;
            }
        }
        queue.pressed = if phase == PointerPhase::Up {
            None
        } else {
            Some((x, y))
        };
        queue.events.push_back(Event { phase, x, y });
        wake.notify_one();
    }

    pub fn cancel(&self) {
        let (lock, wake) = &*self.state;
        let Ok(mut queue) = lock.lock() else { return };
        if let Some((x, y)) = queue.pressed.take() {
            queue.events.push_back(Event {
                phase: PointerPhase::Up,
                x,
                y,
            });
        }
        queue.closed = true;
        wake.notify_one();
    }

    pub fn release(&self) {
        let (lock, wake) = &*self.state;
        let Ok(mut queue) = lock.lock() else { return };
        if let Some((x, y)) = queue.pressed.take() {
            queue.events.push_back(Event {
                phase: PointerPhase::Up,
                x,
                y,
            });
            wake.notify_one();
        }
    }
}

impl Drop for DevicePointer {
    fn drop(&mut self) {
        if Arc::strong_count(&self.state) == 2 {
            self.cancel();
        }
    }
}

enum Transport {
    Android(Child, Option<ChildStdin>, BufReader<ChildStdout>),
    #[cfg(target_os = "macos")]
    Simulator(Child, Option<ChildStdin>),
    Fallback(Device, Option<(u32, u32, Instant)>),
}

impl Transport {
    fn new(device: Device) -> Result<Self, String> {
        if device.platform == Platform::Android {
            if device.host.is_none()
                && !device.is_android_hardware()
                && let Ok(transport) = Self::android(&device)
            {
                return Ok(transport);
            }
            return Ok(Self::Fallback(device, None));
        }
        #[cfg(target_os = "macos")]
        if device.host.is_none() {
            let mut child = super::ios_native::pointer_stream(&device.id)?
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| error.to_string())?;
            let stdin = child
                .stdin
                .take()
                .ok_or("Simulator input pipe is unavailable")?;
            return Ok(Self::Simulator(child, Some(stdin)));
        }
        Ok(Self::Fallback(device, None))
    }

    fn android(device: &Device) -> Result<Self, String> {
        let mut child = device
            .process("adb", &["-s", &device.id, "shell", "sh"])?
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or("Android input pipe is unavailable")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Android input output is unavailable")?;
        let bytes = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("android_pointer/micro-pointer.dex"));
        writeln!(stdin, "p=$(mktemp /data/local/tmp/micro-pointer.XXXXXX) || exit 1; trap 'rm -f \"$p\"' EXIT; printf %s '{bytes}' | base64 -d > \"$p\" || exit 1; chmod 400 \"$p\" || exit 1; CLASSPATH=\"$p\" app_process /system/bin MicroPointer; exit $?")
            .and_then(|_| stdin.flush()).map_err(|error| error.to_string())?;
        let mut stdout = BufReader::new(stdout);
        let mut ready = String::new();
        if let Err(error) = read_reply(&mut stdout, &mut ready) {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        if ready.trim() != "READY" {
            drop(stdin);
            finish_child(&mut child);
            return Err("The Android gesture helper is unavailable.".into());
        }
        Ok(Self::Android(child, Some(stdin), stdout))
    }

    fn send(&mut self, event: Event) -> Result<(), String> {
        match self {
            Self::Android(_, stdin, stdout) => {
                let phase = match event.phase {
                    PointerPhase::Down => 0,
                    PointerPhase::Move => 1,
                    PointerPhase::Up => 2,
                };
                let stdin = stdin.as_mut().ok_or("Android input pipe is closed")?;
                writeln!(stdin, "{phase} {} {}", event.x, event.y)
                    .and_then(|_| stdin.flush())
                    .map_err(|error| error.to_string())?;
                let mut reply = String::new();
                read_reply(stdout, &mut reply)?;
                if reply.trim() != "0" {
                    return Err("Android did not accept the touch event.".into());
                }
            }
            #[cfg(target_os = "macos")]
            Self::Simulator(_, stdin) => {
                let phase = match event.phase {
                    PointerPhase::Down => 0,
                    PointerPhase::Move => 1,
                    PointerPhase::Up => 2,
                };
                let stdin = stdin.as_mut().ok_or("Simulator input pipe is closed")?;
                writeln!(stdin, "{phase} {} {}", event.x, event.y)
                    .and_then(|_| stdin.flush())
                    .map_err(|error| error.to_string())?;
            }
            Self::Fallback(device, start) => match event.phase {
                PointerPhase::Down => *start = Some((event.x, event.y, Instant::now())),
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    if let Some((x, y, started)) = start.take() {
                        if x.abs_diff(event.x) + y.abs_diff(event.y) < 8 {
                            if device.platform == Platform::Android {
                                let duration =
                                    started.elapsed().as_millis().clamp(50, 10_000).to_string();
                                device.command(
                                    "adb",
                                    &[
                                        "-s",
                                        &device.id,
                                        "shell",
                                        "input",
                                        "swipe",
                                        &x.to_string(),
                                        &y.to_string(),
                                        &x.to_string(),
                                        &y.to_string(),
                                        &duration,
                                    ],
                                )?;
                            } else {
                                let duration = format!(
                                    "{:.3}",
                                    started.elapsed().as_secs_f64().clamp(0.05, 10.)
                                );
                                device.command(
                                    "idb",
                                    &[
                                        "ui",
                                        "tap",
                                        &x.to_string(),
                                        &y.to_string(),
                                        "--duration",
                                        &duration,
                                        "--udid",
                                        &device.id,
                                    ],
                                )?;
                            }
                        } else {
                            super::swipe(device, (x, y), (event.x, event.y))?;
                        }
                    }
                }
            },
        }
        Ok(())
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        if let Self::Android(child, stdin, _) = self {
            stdin.take();
            finish_child(child);
        }
        #[cfg(target_os = "macos")]
        if let Self::Simulator(child, stdin) = self {
            stdin.take();
            finish_child(child);
        }
    }
}

fn read_reply(output: &mut BufReader<ChildStdout>, reply: &mut String) -> Result<(), String> {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while reply.len() < 128 {
        if output.buffer().is_empty() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("The Android gesture helper did not respond.".into());
            }
            let mut poll = libc::pollfd {
                fd: output.get_ref().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe {
                libc::poll(
                    &mut poll,
                    1,
                    remaining.as_millis().min(i32::MAX as u128) as i32,
                )
            };
            if ready <= 0 {
                return Err("The Android gesture helper did not respond.".into());
            }
        }
        let mut byte = [0];
        if output.read(&mut byte).map_err(|error| error.to_string())? == 0 {
            return Err("The Android gesture helper stopped.".into());
        }
        if byte[0] == b'\n' {
            return Ok(());
        }
        reply.push(char::from(byte[0]));
    }
    Err("The Android gesture helper returned an invalid response.".into())
}

fn finish_child(child: &mut Child) {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

fn run(device: Device, state: Arc<(Mutex<Queue>, Condvar)>, errors: async_channel::Sender<String>) {
    let mut transport = match Transport::new(device) {
        Ok(transport) => transport,
        Err(error) => {
            if let Ok(mut queue) = state.0.lock() {
                queue.closed = true;
            }
            let _ = errors.try_send(error);
            return;
        }
    };
    let (lock, wake) = &*state;
    let mut active = None;
    loop {
        let event = {
            let Ok(mut queue) = lock.lock() else { break };
            while queue.events.is_empty() && !queue.closed {
                let Ok(next) = wake.wait(queue) else { return };
                queue = next;
            }
            match queue.events.pop_front() {
                Some(event) => event,
                None => break,
            }
        };
        if let Err(error) = transport.send(event) {
            if let Some((x, y)) = active.take() {
                let _ = transport.send(Event {
                    phase: PointerPhase::Up,
                    x,
                    y,
                });
            }
            let _ = errors.try_send(error);
            if let Ok(mut queue) = lock.lock() {
                queue.closed = true;
                queue.events.clear();
                queue.pressed = None;
            }
            break;
        }
        active = if event.phase == PointerPhase::Up {
            None
        } else {
            Some((event.x, event.y))
        };
    }
    if let Some((x, y)) = active {
        let _ = transport.send(Event {
            phase: PointerPhase::Up,
            x,
            y,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_coalesces_and_cancel_preserves_ordered_release() {
        let state = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let pointer = DevicePointer {
            state: state.clone(),
        };
        pointer.send(PointerPhase::Down, 1, 2);
        for value in 0..100 {
            pointer.send(PointerPhase::Move, value, value + 1);
        }
        pointer.cancel();
        let queue = state.0.lock().unwrap();
        assert!(queue.closed);
        assert_eq!(queue.events.len(), 3);
        assert_eq!(queue.events[0].phase, PointerPhase::Down);
        assert_eq!(queue.events[1].phase, PointerPhase::Move);
        assert_eq!((queue.events[1].x, queue.events[1].y), (99, 100));
        assert_eq!(queue.events[2].phase, PointerPhase::Up);
        assert_eq!((queue.events[2].x, queue.events[2].y), (99, 100));
    }

    #[test]
    fn queue_stays_bounded_without_losing_a_release() {
        let state = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let pointer = DevicePointer {
            state: state.clone(),
        };
        for _ in 0..100 {
            pointer.send(PointerPhase::Down, 1, 1);
            pointer.send(PointerPhase::Up, 1, 1);
        }
        let queue = state.0.lock().unwrap();
        assert!(queue.events.len() <= 32);
        assert_eq!(queue.events.back().unwrap().phase, PointerPhase::Up);
    }
}
