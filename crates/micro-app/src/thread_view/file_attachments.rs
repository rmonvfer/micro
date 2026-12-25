use super::*;
use crate::components::{file_icon, TruncateText, UI_LABEL_LINE_HEIGHT};
use crate::theme::{DynamicSpacing, IconSize, LabelSize};
use gpui::Div;
use micro_runtime::runtime::attachment_read::{FOLDER, PREFIX};
use micro_types::FileAttachment;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

const MAX_FILES: usize = 100;
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

struct StagedFile {
    attachment: FileAttachment,
    dir: tempfile::TempDir,
}

pub(super) enum AttachmentInput {
    Paths(Vec<PathBuf>),
    PastedText(String),
}

enum PickerItem {
    Directory(PathBuf),
    Image(Vec<u8>, &'static str),
    File(StagedFile),
}

fn stage_file(root: &Path, path: &Path) -> io::Result<StagedFile> {
    let source = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let metadata = source.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("Only regular files can be attached"));
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("Files must be 50 MiB or smaller"));
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("The file has no name"))?
        .to_string_lossy()
        .into_owned();
    stage_contents(root, name, source)
}

fn stage_contents(root: &Path, name: String, source: impl Read) -> io::Result<StagedFile> {
    let folder = root.join(FOLDER);
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&folder)?;
    if !fs::symlink_metadata(&folder)?.is_dir() {
        return Err(io::Error::other(
            "The attachment folder must be a real directory",
        ));
    }
    let folder = folder.canonicalize()?;
    let dir = tempfile::Builder::new()
        .prefix(PREFIX)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(folder)?;
    let mut filename = "attachment".to_owned();
    if let Some(extension) = Path::new(&name)
        .extension()
        .and_then(|extension| extension.to_str())
        && !extension.is_empty()
        && extension.len() <= 16
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        filename.push('.');
        filename.push_str(extension);
    }
    let destination = dir.path().join(filename);
    if destination.to_str().is_none() {
        return Err(io::Error::other(
            "The attachment folder path must be valid UTF-8",
        ));
    }
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&destination)?;
    let size_bytes = io::copy(&mut source.take(MAX_FILE_BYTES + 1), &mut output)?;
    if size_bytes > MAX_FILE_BYTES {
        return Err(io::Error::other("Files must be 50 MiB or smaller"));
    }
    output.sync_all()?;
    Ok(StagedFile {
        attachment: FileAttachment {
            name,
            path: destination,
            size_bytes,
            published: false,
        },
        dir,
    })
}

fn pasted_text_name(files: &[FileAttachment]) -> String {
    let available = |candidate: &str| {
        !files
            .iter()
            .any(|file| file.name.eq_ignore_ascii_case(candidate))
    };
    let default = "pasted-text.txt";
    if available(default) {
        return default.into();
    }
    (2..)
        .map(|index| format!("pasted-text-{index}.txt"))
        .find(|candidate| available(candidate))
        .expect("a finite draft leaves a name available")
}

fn load_paths(
    root: &Path,
    paths: Vec<PathBuf>,
    mut available: usize,
) -> Vec<Result<PickerItem, String>> {
    paths
        .into_iter()
        .map(|path| {
            if path.is_dir() {
                Ok(PickerItem::Directory(path))
            } else if let Some(mime_type) = attachments::mime_for_path(&path) {
                read_image(&path, mime_type).map(|bytes| PickerItem::Image(bytes, mime_type))
            } else if available == 0 {
                Err(format!(
                    "You can attach up to {MAX_FILES} files per message."
                ))
            } else {
                stage_file(root, &path)
                    .map(|staged| {
                        available -= 1;
                        PickerItem::File(staged)
                    })
                    .map_err(|error| {
                        format!(
                            "Could not attach {}: {error}",
                            path.file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy(),
                        )
                    })
            }
        })
        .collect()
}

fn stage_pasted_text(
    root: &Path,
    name: String,
    text: &str,
    available: usize,
) -> Result<PickerItem, String> {
    let reason = if available == 0 {
        format!("You can attach up to {MAX_FILES} files per message.")
    } else if text.len() as u64 > MAX_FILE_BYTES {
        "Text attachments must be 50 MiB or smaller.".into()
    } else {
        match stage_contents(root, name, text.as_bytes()) {
            Ok(staged) => return Ok(PickerItem::File(staged)),
            Err(error) => format!("Could not attach pasted text: {error}."),
        }
    };
    Err(format!("{reason} Use ⌘⇧V to paste inline."))
}

fn backing_directory(root: &Path, path: &Path) -> Option<PathBuf> {
    let folder = root.join(FOLDER);
    if !fs::symlink_metadata(&folder).is_ok_and(|metadata| metadata.is_dir()) {
        return None;
    }
    let folder = folder.canonicalize().ok()?;
    let directory = path.parent()?;
    (directory.parent() == Some(folder.as_path())
        && fs::symlink_metadata(directory).is_ok_and(|metadata| metadata.is_dir())
        && directory
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PREFIX)))
    .then(|| directory.to_owned())
}

fn mark_published(root: &Path, file: &FileAttachment) -> io::Result<()> {
    let directory = backing_directory(root, &file.path)
        .ok_or_else(|| io::Error::other("The saved attachment folder is unavailable"))?;
    if !fs::symlink_metadata(&file.path)?.is_file() {
        return Err(io::Error::other(
            "The saved attachment is no longer a regular file",
        ));
    }
    // A stale draft in a workspace snapshot may outlive the session's send record.
    let marker = directory.join("published");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(marker)
    {
        Ok(marker) => marker.sync_all(),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn remove_draft_file(root: &Path, attachment: &FileAttachment) {
    if attachment.published {
        return;
    }
    if let Some(directory) = backing_directory(root, &attachment.path)
        && fs::symlink_metadata(directory.join("published"))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    {
        let _ = fs::remove_file(&attachment.path);
        let _ = fs::remove_dir(directory);
    }
}

impl ThreadView {
    pub(super) fn file_batch_pending(&self) -> bool {
        self.loading_attachment_paths
    }

    pub(super) fn enqueue_attachment_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.attachment_intake
            .push_back(AttachmentInput::Paths(paths));
        self.load_attachment_intake(cx);
    }

    pub(super) fn enqueue_pasted_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.attachment_intake
            .push_back(AttachmentInput::PastedText(text));
        self.load_attachment_intake(cx);
    }

    fn load_attachment_intake(&mut self, cx: &mut Context<Self>) {
        if self.loading_attachment_paths {
            return;
        }
        let Some(input) = self.attachment_intake.pop_front() else {
            return;
        };
        self.loading_attachment_paths = true;
        self.file_note = None;
        let root = crate::engine::session_store(cx).root().to_owned();
        let files = &self.thread.read(cx).state.draft.files;
        let limit = MAX_FILES.saturating_sub(files.len());
        let pasted_name =
            matches!(input, AttachmentInput::PastedText(_)).then(|| pasted_text_name(files));
        let staged_name = pasted_name.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    match input {
                        AttachmentInput::Paths(paths) => load_paths(&root, paths, limit),
                        AttachmentInput::PastedText(text) => {
                            let name = staged_name.expect("pasted attachments have a name");
                            vec![stage_pasted_text(&root, name, &text, limit)]
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let cwd = this.thread.read(cx).cwd();
                let mut mentions = Vec::new();
                let mut files = Vec::new();
                for item in loaded {
                    match item {
                        Ok(PickerItem::Directory(path)) => mentions.push(mention(&path, &cwd)),
                        Ok(PickerItem::Image(bytes, mime)) => this.add_image(bytes, mime, cx),
                        Ok(PickerItem::File(staged)) => {
                            let _ = staged.dir.keep();
                            files.push(staged.attachment);
                        }
                        Err(note) => this.file_note = Some(note.into()),
                    }
                }
                if !files.is_empty() {
                    if let Some(name) = pasted_name {
                        this.file_note = Some(
                            format!("Large paste attached as {name}. Use ⌘⇧V to paste inline.")
                                .into(),
                        );
                    }
                    this.thread.update(cx, |thread, cx| {
                        thread.state.draft.files.extend(files);
                        cx.emit(ThreadEvent::StateChanged);
                    });
                }
                if !mentions.is_empty() {
                    this.composer.update(cx, |composer, cx| {
                        let text = with_mentions(composer.text(), &mentions);
                        composer.set_text(text, cx);
                    });
                }
                this.loading_attachment_paths = false;
                this.load_attachment_intake(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn prepare_files_for_send(&mut self, cx: &mut Context<Self>) -> bool {
        let root = crate::engine::session_store(cx).root();
        for file in &self.thread.read(cx).state.draft.files {
            if let Err(error) = mark_published(root, file) {
                self.file_note = Some(format!("Could not send {}: {error}", file.name).into());
                cx.notify();
                return false;
            }
        }
        true
    }

    pub(super) fn take_files(&mut self, cx: &mut Context<Self>) -> Vec<FileAttachment> {
        self.file_note = None;
        self.thread.update(cx, |thread, cx| {
            let mut files = std::mem::take(&mut thread.state.draft.files);
            for file in &mut files {
                file.published = true;
            }
            if !files.is_empty() {
                cx.emit(ThreadEvent::StateChanged);
            }
            files
        })
    }

    fn remove_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.thread.read(cx).state.draft.files.len() {
            return;
        }
        let file = self.thread.update(cx, |thread, cx| {
            let file = thread.state.draft.files.remove(index);
            cx.emit(ThreadEvent::StateChanged);
            file
        });
        remove_draft_file(crate::engine::session_store(cx).root(), &file);
        self.file_note = None;
        cx.notify();
    }

    pub(super) fn render_file_chips(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let files = &self.thread.read(cx).state.draft.files;
        let hover = theme.control_hover();
        let active = theme.control_active();
        files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                let size = if file.size_bytes < 1024 {
                    format!("{} B", file.size_bytes)
                } else if file.size_bytes < 1024 * 1024 {
                    format!("{:.1} KiB", file.size_bytes as f64 / 1024.)
                } else {
                    format!("{:.1} MiB", file.size_bytes as f64 / (1024. * 1024.))
                };
                let preview = file.clone();
                file_chip_frame(theme)
                    .line_height(UI_LABEL_LINE_HEIGHT)
                    .id(("composer-file", index))
                    .debug_selector(move || format!("composer-file-{index}"))
                    .tooltip(tooltip(format!("{} · {size}", file.name)))
                    .child(file_icon(&file.name, IconSize::Medium.px(theme), theme))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .flex_col()
                            .child(div().truncate_text().child(file.name.clone()))
                            .child(
                                div()
                                    .truncate_text()
                                    .text_size(LabelSize::XSmall.rems())
                                    .text_color(theme.text_muted)
                                    .child(size),
                            ),
                    )
                    .child(
                        icon_button(("composer-file-preview", index), "eye", theme)
                            .debug_selector(move || format!("composer-file-preview-{index}"))
                            .aria_label("Preview attached file")
                            .tooltip(tooltip("Preview attached file"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.preview_file(preview.clone(), false, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(("composer-file-remove", index))
                            .cursor_pointer()
                            .role(gpui::Role::Button)
                            .aria_label("Remove attached file")
                            .tab_index(0)
                            .rounded(theme::sizes::RADIUS_SM)
                            .p(theme.spacing(DynamicSpacing::Base02))
                            .hover(move |style| style.bg(hover))
                            .active(move |style| style.bg(active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.remove_file(index, cx);
                            }))
                            .child(icon("x", IconSize::XSmall.px(theme), theme.text_muted)),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

pub(super) fn file_chip(attachment: &FileAttachment, theme: &Theme) -> Div {
    file_chip_frame(theme)
        .child(icon("file", IconSize::Small.px(theme), theme.text_muted))
        .child(div().truncate_text().child(attachment.name.clone()))
}

fn file_chip_frame(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base06))
        .max_w(px(256.))
        .min_w_0()
        .px(theme.spacing(DynamicSpacing::Base08))
        .py(theme.spacing(DynamicSpacing::Base04))
        .rounded(theme::sizes::RADIUS_MD)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.badge_fill())
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text)
}

fn open_published_file(root: &Path, attachment: &FileAttachment) -> io::Result<fs::File> {
    let directory = backing_directory(root, &attachment.path)
        .ok_or_else(|| io::Error::other("The saved attachment folder is unavailable"))?;
    if !attachment.published || !directory.join("published").is_file() {
        return Err(io::Error::other("This attachment is unavailable"));
    }
    open_attachment_snapshot(attachment)
}

fn open_attachment_snapshot(attachment: &FileAttachment) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(&attachment.path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != attachment.size_bytes {
        return Err(io::Error::other("The saved attachment has changed"));
    }
    Ok(file)
}

fn export_attachment(
    root: &Path,
    attachment: &FileAttachment,
    destination: &Path,
) -> io::Result<()> {
    let source = open_published_file(root, attachment)?;
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("Choose a destination folder"))?;
    let parent = parent.canonicalize()?;
    if parent.starts_with(root.join(FOLDER).canonicalize()?) {
        return Err(io::Error::other(
            "Choose a destination outside the attachment store",
        ));
    }
    let name = destination
        .file_name()
        .ok_or_else(|| io::Error::other("Choose a file name"))?;
    let mut exported = tempfile::NamedTempFile::new_in(&parent)?;
    let copied = io::copy(
        &mut source.take(attachment.size_bytes.saturating_add(1)),
        &mut exported,
    )?;
    if copied != attachment.size_bytes {
        return Err(io::Error::other("The saved attachment has changed"));
    }
    exported.as_file().sync_all()?;
    exported
        .persist(parent.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

impl ThreadView {
    pub(super) fn sent_file_chip(
        &self,
        row: usize,
        index: usize,
        file: &FileAttachment,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = file.clone();
        let save = file.clone();
        let open_id = SharedString::from(format!("attachment-open-{row}-{index}"));
        let save_id = SharedString::from(format!("attachment-save-{row}-{index}"));
        file_chip(file, theme)
            .child(
                icon_button(open_id.clone(), "eye", theme)
                    .debug_selector(move || open_id.to_string())
                    .aria_label("Open attachment")
                    .tooltip(tooltip("Open attachment"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_sent_file(open.clone(), cx)),
                    ),
            )
            .child(
                icon_button(save_id.clone(), "download", theme)
                    .debug_selector(move || save_id.to_string())
                    .aria_label("Save attachment as")
                    .tooltip(tooltip("Save attachment as…"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.save_sent_file(save.clone(), cx)),
                    ),
            )
    }

    fn open_sent_file(&self, attachment: FileAttachment, cx: &mut Context<Self>) {
        self.preview_file(attachment, true, cx);
    }

    fn preview_file(&self, attachment: FileAttachment, sent: bool, cx: &mut Context<Self>) {
        let root = crate::engine::session_store(cx).root().to_owned();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let file = if sent {
                        open_published_file(&root, &attachment)?
                    } else {
                        backing_directory(&root, &attachment.path).ok_or_else(|| {
                            io::Error::other("The draft attachment is unavailable")
                        })?;
                        open_attachment_snapshot(&attachment)?
                    };
                    let text =
                        crate::workspace::attachment_preview_text(file, attachment.size_bytes)?;
                    Ok::<_, io::Error>((attachment, text))
                })
                .await;
            let _ = view.update(cx, |_, cx| match result {
                Ok((attachment, Some(text))) => {
                    cx.emit(ThreadViewEvent::OpenAttachment { attachment, text });
                }
                Ok((attachment, None)) => cx.reveal_path(&attachment.path),
                Err(error) => {
                    crate::toast::error("Could not open attachment", error.to_string(), cx)
                }
            });
        })
        .detach();
    }

    fn save_sent_file(&self, attachment: FileAttachment, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_new_path(&self.thread.read(cx).cwd(), Some(&attachment.name));
        let root = crate::engine::session_store(cx).root().to_owned();
        cx.spawn(async move |_, cx| {
            let Ok(result) = choice.await else { return };
            let result = match result {
                Ok(Some(destination)) => {
                    cx.background_executor()
                        .spawn(async move {
                            export_attachment(&root, &attachment, &destination)
                                .map_err(anyhow::Error::from)
                        })
                        .await
                }
                Ok(None) => return,
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                cx.update(|cx| {
                    crate::toast::error("Could not save attachment", error.to_string(), cx)
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_at_the_attachment_limit_leaves_no_staged_file() {
        let root = tempfile::tempdir().unwrap();
        let result = stage_pasted_text(root.path(), "pasted-text.txt".into(), "some text", 0);
        assert!(matches!(result, Err(note) if note.contains("⌘⇧V")));
        assert!(!root.path().join(FOLDER).exists());
    }

    #[test]
    fn snapshots_keep_binary_bytes_private_and_survive_source_changes() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let source = outside.path().join("report.pdf");
        let bytes = b"\0\xff%PDF";
        fs::write(&source, bytes).unwrap();
        let staged = stage_file(root.path(), &source).unwrap();
        let mut file = staged.attachment;
        let _ = staged.dir.keep();
        fs::write(&source, b"changed").unwrap();
        assert_eq!(file.name, "report.pdf");
        assert_eq!(file.path.extension().unwrap(), "pdf");
        assert_eq!(fs::read(&file.path).unwrap(), bytes);
        assert_eq!(
            fs::metadata(file.path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700,
        );
        assert_eq!(
            fs::metadata(&file.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        file.published = true;
        remove_draft_file(root.path(), &file);
        assert!(file.path.is_file());
        file.published = false;
        mark_published(root.path(), &file).unwrap();
        remove_draft_file(root.path(), &file);
        assert!(file.path.is_file());

        let staged = stage_file(root.path(), &source).unwrap();
        let file = staged.attachment;
        let _ = staged.dir.keep();
        remove_draft_file(root.path(), &file);
        assert!(!file.path.exists());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn composer_attachments_share_the_text_inset_and_wrap_with_even_padding() {
        let root = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let paths = [
            "preview-one.png",
            "preview-two.png",
            "implementation-notes-with-a-long-filename.txt",
            "regression-checklist-with-a-long-filename.txt",
        ]
        .map(|name| workspace.path().join(name));
        for path in &paths[..2] {
            image::DynamicImage::new_rgba8(8, 8).save(path).unwrap();
        }
        for path in &paths[2..] {
            fs::write(path, "Draft attachment").unwrap();
        }

        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(root.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::new(root.path()), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Attachments", None);
                Thread::new(workspace.path().to_owned(), state)
            });
            ThreadView::new(thread, window, cx)
        });
        view.update(cx, |view, cx| {
            view.enqueue_attachment_paths(paths.into(), cx)
        });
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.images.len()), 2);

        for width in [760., 320.] {
            cx.simulate_resize(gpui::size(px(width), px(690.)));
            view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx));
            cx.run_until_parked();
            let editor = cx.debug_bounds("message-editor").unwrap();
            let text = cx.debug_bounds("composer-text-area").unwrap();
            let row = cx.debug_bounds("composer-attachments").unwrap();
            let previews = cx.debug_bounds("composer-attachment-previews").unwrap();
            let image = cx.debug_bounds("composer-image-preview-0").unwrap();
            let remove = cx.debug_bounds("composer-image-remove-0").unwrap();
            assert!(image.contains(&remove.origin));
            assert!(remove.right() <= image.right());
            let first_file = cx.debug_bounds("composer-file-0").unwrap();
            let last_file = cx.debug_bounds("composer-file-1").unwrap();
            let (gutter, vertical) = view.read_with(cx, |_, cx| {
                (DynamicSpacing::Base12.px(cx), DynamicSpacing::Base06.px(cx))
            });
            assert_eq!(row.left(), text.left());
            assert_eq!(row.right(), text.right());
            assert_eq!(row.left() - editor.left(), gutter + px(1.));
            assert_eq!(editor.right() - row.right(), gutter + px(1.));
            assert_eq!(row.bottom(), text.top());
            assert_eq!(previews.top() - row.top(), vertical);
            assert_eq!(row.bottom() - previews.bottom(), vertical);
            assert_eq!(image.left(), row.left());
            assert!(last_file.right() <= row.right());
            if width < 400. {
                assert!(first_file.top() > image.bottom());
                assert!(last_file.top() > first_file.bottom());
            } else {
                assert!((first_file.center().y - image.center().y).abs() <= px(1.));
                assert_eq!(first_file.top(), last_file.top());
            }
        }
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn short_composer_scrolls_the_attachment_strip_to_the_last_file() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("notes-for-the-implementation-plan.md");
        fs::write(&file, "Draft attachment").unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(root.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::new(root.path()), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Attachments", None);
                Thread::new(root.path().to_owned(), state)
            });
            ThreadView::new(thread, window, cx)
        });
        cx.simulate_resize(gpui::size(px(320.), px(400.)));
        view.update(cx, |view, cx| {
            view.set_canvas_width(px(320.), false, cx);
            view.enqueue_attachment_paths(vec![file; 8], cx);
        });
        cx.run_until_parked();
        let viewport = cx.debug_bounds("composer-attachment-scroll").unwrap();
        let last = cx.debug_bounds("composer-file-7").unwrap();
        assert!(last.top() > viewport.bottom());
        assert!((viewport.size.height - px(104.)).abs() <= px(1.));
        cx.simulate_event(gpui::ScrollEvent {
            position: viewport.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-600.))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        let last = cx.debug_bounds("composer-file-7").unwrap();
        assert!(viewport.contains(&last.center()));
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn sent_chips_open_text_and_save_the_exact_published_binary() {
        let root = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let binary = b"\0\xffbinary";
        let sources = [
            ("notes.txt", "a published note".as_bytes()),
            ("archive.bin", binary.as_slice()),
        ];
        let files = sources
            .into_iter()
            .map(|(name, bytes)| {
                let source = workspace.path().join(name);
                fs::write(&source, bytes).unwrap();
                let staged = stage_file(root.path(), &source).unwrap();
                let mut file = staged.attachment;
                mark_published(root.path(), &file).unwrap();
                file.published = true;
                let _ = staged.dir.keep();
                fs::remove_file(source).unwrap();
                file
            })
            .collect::<Vec<_>>();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(root.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::new(root.path()), cx);
        });
        let dialog = app.clone();
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Attachments", None);
                let mut thread = Thread::new(workspace.path().to_owned(), state);
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: String::new(),
                    images: Vec::new(),
                    files,
                });
                thread
            });
            ThreadView::new(thread, window, cx)
        });
        let preview = Rc::new(std::cell::RefCell::new(None));
        let _subscription = cx.update(|_, cx| {
            let preview = preview.clone();
            cx.subscribe(&view, move |_, event, _| {
                if let ThreadViewEvent::OpenAttachment { attachment, text } = event {
                    *preview.borrow_mut() = Some((attachment.name.clone(), text.clone()));
                }
            })
        });
        cx.run_until_parked();
        let open = cx.debug_bounds("attachment-open-0-0").unwrap().center();
        cx.simulate_click(open, gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            *preview.borrow(),
            Some(("notes.txt".into(), "a published note".into()))
        );
        let save = cx.debug_bounds("attachment-save-0-1").unwrap().center();
        cx.simulate_click(save, gpui::Modifiers::default());
        assert!(dialog.did_prompt_for_new_path());
        let target = workspace.path().join("exported.bin");
        dialog.simulate_new_path_selection(|_| Some(target.clone()));
        cx.run_until_parked();
        assert_eq!(fs::read(target).unwrap(), binary);

        let staged = stage_contents(
            root.path(),
            "draft-notes.txt".into(),
            "an unsent note".as_bytes(),
        )
        .unwrap();
        let file = staged.attachment;
        let _ = staged.dir.keep();
        view.update(cx, |view, cx| {
            view.thread.update(cx, |thread, cx| {
                thread.state.draft.files.push(file.clone());
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        let open = cx.debug_bounds("composer-file-preview-0").unwrap().center();
        cx.simulate_click(open, gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            *preview.borrow(),
            Some(("draft-notes.txt".into(), "an unsent note".into()))
        );
        assert!(!file.path.parent().unwrap().join("published").exists());
    }
}
