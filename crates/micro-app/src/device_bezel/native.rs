use std::{
    ffi::{c_char, c_void, CStr},
    ptr,
    rc::Rc,
};

use gpui::{Bounds, Image, Pixels, Window};
use objc2::rc::Retained;
use objc2_app_kit::NSView;

pub(super) enum NativeInput {
    Pointer {
        generation: u64,
        phase: micro_device::device::PointerPhase,
        point: (f64, f64),
    },
    Key {
        generation: u64,
        key: String,
        text: Option<String>,
    },
}

unsafe extern "C" {
    fn micro_device_view_create(
        context: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void, u64, i32, f64, f64, f64, f64, *const c_char),
    ) -> *mut NSView;
    fn micro_device_view_configure(view: *mut NSView, aspect: f64, generation: u64, profile: i32);
    fn micro_device_view_frame(view: *mut NSView, bytes: *const u8, length: usize);
    fn micro_device_view_reset(view: *mut NSView);
    fn micro_device_view_keyboard(view: *mut NSView, attached: bool);
    fn micro_device_view_hinge(view: *mut NSView, angle: f64);
    #[cfg(feature = "dev-control")]
    fn micro_device_view_is_metal(view: *mut NSView) -> bool;
    fn micro_device_view_disconnect(view: *mut NSView);
    #[cfg(feature = "dev-control")]
    fn micro_device_view_test_gesture(
        view: *mut NSView,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    ) -> bool;
    #[cfg(feature = "dev-control")]
    fn micro_device_view_test_pointer(view: *mut NSView, phase: i32, x: f64, y: f64) -> bool;
}

unsafe extern "C" fn input(
    context: *mut c_void,
    generation: u64,
    kind: i32,
    x1: f64,
    y1: f64,
    _x2: f64,
    _y2: f64,
    text: *const c_char,
) {
    if context.is_null() {
        return;
    }
    let sender = unsafe { &*(context.cast::<async_channel::Sender<NativeInput>>()) };
    if kind != 4 && sender.len() >= 60 {
        return;
    }
    let event = match kind {
        0 | 3 | 4 => NativeInput::Pointer {
            generation,
            phase: match kind {
                0 => micro_device::device::PointerPhase::Down,
                3 => micro_device::device::PointerPhase::Move,
                _ => micro_device::device::PointerPhase::Up,
            },
            point: (x1, y1),
        },
        1 | 2 if !text.is_null() => {
            let text = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            if kind == 1 {
                NativeInput::Key {
                    generation,
                    key: text,
                    text: None,
                }
            } else {
                NativeInput::Key {
                    generation,
                    key: "text".into(),
                    text: Some(text),
                }
            }
        }
        _ => return,
    };
    let _ = sender.try_send(event);
}

pub(super) struct NativeViewport {
    view: Retained<NSView>,
    _sender: Box<async_channel::Sender<NativeInput>>,
}

impl NativeViewport {
    pub fn new(sender: async_channel::Sender<NativeInput>) -> Option<Rc<Self>> {
        let mut sender = Box::new(sender);
        let context = ptr::from_mut(&mut *sender).cast::<c_void>();
        let pointer = unsafe { micro_device_view_create(context, input) };
        let view = unsafe { Retained::from_raw(pointer) }?;
        Some(Rc::new(Self {
            view,
            _sender: sender,
        }))
    }

    pub fn configure(&self, aspect: f64, generation: u64, profile: i32) {
        unsafe {
            micro_device_view_configure(
                Retained::as_ptr(&self.view).cast_mut(),
                aspect,
                generation,
                profile,
            )
        }
    }

    pub fn set_frame(&self, image: &Image) {
        unsafe {
            micro_device_view_frame(
                Retained::as_ptr(&self.view).cast_mut(),
                image.bytes.as_ptr(),
                image.bytes.len(),
            )
        }
    }

    pub fn set_keyboard(&self, attached: bool) {
        unsafe { micro_device_view_keyboard(Retained::as_ptr(&self.view).cast_mut(), attached) }
    }

    pub fn set_hinge(&self, angle: f64) {
        unsafe { micro_device_view_hinge(Retained::as_ptr(&self.view).cast_mut(), angle) }
    }

    pub fn reset(&self) {
        unsafe { micro_device_view_reset(Retained::as_ptr(&self.view).cast_mut()) }
    }

    pub fn mount(&self, window: &Window, bounds: Bounds<Pixels>) {
        crate::native_view::mount_native_view(&self.view, window, bounds);
    }

    pub fn set_hidden(&self, hidden: bool) {
        self.view.setHidden(hidden);
    }

    #[cfg(feature = "dev-control")]
    pub fn test_gesture(&self, start: (f64, f64), end: (f64, f64)) -> bool {
        unsafe {
            micro_device_view_test_gesture(
                Retained::as_ptr(&self.view).cast_mut(),
                start.0,
                start.1,
                end.0,
                end.1,
            )
        }
    }

    #[cfg(feature = "dev-control")]
    pub fn test_pointer(&self, phase: i32, point: (f64, f64)) -> bool {
        unsafe {
            micro_device_view_test_pointer(
                Retained::as_ptr(&self.view).cast_mut(),
                phase,
                point.0,
                point.1,
            )
        }
    }

    #[cfg(feature = "dev-control")]
    pub fn debug_status(&self) -> serde_json::Value {
        let frame = self.view.frame();
        serde_json::json!({"hidden": self.view.isHidden(), "x":frame.origin.x,"y":frame.origin.y,"width":frame.size.width,"height":frame.size.height,"identity":Retained::as_ptr(&self.view) as usize,"window_level":self.view.window().map(|window| window.level()), "renderer":"SceneKit", "metal": unsafe { micro_device_view_is_metal(Retained::as_ptr(&self.view).cast_mut()) }})
    }
}

impl Drop for NativeViewport {
    fn drop(&mut self) {
        unsafe { micro_device_view_disconnect(Retained::as_ptr(&self.view).cast_mut()) }
    }
}
