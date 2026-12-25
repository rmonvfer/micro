//! Images attached to a prompt: checked, shrunk to what models accept, and
//! encoded for sending.

use std::path::Path;

use base64::Engine as _;
use micro_tools::images::{fit_image, ImageLimits, DEFAULT_MAX_BYTES};

/// An image sent along with a prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub mime_type: String,
    /// The image's bytes, base64 encoded.
    pub data: String,
}

/// The image types every provider reads.
const SUPPORTED_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];
/// The largest image read at all; anything bigger is refused rather than
/// shrunk. Smaller images whose encoding passes the 5 MB providers accept
/// are scaled down.
pub const MAX_SOURCE_BYTES: usize = 25 * 1024 * 1024;

/// The image type a file's extension names, when it is one models read.
pub fn mime_for_path(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_lowercase();
    match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Why an image could not be attached, as the composer says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejected {
    UnsupportedType,
    TooLarge { bytes: usize },
    Unshrinkable,
}

impl Rejected {
    pub fn message(&self) -> String {
        match self {
            Rejected::UnsupportedType => {
                "Only PNG, JPEG, GIF and WebP images can be attached".into()
            }
            Rejected::TooLarge { bytes } => format!(
                "Image is {}, larger than the {} limit",
                megabytes(*bytes),
                megabytes(MAX_SOURCE_BYTES)
            ),
            Rejected::Unshrinkable => "Image could not be made small enough to send".into(),
        }
    }
}

fn megabytes(bytes: usize) -> String {
    format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
}

/// Whether an image of this type and size can be attached.
pub fn check(mime_type: &str, bytes: usize) -> Result<(), Rejected> {
    if !SUPPORTED_TYPES.contains(&mime_type) {
        return Err(Rejected::UnsupportedType);
    }
    if bytes > MAX_SOURCE_BYTES {
        return Err(Rejected::TooLarge { bytes });
    }
    Ok(())
}

/// An image ready to send: encoded, and scaled down when its encoding
/// would pass what providers accept. This decodes the image, so it runs off
/// the main thread.
pub fn prepare(bytes: &[u8], mime_type: &str) -> Result<Attachment, Rejected> {
    check(mime_type, bytes.len())?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    if data.len() <= DEFAULT_MAX_BYTES {
        return Ok(Attachment {
            mime_type: mime_type.to_string(),
            data,
        });
    }
    let fitted =
        fit_image(&data, mime_type, &ImageLimits::default()).map_err(|_| Rejected::Unshrinkable)?;
    Ok(Attachment {
        mime_type: fitted.mime_type,
        data: fitted.data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_types_come_from_extensions() {
        assert_eq!(mime_for_path(Path::new("a/shot.PNG")), Some("image/png"));
        assert_eq!(mime_for_path(Path::new("photo.jpg")), Some("image/jpeg"));
        assert_eq!(mime_for_path(Path::new("photo.jpeg")), Some("image/jpeg"));
        assert_eq!(mime_for_path(Path::new("anim.gif")), Some("image/gif"));
        assert_eq!(mime_for_path(Path::new("pic.webp")), Some("image/webp"));
        assert_eq!(mime_for_path(Path::new("notes.md")), None);
        assert_eq!(mime_for_path(Path::new("Makefile")), None);
    }

    #[test]
    fn large_or_unsupported_images_are_refused() {
        assert_eq!(check("image/png", 1024), Ok(()));
        assert_eq!(check("image/png", MAX_SOURCE_BYTES), Ok(()));
        assert_eq!(
            check("image/png", MAX_SOURCE_BYTES + 1),
            Err(Rejected::TooLarge {
                bytes: MAX_SOURCE_BYTES + 1
            })
        );
        assert_eq!(check("image/tiff", 10), Err(Rejected::UnsupportedType));
        assert_eq!(
            Rejected::TooLarge {
                bytes: 30 * 1024 * 1024
            }
            .message(),
            "Image is 30.0 MB, larger than the 25.0 MB limit"
        );
    }

    #[test]
    fn small_images_are_sent_as_they_are() {
        let attachment = prepare(b"\x89PNG\r\n\x1a\n", "image/png").unwrap();
        assert_eq!(attachment.mime_type, "image/png");
        assert_eq!(attachment.data, "iVBORw0KGgo=");
        assert_eq!(
            prepare(b"GIF89a", "image/bmp"),
            Err(Rejected::UnsupportedType)
        );
    }
}
