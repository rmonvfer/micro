use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use std::time::Duration;

use gpui::{
    div, prelude::*, px, relative, AnyElement, App, ClipboardItem, ElementId, Pixels, SharedString,
    StyledText, Task, Window,
};

use crate::{
    components::{
        file_icon, has_language_icon, language_icon, toolbar_button, tooltip, TruncateText,
        UI_LABEL_LINE_HEIGHT,
    },
    composer_glass::ComposerGlass,
    settings::SettingsStore,
    theme::{self, Theme},
};

/// A title attribute takes precedence over a bare filename in a fence's metadata.
pub(super) fn fence_title(meta: &str) -> Option<&str> {
    let mut remaining = meta.trim_start();
    while !remaining.is_empty() {
        let (token, rest) = remaining
            .split_once(char::is_whitespace)
            .unwrap_or((remaining, ""));
        if let Some((key, unquoted)) = token.split_once('=')
            && ["title", "file", "filename"]
                .iter()
                .any(|name| key.eq_ignore_ascii_case(name))
        {
            let value = &remaining[key.len() + 1..];
            let title = match value.chars().next() {
                Some(quote @ ('"' | '\'')) => value[1..].split_once(quote).map(|(title, _)| title),
                _ => Some(unquoted),
            };
            if let Some(title) = title.filter(|title| !title.is_empty()) {
                return Some(title);
            }
        }
        remaining = rest.trim_start();
    }
    meta.split_whitespace().find(|word| {
        let Some((stem, ext)) = word.rsplit_once('.') else {
            return false;
        };
        word.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '@'))
            && stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '.' | '/' | '-'))
            && !ext.is_empty()
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

#[derive(Default)]
struct CodeBlockState {
    wrap_override: Option<bool>,
    copied: Option<Task<()>>,
    scroll: gpui::ScrollHandle,
}

#[derive(IntoElement)]
pub(super) struct MarkdownCodeBlock {
    pub id: ElementId,
    pub index: usize,
    pub language: String,
    pub title: Option<String>,
    pub code: SharedString,
    pub matches: super::TextMatches,
    pub capture: Option<ComposerGlass>,
    pub font: SharedString,
    pub text_size: Pixels,
    pub theme: Theme,
}

impl MarkdownCodeBlock {
    fn title(&self) -> AnyElement {
        let theme = &self.theme;
        let title = self.title.as_deref().unwrap_or(&self.language);
        let glyph = if self.title.is_some() {
            Some(file_icon(title, IconSize::Small.px(theme), theme))
        } else if has_language_icon(&self.language) {
            Some(language_icon(
                &self.language,
                IconSize::Small.px(theme),
                theme,
            ))
        } else {
            None
        };
        let index = self.index;
        div()
            .id("code-title")
            .debug_selector(move || format!("markdown-code-title-{index}"))
            .flex()
            .flex_1()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .min_w_0()
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(LabelSize::Small.rems())
            .line_height(UI_LABEL_LINE_HEIGHT)
            .text_color(theme.text_muted)
            .tooltip(tooltip(title.to_owned()))
            .children(glyph.map(|glyph| div().flex_none().child(glyph)))
            .child(div().min_w_0().truncate_text().child(title.to_owned()))
            .into_any_element()
    }
}

impl RenderOnce for MarkdownCodeBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| CodeBlockState::default());
        let wrapped = state
            .read(cx)
            .wrap_override
            .unwrap_or_else(|| SettingsStore::get(cx).diff_word_wrap);
        let copied = state.read(cx).copied.is_some();
        let theme = &self.theme;
        let title = self.title();
        let size = if window.viewport_size().width < px(640.) {
            ButtonSize::Medium.rems()
        } else {
            ButtonSize::Default.rems()
        };
        let index = self.index;

        let wrap_label = if wrapped {
            "Disable line wrap"
        } else {
            "Wrap lines"
        };
        let scroll = state.read(cx).scroll.clone();
        let wrap_state = state.clone();
        let wrap = toolbar_button(
            "wrap",
            "text-wrap",
            size,
            IconSize::XSmall.rems(),
            Some(wrapped),
            theme,
        )
        .aria_label(wrap_label)
        .debug_selector(move || format!("markdown-code-wrap-{index}"))
        .tooltip(tooltip(wrap_label))
        .on_click(move |_, _, cx| {
            wrap_state.update(cx, |state, cx| {
                state.wrap_override = Some(!wrapped);
                cx.notify();
            });
        });
        let (glyph, copy_label) = if copied {
            ("check", "Copied")
        } else {
            ("copy", "Copy code")
        };
        let source = self.code.clone();
        let copy = toolbar_button("copy", glyph, size, IconSize::XSmall.rems(), None, theme)
            .aria_label(copy_label)
            .debug_selector(move || format!("markdown-code-copy-{index}"))
            .tooltip(tooltip(copy_label))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(source.to_string()));
                state.update(cx, |state, cx| {
                    state.copied = Some(cx.spawn(async move |entity, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(1200))
                            .await;
                        let _ = entity.update(cx, |state, cx| {
                            state.copied = None;
                            cx.notify();
                        });
                    }));
                    cx.notify();
                });
            });
        let text = StyledText::new(self.code).with_highlights(self.matches.highlights);
        let overlay = self
            .matches
            .reveal
            .map(|reveal| reveal.overlay(&text, (!wrapped).then(|| scroll.clone())));
        let capture = self.capture.as_ref().map(|capture| capture.capture(&text));
        let code = div()
            .debug_selector(move || format!("markdown-code-text-{index}"))
            .relative()
            .when(wrapped, |code| code.w_full().min_w_0().whitespace_normal())
            .when(!wrapped, |code| code.flex_none().whitespace_nowrap())
            .font_family(self.font)
            .text_size(self.text_size)
            .line_height(relative(1.45))
            .text_color(theme.code_foreground())
            .child(text)
            .children(overlay)
            .children(capture);

        div()
            .id(self.id)
            .debug_selector(move || format!("markdown-code-block-{index}"))
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .flex_none()
            .rounded(theme::sizes::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.code_background())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .py(theme.spacing(DynamicSpacing::Base06))
                    .pr(theme.spacing(DynamicSpacing::Base06))
                    .pl(theme.spacing(DynamicSpacing::Base12))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .child(title)
                    .child(
                        div()
                            .id("code-actions")
                            .role(gpui::Role::Toolbar)
                            .aria_label("Code block actions")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base02))
                            .child(wrap)
                            .child(copy),
                    ),
            )
            .child(
                div()
                    .id("code-body")
                    .flex()
                    .min_w_0()
                    .w_full()
                    .when(wrapped, |body| body.overflow_hidden())
                    .when(!wrapped, |body| {
                        body.overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&scroll)
                    })
                    .px(theme.spacing(DynamicSpacing::Base12))
                    .py(theme.spacing(DynamicSpacing::Base08))
                    .child(code),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use crate::{
        markdown::{Markdown, MarkdownStyle},
        theme::{self, ActiveThemeExt},
    };
    #[cfg(feature = "dev-control")]
    use gpui::{size, Context, Modifiers, TestAppContext};

    #[test]
    fn fence_metadata_accepts_named_and_bare_paths() {
        for (meta, title) in [
            ("src/config.ts", Some("src/config.ts")),
            ("foo.rs FILE='src/My Project.rs'", Some("src/My Project.rs")),
            ("linenos filename=app/test.py", Some("app/test.py")),
            (r#"title="two words" line=1"#, Some("two words")),
            ("a.b title=my-snippet", Some("my-snippet")),
            ("fake-title=foo.rs ./src/app.ts", None),
            ("", None),
        ] {
            assert_eq!(fence_title(meta), title, "{meta}");
        }
    }

    #[cfg(feature = "dev-control")]
    struct CodeSamples {
        markdown: Markdown,
        text_size: Pixels,
    }

    #[cfg(feature = "dev-control")]
    impl Render for CodeSamples {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.markdown.render(
                "samples",
                cx.theme(),
                &MarkdownStyle {
                    text_size: self.text_size,
                    ..MarkdownStyle::default()
                },
            )
        }
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn native_wrap_and_copy_are_local_to_each_fence() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
        });
        let long = "long_identifier".repeat(12);
        let source = format!(
            "~~~rs title=src/a-long-filename-for-the-narrow-code-toolbar.rs\n{long}\n~~~\n\n~~~rust\n{long}\n~~~"
        );
        let (samples, cx) = app.add_window_view(|_, _| CodeSamples {
            markdown: Markdown::new(&source),
            text_size: px(16.),
        });
        cx.simulate_resize(size(px(340.), px(760.)));
        cx.run_until_parked();
        let first = cx.debug_bounds("markdown-code-block-1").unwrap();
        let second = cx.debug_bounds("markdown-code-block-2").unwrap();
        assert_eq!(first.size.height, second.size.height);
        let wrap = cx.debug_bounds("markdown-code-wrap-1").unwrap();
        let title = cx.debug_bounds("markdown-code-title-1").unwrap();
        let copy = cx.debug_bounds("markdown-code-copy-1").unwrap();
        assert!(title.right() < wrap.left() && wrap.right() < copy.left());
        assert!(copy.right() < first.right());
        cx.simulate_click(wrap.center(), Modifiers::default());
        let unwrapped = cx.debug_bounds("markdown-code-block-1").unwrap();
        assert!(
            unwrapped.size.height + px(40.) < first.size.height,
            "{unwrapped:?} vs {first:?}"
        );
        assert_eq!(
            cx.debug_bounds("markdown-code-block-2")
                .unwrap()
                .size
                .height,
            second.size.height
        );
        let copy = cx.debug_bounds("markdown-code-copy-1").unwrap();
        cx.simulate_click(copy.center(), Modifiers::default());
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some(long)
        );
        cx.update(|_, cx| {
            samples.update(cx, |samples, cx| {
                samples.markdown = Markdown::new(&format!("{source}\n\nStreaming a reply"));
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("markdown-code-block-1")
                .unwrap()
                .size
                .height,
            unwrapped.size.height
        );
        cx.update(|_, cx| {
            SettingsStore::update(cx, |settings| settings.diff_word_wrap = false);
            samples.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("markdown-code-block-2")
                .unwrap()
                .size
                .height,
            unwrapped.size.height
        );
        let wrap = cx.debug_bounds("markdown-code-wrap-1").unwrap();
        cx.simulate_click(wrap.center(), Modifiers::default());
        assert_eq!(
            cx.debug_bounds("markdown-code-block-1")
                .unwrap()
                .size
                .height,
            first.size.height
        );
        assert_eq!(
            cx.debug_bounds("markdown-code-block-2")
                .unwrap()
                .size
                .height,
            unwrapped.size.height
        );

        let before = cx.debug_bounds("markdown-code-text-2").unwrap();
        samples.update(cx, |samples, cx| {
            samples.text_size = px(20.);
            cx.notify();
        });
        cx.run_until_parked();
        let larger = cx.debug_bounds("markdown-code-text-2").unwrap();
        assert!(larger.size.height > before.size.height);
    }
}
