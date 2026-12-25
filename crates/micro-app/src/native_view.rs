use std::ptr::NonNull;

use gpui::{point, px, size, Bounds, Pixels, Window};
use objc2::{rc::Retained, ClassType};
use objc2_app_kit::NSView;
use objc2_foundation::NSObjectProtocol;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_web_kit::WKWebView;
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
        hide_native_view(view);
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

/// AppKit paints child views above GPUI, even above deferred GPUI overlays.
pub(crate) fn visible_browser(window: &Window) -> Option<(Retained<NSView>, Bounds<Pixels>)> {
    let host = host_view(window)?;
    // The host belongs to the current GPUI window and is accessed on the main thread.
    let host = unsafe { host.as_ref() };
    let browser = host
        .subviews()
        .iter()
        .find(|view| !view.isHidden() && view.isKindOfClass(WKWebView::class()))?;
    let frame = browser.frame();
    let top = if host.isFlipped() {
        frame.origin.y
    } else {
        host.bounds().size.height - frame.origin.y - frame.size.height
    };
    Some((
        browser,
        Bounds::new(
            point(px(frame.origin.x as f32), px(top as f32)),
            size(px(frame.size.width as f32), px(frame.size.height as f32)),
        ),
    ))
}

pub(crate) fn hide_native_view(view: &NSView) {
    if let Some(window) = view.window()
        && let Some(responder) = window.firstResponder()
        && let Ok(focused) = responder.downcast::<NSView>()
        && focused.isDescendantOf(view)
    {
        // Return keyboard input to GPUI when an overlay covers WebKit.
        let host = unsafe { view.superview() };
        window.makeFirstResponder(host.as_deref().map(|view| &**view));
    }
    view.setHidden(true);
}
