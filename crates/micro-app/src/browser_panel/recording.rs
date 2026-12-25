use std::time::{Duration, Instant};

use image::codecs::gif::{GifEncoder, Repeat};
use image::imageops::{overlay, FilterType};
use image::{Delay, Frame, ImageFormat, RgbaImage};

use super::*;

const CAPTURE_INTERVAL: Duration = Duration::from_millis(100);
const MAX_RECORDING_TIME: Duration = Duration::from_secs(120);
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct Recording {
    id: u64,
    started: Instant,
    pending: bool,
    bytes: usize,
    frames: Vec<(Instant, Vec<u8>)>,
    _timer: Task<()>,
}

impl BrowserPanel {
    pub(super) fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            self.finish_recording(cx);
            return;
        }

        self.next_recording += 1;
        let id = self.next_recording;
        let timer = cx.spawn(async move |panel, cx| loop {
            cx.background_executor().timer(CAPTURE_INTERVAL).await;
            let active = panel.update(cx, |panel, cx| panel.sample_recording(id, cx));
            if !matches!(active, Ok(true)) {
                break;
            }
        });
        self.recording = Some(Recording {
            id,
            started: Instant::now(),
            pending: false,
            bytes: 0,
            frames: Vec::new(),
            _timer: timer,
        });
        self.notice = Some("Recording this browser tab".into());
        self.sample_recording(id, cx);
        cx.notify();
    }

    fn sample_recording(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let displayed = self.is_displayed();
        let Some(recording) = &mut self.recording else {
            return false;
        };
        if recording.id != id {
            return false;
        }
        if recording.started.elapsed() >= MAX_RECORDING_TIME {
            self.finish_recording(cx);
            return false;
        }
        if !recording.pending
            && displayed
            && self.error.is_none()
            && let Some(view) = &self.native
        {
            recording.pending = true;
            view.capture_recording_frame(id);
        }
        true
    }

    pub(super) fn recording_frame(
        &mut self,
        id: u64,
        result: Result<Vec<u8>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(recording) = self.recording.as_mut().filter(|state| state.id == id) else {
            return;
        };
        recording.pending = false;
        match result {
            Ok(frame) => {
                if recording.bytes.saturating_add(frame.len()) > MAX_FRAME_BYTES {
                    self.finish_recording(cx);
                    return;
                }
                recording.bytes += frame.len();
                recording.frames.push((Instant::now(), frame));
            }
            Err(error) => {
                self.recording = None;
                self.notice = Some(format!("Could not record browser tab. {error}").into());
            }
        }
        cx.notify();
    }

    pub(super) fn pause_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            self.finish_recording(cx);
        }
    }

    fn finish_recording(&mut self, cx: &mut Context<Self>) {
        let Some(recording) = self.recording.take() else {
            return;
        };
        let frames = recording.frames;
        if frames.is_empty() {
            self.notice = Some("No frames were recorded".into());
            cx.notify();
            return;
        }
        self.notice = Some("Preparing recording…".into());
        cx.spawn(async move |panel, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { encode(frames) })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                match result {
                    Ok(bytes) => {
                        panel.notice = None;
                        panel.save_capture(bytes, "browser-recording.gif", cx);
                    }
                    Err(error) => {
                        panel.notice = Some(format!("Could not encode recording. {error}").into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn encode(frames: Vec<(Instant, Vec<u8>)>) -> image::ImageResult<Vec<u8>> {
    let mut buffer = Vec::new();
    let mut encoder = GifEncoder::new_with_speed(&mut buffer, 15);
    encoder.set_repeat(Repeat::Infinite)?;
    let mut dimensions = None;
    let mut frames = frames.into_iter().peekable();
    while let Some((time, bytes)) = frames.next() {
        let mut frame = image::load_from_memory_with_format(&bytes, ImageFormat::Png)?.into_rgba8();
        let (width, height) = *dimensions.get_or_insert_with(|| frame.dimensions());
        if frame.dimensions() != (width, height) {
            let source =
                image::DynamicImage::ImageRgba8(frame).resize(width, height, FilterType::Triangle);
            frame = RgbaImage::new(width, height);
            overlay(&mut frame, &source, 0, 0);
        }
        let delay = frames
            .peek()
            .map_or(CAPTURE_INTERVAL, |(next, _)| next.duration_since(time));
        let delay = delay.as_millis().min(1000) as u32;
        encoder.encode_frame(Frame::from_parts(
            frame,
            0,
            0,
            Delay::from_numer_denom_ms(delay, 1),
        ))?;
    }
    drop(encoder);
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn encodes_page_frames_at_a_stable_viewport_size() {
        fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
            let mut cursor = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                width,
                height,
                image::Rgba(color),
            ))
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
            cursor.into_inner()
        }
        let start = Instant::now();
        let output = encode(vec![
            (start, png(16, 8, [220, 0, 0, 255])),
            (start + CAPTURE_INTERVAL, png(8, 8, [0, 180, 0, 255])),
        ])
        .unwrap();
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(output)).unwrap();
        let frames = image::AnimationDecoder::into_frames(decoder)
            .collect_frames()
            .unwrap();
        assert_eq!(frames.len(), 2);
        assert!(frames
            .iter()
            .all(|frame| frame.buffer().dimensions() == (16, 8)));
        assert_eq!(frames[0].buffer().get_pixel(0, 0).0, [220, 0, 0, 255]);
        assert_eq!(frames[1].buffer().get_pixel(0, 0).0, [0, 180, 0, 255]);
    }
}
