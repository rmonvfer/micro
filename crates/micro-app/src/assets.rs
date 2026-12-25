use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

/// Icons and fonts compiled into the binary.
pub struct Assets;

const IMAGES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/micro_assets.rs"));

const FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/app/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/app/fonts/ibm-plex-sans/IBMPlexSans-Italic.ttf"),
    include_bytes!("../assets/app/fonts/ibm-plex-sans/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/app/fonts/ibm-plex-sans/IBMPlexSans-SemiBoldItalic.ttf"),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(IMAGES
            .iter()
            .find(|(icon_path, _)| *icon_path == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(IMAGES
            .iter()
            .filter(|(icon_path, _)| icon_path.starts_with(path))
            .map(|(icon_path, _)| SharedString::from(*icon_path))
            .collect())
    }
}

impl Assets {
    /// Whether a Lucide icon with this name is bundled.
    pub fn has_icon(name: &str) -> bool {
        let target = format!("icons/{name}.svg");
        IMAGES.iter().any(|(path, _)| *path == target)
    }
}

/// Register the bundled UI font with the text system.
pub fn load_fonts(cx: &App) {
    let fonts = FONTS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        log::warn!("failed to load bundled fonts: {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{size, DevicePixels, SvgRenderer, SvgSize};
    use std::sync::Arc;

    #[test]
    fn embedded_vectors_render_visible_pixels_at_control_size() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        let paths = Assets.list("").unwrap();
        for required in [
            "icons/lock.svg",
            "icons/eye.svg",
            "icons/shield-off.svg",
            "icons/composer-send.svg",
            "icons/list-plus.svg",
            "icons/corner-up-right.svg",
        ] {
            assert!(
                paths.iter().any(|path| path.as_ref() == required),
                "{required}"
            );
        }
        for path in paths.iter().filter(|path| path.ends_with(".svg")) {
            let data = Assets.load(path).unwrap().unwrap();
            let svg = renderer
                .parse_svg(&data)
                .unwrap_or_else(|e| panic!("{path}: {e}"));
            let image = renderer
                .render_parsed(
                    &svg,
                    SvgSize::Size(size(DevicePixels(14), DevicePixels(14))),
                )
                .unwrap();
            assert!(
                image
                    .as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[3] > 64),
                "{path} rendered empty"
            );
        }
    }
}
