use std::cell::RefCell;
use std::collections::HashSet;

use block2::{DynBlock, RcBlock};
use gpui::{Bounds, Pixels, Window};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_foundation::{
    NSDictionary, NSError, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    NSURLRequest, NSURL,
};
use objc2_web_kit::{
    WKContentWorld, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationType, WKSnapshotConfiguration, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use url::Url;

use super::{BrowserUpdate, CaptureDestination};
use crate::settings::BrowserProfile;

mod agent;

struct DelegateState {
    events: async_channel::Sender<BrowserUpdate>,
    local_pages: RefCell<HashSet<String>>,
    pending_local_page: RefCell<Option<String>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MicroBrowserNavigationDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateState]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    #[allow(non_snake_case)]
    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        unsafe fn webView_decidePolicyForNavigationAction_decisionHandler(
            &self,
            view: &WKWebView,
            action: &WKNavigationAction,
            handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let request = unsafe { action.request() };
            let url = request
                .URL()
                .and_then(|url| url.absoluteString())
                .and_then(|url| Url::parse(&url.to_string()).ok());
            let permitted = url.as_ref().is_some_and(|url| match url.scheme() {
                "http" | "https" => url.username().is_empty() && url.password().is_none(),
                "file" => {
                    let mut requested = url.clone();
                    requested.set_fragment(None);
                    let pending = self.ivars().pending_local_page.borrow_mut().take();
                    let known = self
                        .ivars()
                        .local_pages
                        .borrow()
                        .contains(requested.as_str());
                    let from_local = unsafe { action.sourceFrame() }
                        .and_then(|frame| unsafe { frame.request() }.URL())
                        .and_then(|source| source.scheme())
                        .is_some_and(|scheme| scheme.to_string() == "file");
                    pending.as_deref() == Some(requested.as_str())
                        || (known
                            && (from_local
                                || unsafe { action.navigationType() }
                                    == WKNavigationType::BackForward))
                }
                "about" => url.as_str() == "about:blank",
                _ => false,
            });
            if !permitted {
                handler.call((WKNavigationActionPolicy::Cancel,));
            } else if unsafe { action.targetFrame() }.is_none() {
                handler.call((WKNavigationActionPolicy::Cancel,));
                if url.is_some_and(|url| matches!(url.scheme(), "http" | "https")) {
                    unsafe { view.loadRequest(&request) };
                }
            } else {
                handler.call((WKNavigationActionPolicy::Allow,));
            }
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        unsafe fn webView_didStartProvisionalNavigation(
            &self,
            view: &WKWebView,
            _: Option<&WKNavigation>,
        ) {
            self.navigation(view, None);
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        unsafe fn webView_didCommitNavigation(&self, view: &WKWebView, _: Option<&WKNavigation>) {
            self.navigation(view, None);
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        unsafe fn webView_didFinishNavigation(&self, view: &WKWebView, _: Option<&WKNavigation>) {
            self.navigation(view, None);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        unsafe fn webView_didFailProvisionalNavigation_withError(
            &self,
            view: &WKWebView,
            _: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.fail(view, error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        unsafe fn webView_didFailNavigation_withError(
            &self,
            view: &WKWebView,
            _: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.fail(view, error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        unsafe fn webViewWebContentProcessDidTerminate(&self, view: &WKWebView) {
            self.navigation(
                view,
                Some("The web content process stopped. Reload this page.".into()),
            );
        }
    }
);

impl Delegate {
    fn new(
        events: async_channel::Sender<BrowserUpdate>,
        marker: MainThreadMarker,
    ) -> Retained<Self> {
        let delegate = marker.alloc::<Self>().set_ivars(DelegateState {
            events,
            local_pages: RefCell::new(HashSet::new()),
            pending_local_page: RefCell::new(None),
        });
        unsafe { msg_send![super(delegate), init] }
    }

    fn fail(&self, view: &WKWebView, error: &NSError) {
        let message = (error.code() != -999).then(|| error.localizedDescription().to_string());
        self.navigation(view, message);
    }

    fn navigation(&self, view: &WKWebView, error: Option<String>) {
        let update = BrowserUpdate::Navigation {
            url: unsafe { view.URL() }
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string()),
            title: unsafe { view.title() }.map(|title| title.to_string()),
            loading: unsafe { view.isLoading() },
            back: unsafe { view.canGoBack() },
            forward: unsafe { view.canGoForward() },
            error,
        };
        let _ = self.ivars().events.try_send(update);
    }
}

pub(super) struct NativeBrowser {
    view: Retained<WKWebView>,
    delegate: Retained<Delegate>,
    content_world: Retained<WKContentWorld>,
}

impl NativeBrowser {
    pub(super) fn new(
        events: async_channel::Sender<BrowserUpdate>,
        profile: BrowserProfile,
    ) -> Option<Self> {
        let marker = MainThreadMarker::new()?;
        let configuration = unsafe { WKWebViewConfiguration::new(marker) };
        let cookies = unsafe {
            match profile {
                BrowserProfile::Temporary => WKWebsiteDataStore::nonPersistentDataStore(marker),
                BrowserProfile::Persistent => WKWebsiteDataStore::defaultDataStore(marker),
            }
        };
        unsafe { configuration.setWebsiteDataStore(&cookies) };
        let view = unsafe {
            WKWebView::initWithFrame_configuration(
                marker.alloc(),
                NSRect::new(NSPoint::new(0., 0.), NSSize::new(1., 1.)),
                &configuration,
            )
        };
        let delegate = Delegate::new(events, marker);
        unsafe {
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setAllowsBackForwardNavigationGestures(true);
        }
        if view.respondsToSelector(objc2::sel!(setInspectable:)) {
            unsafe { view.setInspectable(true) };
        }
        let content_world = unsafe {
            WKContentWorld::worldWithName(&NSString::from_str("Micro Element Picker"), marker)
        };
        Some(Self {
            view,
            delegate,
            content_world,
        })
    }

    pub(super) fn mount(&self, window: &Window, bounds: Bounds<Pixels>) {
        crate::native_view::mount_native_view(&self.view, window, bounds);
    }

    pub(super) fn hide(&self) {
        crate::native_view::hide_native_view(&self.view);
    }

    pub(super) fn navigate(&self, url: &Url) -> bool {
        let Some(address) = NSURL::URLWithString(&NSString::from_str(url.as_str())) else {
            return false;
        };
        if url.scheme() == "file" {
            let mut allowed = url.clone();
            allowed.set_fragment(None);
            self.delegate
                .ivars()
                .local_pages
                .borrow_mut()
                .insert(allowed.to_string());
            self.delegate
                .ivars()
                .pending_local_page
                .replace(Some(allowed.to_string()));
            unsafe {
                self.view
                    .loadFileURL_allowingReadAccessToURL(&address, &address)
            }
            .is_some()
        } else {
            unsafe {
                self.view
                    .loadRequest(&NSURLRequest::requestWithURL(&address))
            }
            .is_some()
        }
    }

    pub(super) fn back(&self) {
        unsafe { self.view.goBack() };
    }

    pub(super) fn forward(&self) {
        unsafe { self.view.goForward() };
    }

    pub(super) fn reload(&self) {
        unsafe { self.view.reloadFromOrigin() };
    }

    pub(super) fn stop(&self) {
        unsafe { self.view.stopLoading() };
        self.delegate.navigation(&self.view, None);
    }

    pub(super) fn title(&self) -> Option<String> {
        unsafe { self.view.title() }
            .map(|title| title.to_string())
            .filter(|title| !title.is_empty())
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_identity(&self) -> usize {
        Retained::as_ptr(&self.view) as usize
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_window_level(&self) -> Option<isize> {
        self.view.window().map(|window| window.level())
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn mounted(&self) -> bool {
        !self.view.isHidden() && unsafe { self.view.superview() }.is_some()
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn viewport(&self) -> Option<[f64; 4]> {
        let host = unsafe { self.view.superview() }?;
        let frame = self.view.frame();
        let top = if host.isFlipped() {
            frame.origin.y
        } else {
            host.bounds().size.height - frame.origin.y - frame.size.height
        };
        Some([frame.origin.x, top, frame.size.width, frame.size.height])
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn dispatch_test_click(&self, x: f64, y: f64) -> anyhow::Result<()> {
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

        let window = self
            .view
            .window()
            .ok_or_else(|| anyhow::anyhow!("Browser is not attached to a window"))?;
        let y = if self.view.isFlipped() {
            y
        } else {
            self.view.bounds().size.height - y
        };
        let point = self.view.convertPoint_toView(NSPoint::new(x, y), None);
        for event_type in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                event_type, point, NSEventModifierFlags::empty(), 0., window.windowNumber(), None, 0, 1, 1.,
            ).ok_or_else(|| anyhow::anyhow!("Could not create AppKit mouse event"))?;
            window.sendEvent(&event);
        }
        Ok(())
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn dispatch_test_text(&self, text: &str) -> anyhow::Result<()> {
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

        let window = self
            .view
            .window()
            .ok_or_else(|| anyhow::anyhow!("Browser is not attached to a window"))?;
        for character in text.chars() {
            let character = NSString::from_str(&character.to_string());
            for event_type in [NSEventType::KeyDown, NSEventType::KeyUp] {
                let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    event_type, NSPoint::new(0., 0.), NSEventModifierFlags::empty(), 0., window.windowNumber(), None,
                    &character, &character, false, 0,
                ).ok_or_else(|| anyhow::anyhow!("Could not create AppKit key event"))?;
                window.sendEvent(&event);
            }
        }
        Ok(())
    }

    pub(super) fn pick(&self) {
        let events = self.delegate.ivars().events.clone();
        let reply = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let result = if let Some(error) = unsafe { error.as_ref() } {
                Err(error.localizedDescription().to_string())
            } else {
                Ok(unsafe { value.as_ref() }
                    .and_then(|value| value.downcast_ref::<NSString>())
                    .map(ToString::to_string))
            };
            let _ = events.try_send(BrowserUpdate::Selection(result));
        });
        unsafe {
            self.view
                .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(include_str!("pick.js")),
                    None,
                    None,
                    &self.content_world,
                    Some(&reply),
                );
        }
    }

    pub(super) fn cancel_pick(&self) {
        unsafe {
            self.view
                .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str("globalThis.microCancelPick?.()"),
                    None,
                    &self.content_world,
                    None,
                );
        }
    }

    pub(super) fn capture(&self) {
        self.capture_image(CaptureDestination::Save);
    }

    pub(super) fn capture_recording_frame(&self, id: u64) {
        self.capture_image(CaptureDestination::Recording(id));
    }

    pub(super) fn capture_for_draft(&self, text: String) {
        self.capture_image(CaptureDestination::Draft(text));
    }

    fn capture_image(&self, destination: CaptureDestination) {
        let recording = matches!(destination, CaptureDestination::Recording(_));
        let events = self.delegate.ivars().events.clone();
        let reply = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let result = if let Some(error) = unsafe { error.as_ref() } {
                Err(error.localizedDescription().to_string())
            } else {
                let png = unsafe { image.as_ref() }.and_then(png_bytes);
                png.ok_or_else(|| "WebKit did not return a screenshot".to_string())
            };
            let update = match &destination {
                CaptureDestination::Recording(id) => {
                    BrowserUpdate::RecordingFrame { id: *id, result }
                }
                CaptureDestination::Save => BrowserUpdate::Capture(result),
                CaptureDestination::Draft(text) => BrowserUpdate::DraftCapture {
                    text: text.clone(),
                    result,
                },
            };
            let _ = events.try_send(update);
        });
        let config = recording
            .then(|| {
                let marker = MainThreadMarker::new()?;
                let config = unsafe { WKSnapshotConfiguration::new(marker) };
                let width = self.view.bounds().size.width.clamp(1., 768.);
                unsafe {
                    config.setSnapshotWidth(Some(&objc2_foundation::NSNumber::numberWithDouble(
                        width,
                    )));
                }
                Some(config)
            })
            .flatten();
        unsafe {
            self.view
                .takeSnapshotWithConfiguration_completionHandler(config.as_deref(), &reply)
        };
    }
}

impl Drop for NativeBrowser {
    fn drop(&mut self) {
        self.view.removeFromSuperview();
    }
}

fn png_bytes(image: &NSImage) -> Option<Vec<u8>> {
    let marker = MainThreadMarker::new()?;
    let tiff = image.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::initWithData(marker.alloc(), &tiff)?;
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}
