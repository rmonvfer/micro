use super::render::ASSISTANT_CONTENT_INSET;
use super::*;
use std::io::Cursor;

use crate::components::{menu_item, menu_surface, window_popover, MODAL_LAYER, MODAL_MENU};
use crate::theme::{DynamicSpacing, LabelSize};

const OUTPUT_PREVIEW_MAX_WIDTH: f32 = 440.;
const OUTPUT_PREVIEW_MAX_HEIGHT: f32 = 360.;

fn output_image_aspect(image: &Image) -> f32 {
    image::ImageReader::new(Cursor::new(&image.bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok())
        .filter(|&(width, height)| width > 0 && height > 0)
        .map_or(1., |(width, height)| width as f32 / height as f32)
}

pub(super) struct ImageGallery {
    images: Vec<Arc<Image>>,
    pub(super) index: usize,
    return_focus: Option<FocusHandle>,
    pub(super) actions_at: Option<Point<Pixels>>,
}

impl ThreadView {
    pub(super) fn render_output_images(
        &self,
        kind: &'static str,
        entry: usize,
        images: Vec<Arc<Image>>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let images = Rc::new(images);
        div()
            .flex()
            .flex_wrap()
            .min_w_0()
            .px(theme.spacing(ASSISTANT_CONTENT_INSET))
            .gap(theme.spacing(DynamicSpacing::Base08))
            .children((0..images.len()).map(|index| {
                self.render_output_image(kind, entry, images.clone(), index, theme, cx)
            }))
            .into_any_element()
    }

    pub(super) fn render_output_image(
        &self,
        kind: &'static str,
        entry: usize,
        images: Rc<Vec<Arc<Image>>>,
        index: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let image = images[index].clone();
        let aspect = output_image_aspect(&image);
        let focus = theme.border_focused;
        div()
            .id(SharedString::from(format!("{kind}-{entry}-{index}")))
            .debug_selector(move || format!("{kind}-{entry}-{index}"))
            .role(gpui::Role::Button)
            .aria_label(format!("Open image {} of {}", index + 1, images.len()))
            .tab_index(0)
            .cursor_pointer()
            .relative()
            .w(px(
                OUTPUT_PREVIEW_MAX_WIDTH.min(OUTPUT_PREVIEW_MAX_HEIGHT * aspect)
            ))
            .max_w_full()
            .min_w_0()
            .aspect_ratio(aspect)
            .rounded(theme::sizes::RADIUS_MD)
            .border_1()
            .border_color(theme.hairline())
            .focus_visible(move |style| style.border_color(focus))
            .bg(theme.code_background())
            .overflow_hidden()
            .child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .aspect_ratio(aspect)
                    .object_fit(ObjectFit::Contain),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_image_gallery(images.as_ref().clone(), index, window, cx);
            }))
            .into_any_element()
    }

    pub(crate) fn image_gallery_open(&self) -> bool {
        self.image_gallery.is_some()
    }

    pub(super) fn open_image_gallery(
        &mut self,
        images: Vec<Arc<Image>>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.image_gallery = Some(ImageGallery {
            images,
            index,
            return_focus: window.focused(cx),
            actions_at: None,
        });
        window.focus(&self.image_gallery_focus, cx);
        cx.emit(ThreadViewEvent::ImageGalleryVisibilityChanged);
        cx.notify();
    }

    fn close_image_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(gallery) = self.image_gallery.take() {
            if let Some(focus) = gallery.return_focus {
                window.focus(&focus, cx);
            }
            cx.emit(ThreadViewEvent::ImageGalleryVisibilityChanged);
            cx.notify();
        }
    }

    fn step_image_gallery(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(gallery) = &mut self.image_gallery {
            gallery.index =
                (gallery.index as isize + delta).rem_euclid(gallery.images.len() as isize) as usize;
            cx.notify();
        }
    }

    fn save_gallery_image(&self, image: Arc<Image>, cx: &mut Context<Self>) {
        let name = format!("image.{}", image.format.extension());
        let choice = cx.prompt_for_new_path(&self.thread.read(cx).cwd(), Some(&name));
        cx.spawn(async move |_, cx| {
            let Ok(result) = choice.await else { return };
            let result = match result {
                Ok(Some(path)) => {
                    cx.background_executor()
                        .spawn(async move {
                            std::fs::write(path, &image.bytes).map_err(anyhow::Error::from)
                        })
                        .await
                }
                Ok(None) => return,
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                cx.update(|cx| crate::toast::error("Could not save image", error.to_string(), cx));
            }
        })
        .detach();
    }

    fn gallery_actions(&mut self, position: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if let Some(gallery) = &mut self.image_gallery {
            gallery.actions_at = position;
            cx.notify();
        }
    }

    pub(super) fn render_image_gallery(
        &self,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let gallery = self.image_gallery.as_ref()?;
        let image = gallery.images[gallery.index].clone();
        let size = window.viewport_size();
        let top = theme::title_bar_height_at_rem(theme.ui_rem_size);
        let actions = gallery.actions_at.map(|position| {
            let save = image.clone();
            let copy = image.clone();
            let menu = menu_surface(theme)
                .id("gallery-actions")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.gallery_actions(None, cx)))
                .child(
                    menu_item("gallery-save", "download", "Save image", theme)
                        .debug_selector(|| "gallery-save".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.gallery_actions(None, cx);
                            this.save_gallery_image(save.clone(), cx);
                        })),
                )
                .child(
                    menu_item("gallery-copy", "copy", "Copy image", theme).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.gallery_actions(None, cx);
                            cx.write_to_clipboard(ClipboardItem::new_image(&copy));
                        },
                    )),
                );
            deferred(window_popover(
                gpui::Anchor::TopLeft,
                Some(position),
                px(0.),
                menu,
            ))
            .with_priority(MODAL_MENU)
        });
        let multiple = gallery.images.len() > 1;
        let attach = image.clone();
        let editable = self.thread.read(cx).state.delegated_by.is_none();
        let content = div()
            .id("image-gallery")
            .role(gpui::Role::Dialog)
            .aria_label("Image viewer")
            .debug_selector(|| "image-gallery".into())
            .track_focus(&self.image_gallery_focus)
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .w(size.width)
            .h((size.height - top).max(px(0.)))
            .bg(gpui::hsla(0., 0., 0., 0.75))
            .flex()
            .flex_col()
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.close_image_gallery(window, cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape"
                        if this
                            .image_gallery
                            .as_ref()
                            .is_some_and(|gallery| gallery.actions_at.is_some()) =>
                    {
                        this.gallery_actions(None, cx)
                    }
                    "escape" => this.close_image_gallery(window, cx),
                    "left" => this.step_image_gallery(-1, cx),
                    "right" => this.step_image_gallery(1, cx),
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .p(theme.spacing(DynamicSpacing::Base12))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        icon_button("gallery-close", "x", theme)
                            .bg(theme.surface)
                            .tooltip(tooltip("Close"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_image_gallery(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(theme.spacing(DynamicSpacing::Base16))
                    .px(theme.spacing(DynamicSpacing::Base20))
                    .when(multiple, |row| {
                        row.child(
                            icon_button("gallery-previous", "chevron-left", theme)
                                .bg(theme.surface)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.step_image_gallery(-1, cx)
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .id("expanded-image")
                                    .debug_selector(|| "expanded-image".into())
                                    .size_full()
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.gallery_actions(Some(event.position), cx);
                                        }),
                                    )
                                    .child(img(image).size_full().object_fit(ObjectFit::Contain)),
                            ),
                    )
                    .when(multiple, |row| {
                        row.child(
                            icon_button("gallery-next", "chevron-right", theme)
                                .bg(theme.surface)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.step_image_gallery(1, cx)
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .py(theme.spacing(DynamicSpacing::Base12))
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .text_size(LabelSize::Small.rems())
                    .text_color(gpui::white())
                    .child(if multiple {
                        format!("Image ({}/{})", gallery.index + 1, gallery.images.len())
                    } else {
                        "Image".into()
                    })
                    .when(editable, |bar| {
                        bar.child(
                            icon_button("gallery-attach", "message-square-plus", theme)
                                .bg(theme.surface)
                                .tooltip(tooltip("Add to chat"))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_image(
                                        attach.bytes.clone(),
                                        attach.format.mime_type(),
                                        cx,
                                    );
                                    this.close_image_gallery(window, cx);
                                })),
                        )
                    }),
            );
        let overlay = deferred(
            gpui::anchored().position(point(px(0.), px(0.))).child(
                div()
                    .occlude()
                    .w(size.width)
                    .h(size.height)
                    .pt(top)
                    .child(content),
            ),
        )
        .with_priority(MODAL_LAYER);
        Some(
            div()
                .absolute()
                .child(overlay)
                .children(actions)
                .into_any_element(),
        )
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{
        engine::{History, HistoryItem},
        store::ThreadState,
        transcript::Transcript,
    };
    use gpui::{size, Modifiers, TestAppContext};
    use micro_types::{ContentBlock, Message};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(width, height)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn output_image_aspect_follows_the_encoded_dimensions() {
        let square = Image::from_bytes(ImageFormat::Png, png(16, 16));
        let landscape = Image::from_bytes(ImageFormat::Png, png(256, 96));
        let portrait = Image::from_bytes(ImageFormat::Png, png(96, 256));
        assert_eq!(output_image_aspect(&square), 1.);
        assert_eq!(output_image_aspect(&landscape), 256. / 96.);
        assert_eq!(output_image_aspect(&portrait), 96. / 256.);
    }

    #[test]
    fn restored_tool_image_opens_the_gallery_in_zen() {
        let project = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.tool_call_visibility = ToolCallVisibility::Zen;
                settings.expand_tools = false;
            });
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (_, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let mut thread = Thread::new(project.path().to_owned(), ThreadState::new("Image", None));
                thread.transcript = Transcript::from_session(&History(vec![
                    HistoryItem::Message(Message::User {
                        content: vec![ContentBlock::text("Show image")],
                        timestamp: 0,
                    }),
                    HistoryItem::Message(Message::ToolResult {
                        tool_call_id: "read".to_owned(),
                        tool_name: "read".to_owned(),
                        content: vec![ContentBlock::Image {
                            data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==".into(),
                            mime_type: "image/png".into(),
                        }],
                        is_error: false,
                        timestamp: 1,
                        nested_calls: None,
                        usage: None,
                    }),
                ], Default::default()));
                thread
            });
            ThreadView::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(680.), px(680.)));
        cx.run_until_parked();

        let preview = cx.debug_bounds("tool-image-1-0").unwrap();
        assert!((preview.size.width - preview.size.height).abs() <= px(1.));
        assert!(preview.size.height <= px(OUTPUT_PREVIEW_MAX_HEIGHT));
        cx.simulate_click(preview.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("expanded-image").is_some());
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("image-gallery").is_none());
    }
}
