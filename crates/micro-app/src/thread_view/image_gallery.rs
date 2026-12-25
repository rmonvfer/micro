use super::*;
use crate::components::{menu_item, menu_surface, window_popover};

pub(super) struct ImageGallery {
    images: Vec<Arc<Image>>,
    pub(super) index: usize,
    return_focus: Option<FocusHandle>,
    pub(super) actions_at: Option<Point<Pixels>>,
}

impl ThreadView {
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
        cx.notify();
    }

    fn close_image_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(gallery) = self.image_gallery.take() {
            if let Some(focus) = gallery.return_focus {
                window.focus(&focus, cx);
            }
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
        let top = theme::TITLEBAR_HEIGHT;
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
            .with_priority(11)
        });
        let multiple = gallery.images.len() > 1;
        let attach = image.clone();
        let editable = self.thread.read(cx).state.delegated_by.is_none();
        let content = div()
            .id("image-gallery")
            .debug_selector(|| "image-gallery".into())
            .track_focus(&self.image_gallery_focus)
            .occlude()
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
                    .gap(px(8.))
                    .p(px(12.))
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
                    .gap(px(16.))
                    .px(px(20.))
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
                    .py(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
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
        let overlay = deferred(gpui::anchored().position(point(px(0.), top)).child(content))
            .with_priority(10);
        Some(
            div()
                .absolute()
                .child(overlay)
                .children(actions)
                .into_any_element(),
        )
    }
}
