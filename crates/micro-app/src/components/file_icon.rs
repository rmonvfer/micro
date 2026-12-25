mod resolver;

use super::icon;
use crate::theme::{Appearance, IconSize, Theme};
use gpui::{percentage, prelude::*, rgb, svg, AnyElement, Hsla, Pixels, Svg, Transformation};
use resolver::{language_path, resolve, symbol_colors, token_colors, Resolution};

/// File artwork from T3 Code's PierreEntryIcon. Its SVG paths are bundled
/// separately so GPUI can apply the source theme colors at paint time.
pub fn file_icon(path: &str, size: Pixels, theme: &Theme) -> AnyElement {
    file_icon_with_mime(path, None, size, theme)
}

fn file_icon_with_mime(path: &str, mime: Option<&str>, size: Pixels, theme: &Theme) -> AnyElement {
    let resolution = resolve(path, mime);
    paint(
        resolution,
        size,
        theme,
        appearance_color((0x84848a, 0xadadb1), theme),
    )
    .into_any_element()
}

pub fn directory_icon(size: Pixels, theme: &Theme) -> AnyElement {
    icon("folder", size, theme.controls.ink).into_any_element()
}

pub fn language_icon(language: &str, size: Pixels, theme: &Theme) -> AnyElement {
    file_icon(&language_path(language), size, theme)
}

pub fn has_language_icon(language: &str) -> bool {
    resolve(&language_path(language), None).token != Some("default")
}

/// Pierre's file tree gives the disclosure arrow and the file symbol the
/// same 16-pixel slot. Entries outside the tree use the folder glyph.
pub fn tree_row_icon(path: &str, expanded: Option<bool>, theme: &Theme) -> AnyElement {
    let size = IconSize::Medium.rems().to_pixels(theme.ui_rem_size);
    if let Some(expanded) = expanded {
        return asset("file-tree-icon-chevron", size, theme.text_muted)
            .when(!expanded, |arrow| {
                arrow.with_transformation(Transformation::rotate(percentage(-0.25)))
            })
            .into_any_element();
    }
    paint(resolver::resolve_path(path), size, theme, theme.text_muted).into_any_element()
}

fn paint(resolution: Resolution, size: Pixels, theme: &Theme, fallback: Hsla) -> Svg {
    let color = symbol_colors(resolution.name)
        .or_else(|| resolution.token.and_then(token_colors))
        .map_or(fallback, |colors| appearance_color(colors, theme));
    asset(resolution.name, size, color)
}

fn appearance_color((light, dark): (u32, u32), theme: &Theme) -> Hsla {
    rgb(if theme.appearance == Appearance::Dark {
        dark
    } else {
        light
    })
    .into()
}

fn asset(name: &str, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(format!("file-icons/{name}.svg"))
        .flex_none()
        .size(size)
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use gpui::{size, AssetSource, DevicePixels, SvgRenderer, SvgSize};
    use std::sync::Arc;

    #[test]
    fn resolves_named_files_compound_extensions_and_unknown_attachments() {
        assert_eq!(resolve("src/AGENTS.md", None).name, "t3-file-icon-agents");
        assert_eq!(
            resolve("dir/app.SPEC.TSX", None).name,
            "t3-file-icon-typescript-test"
        );
        assert_eq!(resolve("docs/page.mdx.tsx", None).token, Some("markdown"));
        assert_eq!(
            resolve("src/package.json", Some("image/png")).name,
            "file-tree-builtin-npm"
        );
        assert_eq!(resolve("src/package.json", None).token, None);
        assert_eq!(resolve("photo.HEIF", None).token, Some("image"));
        assert_eq!(
            resolve("upload", Some("application/pdf")).name,
            "t3-file-icon-pdf"
        );
        assert_eq!(resolve("file.constructor", None).token, Some("default"));
        assert_eq!(
            resolve(&language_path("Dockerfile"), None).token,
            Some("docker")
        );
        assert!(has_language_icon("TypeScript"));
        assert!(!has_language_icon("unmapped"));
    }

    #[test]
    fn native_renderer_rasterizes_file_symbols_at_tree_and_markdown_sizes() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        for path in [
            "lib.rs",
            "sample.spec.js",
            "next.config.ts",
            "budget.xlsx",
            "unknown",
            "AGENTS.md",
        ] {
            let asset = format!("file-icons/{}.svg", resolve(path, None).name);
            let bytes = Assets.load(&asset).unwrap().unwrap();
            let svg = renderer.parse_svg(&bytes).unwrap();
            for side in [14, 16] {
                let dimensions = size(DevicePixels(side), DevicePixels(side));
                let image = renderer
                    .render_parsed(&svg, SvgSize::Size(dimensions))
                    .unwrap();
                let pixels = image.as_bytes(0).unwrap();
                assert_eq!(pixels.len(), (side * side * 4) as usize, "{asset}");
                assert!(
                    pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 64),
                    "{asset}"
                );
            }
        }
        assert_eq!(token_colors("rust"), Some((0xd47628, 0xffa359)));
        assert_eq!(
            symbol_colors("t3-file-icon-pdf"),
            Some((0xd52c36, 0xff6762))
        );
    }
}
