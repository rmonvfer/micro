mod native;

use std::{rc::Rc, sync::Arc};

use gpui::{canvas, div, prelude::*, Context, Image, Render, Task, Window};
use micro_device::device::{self, Device};

use super::theme::ActiveThemeExt;
use native::{NativeInput, NativeViewport};

struct Frame {
    image: Arc<Image>,
    size: (u32, u32),
    input_size: Option<(u32, u32)>,
}

pub(super) struct DeviceViewport {
    device: Option<Device>,
    frame: Option<Frame>,
    view: Option<Rc<NativeViewport>>,
    sender: async_channel::Sender<NativeInput>,
    _events: Task<()>,
    generation: u64,
    configured_size: Option<(u32, u32)>,
    visible: bool,
    keyboard: bool,
    hinge: Option<f32>,
    pointer: Option<device::DevicePointer>,
    pointer_start: Option<(u32, u32)>,
}

pub(super) struct DeviceInputEvent(pub String);
impl gpui::EventEmitter<DeviceInputEvent> for DeviceViewport {}

impl DeviceViewport {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let (sender, events) = async_channel::bounded(64);
        let task = cx.spawn(async move |entity, cx| {
            while let Ok(event) = events.recv().await {
                if entity
                    .update(cx, |panel, cx| panel.event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            device: None,
            frame: None,
            view: None,
            sender,
            _events: task,
            generation: 0,
            configured_size: None,
            visible: false,
            keyboard: false,
            hinge: None,
            pointer: None,
            pointer_start: None,
        }
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_status(&self) -> serde_json::Value {
        serde_json::json!({"ready":self.view.is_some(), "visible":self.visible, "has_frame":self.frame.is_some(), "native":self.view.as_ref().map(|view| view.debug_status())})
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_gesture(&self, start: (f64, f64), end: (f64, f64)) -> bool {
        self.visible
            && self
                .view
                .as_ref()
                .is_some_and(|view| view.test_gesture(start, end))
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_pointer(&self, phase: i32, point: (f64, f64)) -> bool {
        self.visible
            && self
                .view
                .as_ref()
                .is_some_and(|view| view.test_pointer(phase, point))
    }

    pub(super) fn set_device(&mut self, device: Option<Device>, cx: &mut Context<Self>) {
        if self.device == device {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.device = device;
        self.frame = None;
        self.configured_size = None;
        self.keyboard = false;
        self.hinge = None;
        self.configure();
        cx.notify();
    }

    fn profile(&self) -> i32 {
        let Some(device) = &self.device else { return 0 };
        match device.frame_model {
            micro_device::device::FrameModel::Generic => {
                let name = device.name.to_lowercase();
                let tablet = name.contains("ipad")
                    || name.contains("tablet")
                    || (!name.contains("phone")
                        && self.frame.as_ref().is_some_and(|frame| {
                            let (w, h) = frame.size;
                            f64::from(w.min(h)) / f64::from(w.max(h).max(1)) >= 0.6
                        }));
                match (&device.platform, tablet) {
                    (micro_device::device::Platform::Android, false) => 0,
                    (micro_device::device::Platform::Android, true) => 5,
                    (micro_device::device::Platform::Ios, false) => 6,
                    (micro_device::device::Platform::Ios, true) => 7,
                }
            }
            micro_device::device::FrameModel::IPhone18Pro => 1,
            micro_device::device::FrameModel::IPadPro13M5 => 2,
            micro_device::device::FrameModel::IPhoneDuo => 3,
            micro_device::device::FrameModel::IPhone18ProMax => 4,
        }
    }

    fn configure(&mut self) {
        let Some(view) = &self.view else { return };
        let size = self
            .frame
            .as_ref()
            .map(|frame| frame.size)
            .unwrap_or((1, 2));
        let aspect = f64::from(size.0) / f64::from(size.1.max(1));
        view.configure(aspect, self.generation, self.profile());
        view.set_keyboard(self.keyboard);
        if let Some(angle) = self.hinge {
            view.set_hinge(f64::from(angle));
        }
        if let Some(frame) = &self.frame {
            view.set_frame(&frame.image);
        }
        self.configured_size = Some(size);
    }

    pub(super) fn set_hinge(&mut self, angle: Option<f32>, _: &mut Context<Self>) {
        self.hinge = angle.filter(|angle| angle.is_finite() && (0. ..=180.).contains(angle));
        if let (Some(view), Some(angle)) = (&self.view, self.hinge) {
            view.set_hinge(f64::from(angle));
        }
    }

    pub(super) fn set_frame(
        &mut self,
        image: &Arc<Image>,
        size: (u32, u32),
        input_size: Option<(u32, u32)>,
        _: &mut Context<Self>,
    ) {
        if self.frame.as_ref().is_some_and(|frame| {
            Arc::ptr_eq(&frame.image, image) && frame.size == size && frame.input_size == input_size
        }) {
            return;
        }
        self.frame = Some(Frame {
            image: image.clone(),
            size,
            input_size,
        });
        if self.configured_size != Some(size) {
            self.configure();
        } else if let Some(view) = &self.view {
            view.set_frame(image);
        }
    }

    pub(super) fn hide(&mut self) {
        if self.pointer_start.take().is_some()
            && let Some(pointer) = &self.pointer
        {
            pointer.release();
        }
        self.visible = false;
        if let Some(view) = &self.view {
            view.set_hidden(true);
        }
    }

    pub(super) fn reset_pose(&self) {
        if let Some(view) = &self.view {
            view.reset();
        }
    }

    pub(super) fn set_keyboard(&mut self, attached: bool) {
        self.keyboard = attached;
        if let Some(view) = &self.view {
            view.set_keyboard(attached);
        }
    }

    pub(super) fn set_pointer(&mut self, pointer: Option<device::DevicePointer>) {
        self.pointer = pointer;
        self.pointer_start = None;
    }

    fn event(&mut self, event: NativeInput, cx: &mut Context<Self>) {
        match event {
            NativeInput::Pointer {
                generation,
                phase,
                point,
            } if generation == self.generation => {
                if !self.visible {
                    return;
                }
                let Some(size) = self.frame.as_ref().and_then(|frame| frame.input_size) else {
                    return;
                };
                let Some(point) = pixel(point, size) else {
                    return;
                };
                if let Some(pointer) = &self.pointer {
                    pointer.send(phase, point.0, point.1);
                }
                if phase == device::PointerPhase::Down {
                    self.pointer_start = Some(point);
                }
                if phase == device::PointerPhase::Up
                    && let Some(start) = self.pointer_start.take()
                    && self
                        .device
                        .as_ref()
                        .is_some_and(|device| device.platform == device::Platform::Ios)
                {
                    let summary = if start.0.abs_diff(point.0) + start.1.abs_diff(point.1) < 8 {
                        format!("Tap {}, {}", point.0, point.1)
                    } else {
                        format!("Drag {}, {} → {}, {}", start.0, start.1, point.0, point.1)
                    };
                    cx.emit(DeviceInputEvent(summary));
                }
            }
            NativeInput::Key {
                generation,
                key,
                text,
            } if generation == self.generation => {
                if self.visible
                    && self
                        .device
                        .as_ref()
                        .is_some_and(|device| device.platform == device::Platform::Ios)
                {
                    cx.emit(DeviceInputEvent(if text.is_some() {
                        "Type text".into()
                    } else {
                        format!("Key {key}")
                    }));
                }
                self.input(cx, move |device| {
                    device::keyboard(device, &key, text.as_deref())
                });
            }
            _ => {}
        }
    }

    fn input(
        &self,
        cx: &mut Context<Self>,
        command: impl FnOnce(&Device) -> Result<(), String> + Send + 'static,
    ) {
        let Some(device) = self.device.as_ref().filter(|_| self.visible).cloned() else {
            return;
        };
        let id = device.routing_key();
        let operation = cx
            .background_executor()
            .spawn(async move { command(&device) });
        cx.spawn(async move |entity, cx| {
            if let Err(message) = operation.await {
                let _ = entity.update(cx, |panel, cx| {
                    if panel
                        .device
                        .as_ref()
                        .is_some_and(|device| device.routing_key() == id)
                    {
                        crate::toast::error("Device input failed", message, cx);
                    }
                });
            }
        })
        .detach();
    }
}

fn pixel(point: (f64, f64), (width, height): (u32, u32)) -> Option<(u32, u32)> {
    if !point.0.is_finite() || !point.1.is_finite() || width == 0 || height == 0 {
        return None;
    }
    Some((
        (point.0.clamp(0., 1.) * f64::from(width)).min(f64::from(width - 1)) as u32,
        (point.1.clamp(0., 1.) * f64::from(height)).min(f64::from(height - 1)) as u32,
    ))
}

impl Render for DeviceViewport {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.visible = true;
        if self.view.is_none() && super::native_view::host_view(window).is_some() {
            self.view = NativeViewport::new(self.sender.clone());
            self.configure();
        }
        if let Some(view) = self.view.clone() {
            canvas(
                move |bounds, window, _| view.mount(window, bounds),
                |_, _, _, _| {},
            )
            .size_full()
            .into_any_element()
        } else {
            div()
                .size_full()
                .text_color(cx.theme().text_muted)
                .child("3D requires a native graphics window.")
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_coordinates_are_clamped_and_reject_invalid_values() {
        assert_eq!(pixel((0.5, 0.25), (100, 200)), Some((50, 50)));
        assert_eq!(pixel((1., 1.), (100, 200)), Some((99, 199)));
        assert_eq!(pixel((f64::NAN, 0.), (100, 200)), None);
    }
}
