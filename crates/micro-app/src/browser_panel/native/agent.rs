use std::{cell::RefCell, path::Path};

use block2::RcBlock;
use micro_runtime::browser_tool::BrowserAction;
use objc2::{runtime::AnyObject, DefinedClass, MainThreadMarker};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
};
use objc2_foundation::{NSDictionary, NSError, NSString};
use objc2_web_kit::WKContentWorld;
use tokio::sync::oneshot;
use url::Url;

use super::NativeBrowser;
use crate::settings::ColorScheme;

impl NativeBrowser {
    pub(in crate::browser_panel) fn set_page_preferences(
        &self,
        zoom: u16,
        appearance: ColorScheme,
    ) {
        unsafe { self.view.setPageZoom(f64::from(zoom) / 100.) };
        let appearance = match appearance {
            ColorScheme::System => None,
            ColorScheme::Light => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }),
            ColorScheme::Dark => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }),
        };
        self.view.setAppearance(appearance.as_deref());
    }

    pub(in crate::browser_panel) fn agent_page_url(&self, root: &Path) -> Option<Url> {
        let url = unsafe { self.view.URL() }?.absoluteString()?;
        let url = Url::parse(&url.to_string()).ok()?;
        if !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let allowed = match url.scheme() {
            "http" | "https" => true,
            "file" => {
                let mut document = url.clone();
                document.set_fragment(None);
                let path = document.to_file_path().ok()?.canonicalize().ok()?;
                let root = root.canonicalize().ok()?;
                path.starts_with(root)
                    && self
                        .delegate
                        .ivars()
                        .local_pages
                        .borrow()
                        .contains(document.as_str())
            }
            _ => false,
        };
        allowed.then_some(url)
    }

    pub(in crate::browser_panel) fn agent_action(
        &self,
        action: &BrowserAction,
        url: &Url,
    ) -> Result<oneshot::Receiver<Result<String, String>>, String> {
        let marker = MainThreadMarker::new().ok_or("The browser is unavailable.")?;
        let world = unsafe {
            WKContentWorld::worldWithName(&NSString::from_str("Micro Browser Actions"), marker)
        };
        let payload = serde_json::json!({ "action": action, "url": url.as_str() }).to_string();
        let key = NSString::from_str("request");
        let value = NSString::from_str(&payload);
        let arguments = NSDictionary::<NSString, AnyObject>::from_slices(&[&*key], &[&*value]);
        let (sender, receiver) = oneshot::channel();
        let sender = RefCell::new(Some(sender));
        let reply = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let result = if let Some(error) = unsafe { error.as_ref() } {
                Err(error.localizedDescription().to_string())
            } else {
                unsafe { value.as_ref() }
                    .and_then(|value| value.downcast_ref::<NSString>())
                    .map(ToString::to_string)
                    .ok_or_else(|| "The browser returned no result.".to_string())
                    .and_then(|text| {
                        if text.len() > 40_000 {
                            return Err("The browser result was too large.".into());
                        }
                        let result: serde_json::Value = serde_json::from_str(&text)
                            .map_err(|_| "The browser returned an invalid result.".to_string())?;
                        if let Some(error) = result.get("error").and_then(serde_json::Value::as_str)
                        {
                            Err(error.to_owned())
                        } else {
                            Ok(text)
                        }
                    })
            };
            // WebKit can invoke completion after the thread has closed or timed out.
            if let Some(sender) = sender.borrow_mut().take() {
                let _ = sender.send(result);
            }
        });
        unsafe {
            self.view
                .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(include_str!("agent.js")),
                    Some(&arguments),
                    None,
                    &world,
                    Some(&reply),
                );
        }
        Ok(receiver)
    }
}
