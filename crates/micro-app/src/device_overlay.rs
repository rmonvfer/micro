use crate::theme::{DynamicSpacing, LabelSize};
use std::time::Duration;

use gpui::{div, prelude::*, px, Context, Render, Task, Window};
use micro_device::device::{Device, Platform};
use serde::Deserialize;

use super::theme::{self, ActiveThemeExt};

#[derive(Clone, Copy, Deserialize)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Frame {
    fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite())
            && self.width > 0.
            && self.height > 0.
    }
}

fn android_frames(xml: &str) -> Result<Vec<Frame>, String> {
    let end = xml
        .find("</hierarchy>")
        .ok_or("Android did not return a view hierarchy")?
        + "</hierarchy>".len();
    let document = roxmltree::Document::parse(&xml[..end]).map_err(|e| e.to_string())?;
    Ok(document
        .descendants()
        .filter_map(|node| {
            let bounds = node
                .attribute("bounds")?
                .strip_prefix('[')?
                .strip_suffix(']')?;
            let (origin, limit) = bounds.split_once("][")?;
            let (left, top) = origin.split_once(',')?;
            let (right, bottom) = limit.split_once(',')?;
            let x = left.parse::<f32>().ok()?;
            let y = top.parse::<f32>().ok()?;
            let frame = Frame {
                x,
                y,
                width: right.parse::<f32>().ok()? - x,
                height: bottom.parse::<f32>().ok()? - y,
            };
            frame.valid().then_some(frame)
        })
        .collect())
}

fn ios_frames(value: &serde_json::Value, frames: &mut Vec<Frame>) {
    match value {
        serde_json::Value::Object(object) => {
            if let Some(frame) = object
                .get("frame")
                .and_then(|v| serde_json::from_value::<Frame>(v.clone()).ok())
                .filter(|f| f.valid())
            {
                frames.push(frame)
            }
            if let Some(children) = object.get("children") {
                ios_frames(children, frames)
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                ios_frames(item, frames)
            }
        }
        _ => {}
    }
}

fn read(device: &Device) -> Result<Vec<Frame>, String> {
    let output = micro_device::device::accessibility_tree(device)?;
    match device.platform {
        Platform::Android => android_frames(&String::from_utf8_lossy(&output)),
        Platform::Ios => {
            let mut frames = Vec::new();
            for value in
                serde_json::Deserializer::from_slice(&output).into_iter::<serde_json::Value>()
            {
                ios_frames(&value.map_err(|e| e.to_string())?, &mut frames);
            }
            Ok(frames)
        }
    }
}

pub(super) struct DeviceOverlay {
    frames: Vec<Frame>,
    size: Option<(u32, u32)>,
    display: Option<(u32, u32)>,
    error: Option<String>,
    _poll: Task<()>,
}

impl DeviceOverlay {
    pub(super) fn new(device: Device, cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |entity, cx| loop {
            let device = device.clone();
            let result = cx
                .background_executor()
                .spawn(async move { read(&device) })
                .await;
            if entity
                .update(cx, |overlay, cx| {
                    match result {
                        Ok(frames) => {
                            overlay.frames = frames;
                            overlay.error = None;
                        }
                        Err(error) => {
                            overlay.frames.clear();
                            overlay.error = Some(error);
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(2)).await;
        });
        Self {
            frames: Vec::new(),
            size: None,
            display: None,
            error: None,
            _poll: poll,
        }
    }
    pub(super) fn set_size(
        &mut self,
        size: Option<(u32, u32)>,
        display: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) {
        if self.size != size || self.display != display {
            self.size = size;
            self.display = display;
            cx.notify()
        }
    }
}
impl Render for DeviceOverlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = cx.theme().text_accent;
        let regions = self.frames.clone();
        let geometry = self.size.zip(self.display);
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let Some(((iw, ih), (dw, dh))) = geometry else {
                            return;
                        };
                        if iw == 0 || ih == 0 || dw == 0 || dh == 0 {
                            return;
                        }
                        let width: f32 = bounds.size.width.into();
                        let height: f32 = bounds.size.height.into();
                        let (w, h) = super::device_panel::fit_device_frame(
                            dw as f32 / dh as f32,
                            width,
                            height,
                            0.,
                        );
                        let origin = bounds.origin
                            + gpui::point(px((width - w) / 2.), px((height - h) / 2.));
                        for region in &regions {
                            let rect = gpui::Bounds::new(
                                origin
                                    + gpui::point(
                                        px(region.x * w / iw as f32),
                                        px(region.y * h / ih as f32),
                                    ),
                                gpui::size(
                                    px(region.width * w / iw as f32),
                                    px(region.height * h / ih as f32),
                                ),
                            );
                            window.paint_quad(gpui::quad(
                                rect,
                                px(0.),
                                color.opacity(0.035),
                                px(1.),
                                color.opacity(0.7),
                                gpui::BorderStyle::default(),
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .when_some(self.error.clone(), |overlay, error| {
                let theme = cx.theme();
                let inset = theme.spacing(DynamicSpacing::Base06);
                overlay.child(
                    div()
                        .absolute()
                        .bottom(inset)
                        .left(inset)
                        .right(inset)
                        .px(theme.spacing(DynamicSpacing::Base08))
                        .py(theme.spacing(DynamicSpacing::Base04))
                        .rounded(theme::sizes::RADIUS_MD)
                        .border_1()
                        .border_color(theme.hairline())
                        .bg(theme.error_surface())
                        .text_color(theme.error())
                        .text_size(LabelSize::Small.rems())
                        .child(error),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_hierarchies_produce_valid_screen_coordinates() {
        let frame=android_frames(r#"<hierarchy rotation="0"><node bounds="[12,6][42,55]"/></hierarchy>UI hierarchy dumped to /dev/tty"#).unwrap()[0];
        assert_eq!(
            (frame.x, frame.y, frame.width, frame.height),
            (12., 6., 30., 49.)
        );
        let mut frames = Vec::new();
        ios_frames(
            &serde_json::json!([{"children":[{"frame":{"x":1,"y":2,"width":3,"height":4}}]}]),
            &mut frames,
        );
        assert_eq!(frames.len(), 1);
    }
}
