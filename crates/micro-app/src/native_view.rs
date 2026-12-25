use std::ptr::NonNull;

use gpui::{Bounds, Pixels, Window};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(crate) fn host_view(window: &Window) -> Option<NonNull<NSView>> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.cast()),
        _ => None,
    }
}

pub(crate) fn mount_native_view(view: &NSView, window: &Window, bounds: Bounds<Pixels>) {
    let Some(host) = host_view(window) else {
        return;
    };
    // GPUI provides the live content view for this window. All access stays on AppKit's main thread.
    let host = unsafe { host.as_ref() };
    let bounds = bounds.intersect(&window.content_mask().bounds);
    let width = f64::from(bounds.size.width);
    let height = f64::from(bounds.size.height);
    if width <= 0. || height <= 0. {
        view.setHidden(true);
        return;
    }
    let x = f64::from(bounds.origin.x);
    let top = f64::from(bounds.origin.y);
    let y = if host.isFlipped() {
        top
    } else {
        host.bounds().size.height - top - height
    };
    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
    if view.frame() != frame {
        view.setFrame(frame);
    }
    if unsafe { view.superview() }.as_deref().map(NonNull::from) != Some(NonNull::from(host)) {
        view.removeFromSuperview();
        host.addSubview(view);
    }
    view.setHidden(false);
}
