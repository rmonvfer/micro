use super::*;
use crate::draft::DraftImage;

impl ThreadView {
    pub(crate) fn load_edit_draft(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        self.thread.update(cx, |thread, cx| {
            thread.state.draft.files = prompt.files;
            thread.state.draft.text = prompt.text.clone();
            cx.emit(ThreadEvent::StateChanged);
        });
        self.composer
            .update(cx, |composer, cx| composer.set_text(prompt.text, cx));
        for attachment in prompt.images {
            if let Some(format) = ImageFormat::from_mime_type(&attachment.mime_type)
                && let Some(bytes) =
                    crate::transcript::decode_image(&attachment.data, format.mime_type())
            {
                self.add_image(bytes.bytes.clone(), format.mime_type(), cx);
            }
        }
        self.list.set_follow_mode(FollowMode::Tail);
    }

    pub(super) fn restore_draft(&mut self, cx: &mut Context<Self>) {
        let draft = self.thread.read(cx).state.draft.clone();
        if !draft.text.is_empty() {
            self.composer
                .update(cx, |composer, cx| composer.set_text(draft.text, cx));
        }
        for image in draft.images {
            let restored = image
                .path(crate::engine::session_store(cx))
                .zip(ImageFormat::from_mime_type(&image.mime_type))
                .ok_or_else(|| "Invalid draft attachment".to_owned())
                .and_then(|(path, format)| {
                    read_image(&path, format.mime_type()).map(|bytes| (bytes, format))
                });
            match restored {
                Ok((bytes, format)) => self.prepare_image(bytes, format, Some(image), cx),
                Err(error) => {
                    self.discard_draft_image(&image, cx);
                    self.image_note = Some(error.into());
                }
            }
        }
    }

    pub(super) fn save_draft_text(&self, text: &str, cx: &mut Context<Self>) {
        if self.thread.read(cx).state.draft.text != text {
            self.thread.update(cx, |thread, cx| {
                thread.state.draft.text = text.to_owned();
                cx.emit(ThreadEvent::StateChanged);
            });
        }
    }

    pub(super) fn save_draft_image(
        &mut self,
        bytes: &[u8],
        mime_type: &str,
        cx: &mut Context<Self>,
    ) -> Option<DraftImage> {
        match DraftImage::save(crate::engine::session_store(cx), mime_type, bytes) {
            Ok(Some(image)) => {
                self.thread.update(cx, |thread, cx| {
                    thread.state.draft.images.push(image.clone());
                    cx.emit(ThreadEvent::StateChanged);
                });
                Some(image)
            }
            Ok(None) => None,
            Err(error) => {
                self.image_note =
                    Some(format!("Could not save this image in the draft: {error}").into());
                None
            }
        }
    }

    pub(super) fn discard_draft_image(&self, image: &DraftImage, cx: &mut Context<Self>) {
        self.thread.update(cx, |thread, cx| {
            thread.state.draft.images.retain(|stored| stored != image);
            cx.emit(ThreadEvent::StateChanged);
        });
        image.remove(crate::engine::session_store(cx));
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::store::ThreadState;
    use micro_session::SessionStore;

    #[test]
    fn unsent_text_and_images_survive_reopening_the_thread_and_can_be_removed() {
        let folder = tempfile::tempdir().unwrap();
        let store = SessionStore::new(folder.path());
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(folder.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(store.clone(), cx);
        });
        let (first, cx) = app.add_window_view(|window, cx| {
            let thread =
                cx.new(|_| Thread::new(folder.path().to_owned(), ThreadState::new("Draft", None)));
            ThreadView::new(thread, window, cx)
        });
        let image = crate::transcript::decode_image("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==", "image/png").unwrap();
        cx.update(|_, cx| {
            first.update(cx, |view, cx| {
                view.composer
                    .update(cx, |composer, cx| composer.set_text("  unsent\ntext", cx));
                view.add_image(image.bytes.clone(), "image/png", cx);
            })
        });
        let saved = first.read_with(cx, |view, cx| {
            serde_json::to_string(&view.thread.read(cx).state).unwrap()
        });
        let state: ThreadState = serde_json::from_str(&saved).unwrap();
        let path = state.draft.images[0].path(&store).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), image.bytes);
        assert!(!saved.contains("iVBOR"));
        let (second, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| Thread::new(folder.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.update(|_, cx| {
            second.update(cx, |view, cx| {
                assert_eq!(view.composer.read(cx).text(), "  unsent\ntext");
                assert_eq!(view.images.len(), 1);
                assert_eq!(view.images[0].preview.bytes, image.bytes);
                view.remove_image(view.images[0].id, cx);
                view.composer
                    .update(cx, |composer, cx| composer.set_text("", cx));
            })
        });
        assert!(second.read_with(cx, |view, cx| view.thread.read(cx).state.draft.is_empty()));
        assert!(!path.exists());
    }
}
