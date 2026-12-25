use super::*;
use std::{fs::File, io::Read};

use gpui::StyledText;

pub(super) enum Menu {
    Add,
    Context,
    Models(Entity<ModelPicker>),
}

/// The toolbar control a menu opens from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuAnchor {
    Add,
    Context,
    Model,
}

impl Menu {
    pub(super) fn anchor(&self) -> MenuAnchor {
        match self {
            Menu::Add => MenuAnchor::Add,
            Menu::Context => MenuAnchor::Context,
            Menu::Models(_) => MenuAnchor::Model,
        }
    }
}

/// Which list sits over the composer, driven by the keyboard from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteKind {
    Add,
    Slash,
    Mention,
    Choice(String),
}

/// What choosing a row of the palette does.
#[derive(Clone)]
pub(super) enum PaletteAction {
    AttachFiles,
    AttachFolder,
    /// Start the composer with this command, keeping what was typed.
    Prefix(String),
    Command(SlashCommand),
    Pick(String),
    /// Complete the `@` being typed with this mention.
    Mention(String),
}

/// An image attached to the next prompt, ready to send once encoded.
pub(super) struct PendingImage {
    pub(super) id: usize,
    pub(super) preview: Arc<Image>,
    pub(super) attachment: Option<Attachment>,
    pub(super) stored: Option<crate::draft::DraftImage>,
}

/// The `@` mention being typed and the files and folders matching it.
pub(super) struct MentionMatches {
    pub(super) query: String,
    pub(super) index: Arc<FileIndex>,
    pub(super) matches: Vec<FileMatch>,
}

pub(super) struct MentionPreview {
    root: PathBuf,
    path: String,
    text: Option<SharedString>,
    _task: gpui::Task<()>,
}

const MENTION_PREVIEW_BYTES: usize = 8 * 1024;
const MENTION_PREVIEW_LINES: usize = 4;

fn read_mention_preview(root: &Path, path: &str) -> Option<SharedString> {
    let root = root.canonicalize().ok()?;
    let path = root.join(path).canonicalize().ok()?;
    if !path.starts_with(&root) || !path.is_file() {
        return None;
    }

    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MENTION_PREVIEW_BYTES as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(error) if error.error_len().is_none() && bytes.len() == MENTION_PREVIEW_BYTES => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    if text.contains('\0') || text.trim().is_empty() {
        return None;
    }
    let mut lines = text.lines();
    let mut excerpt = lines
        .by_ref()
        .take(MENTION_PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if lines.next().is_some() || bytes.len() == MENTION_PREVIEW_BYTES {
        excerpt.push('…');
    }
    Some(excerpt.into())
}

impl ThreadView {
    pub(super) fn update_mention_preview(
        &mut self,
        palette: Option<&Palette>,
        cx: &mut Context<Self>,
    ) {
        let selected = palette
            .filter(|palette| palette.kind == PaletteKind::Mention)
            .and(self.mention.as_ref())
            .and_then(|mention| {
                let selected = self
                    .palette_selected
                    .min(mention.matches.len().saturating_sub(1));
                let found = mention.matches.get(selected)?;
                mention.index.entries().get(found.index)
            })
            .filter(|entry| !entry.is_dir)
            .map(|entry| entry.path.as_str())
            .or_else(|| {
                if palette.is_none() && self.menu.is_none() {
                    self.hovered_mention.as_deref()
                } else {
                    None
                }
            });
        let Some(selected) = selected else {
            self.mention_preview = None;
            return;
        };
        let root = self.thread.read(cx).cwd();
        if self
            .mention_preview
            .as_ref()
            .is_some_and(|preview| preview.root == root && preview.path == selected)
        {
            return;
        }

        let path = selected.to_owned();
        let requested = (root.clone(), path.clone());
        let task = cx.spawn(async move |entity, cx| {
            let (root, path) = requested;
            let (preview_root, preview_path) = (root.clone(), path.clone());
            let text = cx
                .background_executor()
                .spawn(async move { read_mention_preview(&preview_root, &preview_path) })
                .await;
            let _ = entity.update(cx, |view, cx| {
                if let Some(preview) = &mut view.mention_preview
                    && preview.root == root
                    && preview.path == path
                {
                    preview.text = text;
                    cx.notify();
                }
            });
        });
        self.mention_preview = Some(MentionPreview {
            root,
            path,
            text: None,
            _task: task,
        });
    }

    pub(super) fn render_mention_preview(&self, theme: &Theme, cx: &App) -> Option<AnyElement> {
        let preview = self.mention_preview.as_ref()?;
        let text = preview.text.clone()?;
        let language = crate::highlight::language_for_path(&preview.path);
        let highlights = crate::highlight::highlight(&text, language.as_deref(), theme);
        Some(
            div()
                .debug_selector(|| "composer-mention-preview".into())
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .border_b_1()
                .border_color(theme.hairline())
                .bg(theme.code_background())
                .px(theme.spacing(crate::theme::DynamicSpacing::Base12))
                .py(theme.spacing(crate::theme::DynamicSpacing::Base08))
                .font_family(markdown_style(cx).code_font)
                .text_size(crate::theme::LabelSize::Small.rems())
                .line_height(relative(1.35))
                .text_color(theme.code_foreground())
                .whitespace_nowrap()
                .child(StyledText::new(text).with_highlights(highlights))
                .into_any_element(),
        )
    }
}

#[derive(Clone)]
pub(super) struct Palette {
    pub(super) kind: PaletteKind,
    pub(super) sections: Vec<MenuSection>,
    pub(super) actions: Vec<PaletteAction>,
    /// The row selected when the palette opens or its filter changes.
    pub(super) default_selection: usize,
}

pub(super) struct CachedSlashPalette {
    pub(super) query: String,
    pub(super) thread_revision: u64,
    pub(super) command_count: usize,
    pub(super) embedded: bool,
    pub(super) palette: Option<Palette>,
}

#[cfg(test)]
#[test]
fn side_question_command_requires_a_complete_command_name() {
    assert_eq!(
        side_question_text(" /side explain this"),
        Some("explain this")
    );
    assert_eq!(side_question_text("/btw\nlook here"), Some("look here"));
    assert_eq!(side_question_text("/sideways"), None);
    assert_eq!(side_question_text("tell me /side"), None);
}

pub(super) fn side_question_text(text: &str) -> Option<&str> {
    let text = text.trim_start();
    for command in ["/side", "/btw"] {
        if let Some(rest) = text.strip_prefix(command)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return Some(rest.trim_start());
        }
    }
    None
}

/// The commands whose names match the `/` being typed.
pub(super) fn slash_palette(
    commands: &[SlashCommand],
    query: &str,
    context_used: Option<f32>,
) -> Option<Palette> {
    let matched = match_names(commands.iter().map(|command| command.name.as_str()), query);
    if matched.is_empty() {
        return None;
    }
    let (rows, actions) = matched
        .into_iter()
        .map(|found| {
            let command = &commands[found.index];
            let row = MenuRow {
                icon: Some(command_icon(command).into()),
                title: format!("/{}", command.name).into(),
                highlights: found
                    .highlights
                    .into_iter()
                    .map(|range| range.start + 1..range.end + 1)
                    .collect(),
                detail: Some(slash_detail(command, context_used).into()),
                checked: false,
            };
            (row, PaletteAction::Command(command.clone()))
        })
        .unzip();
    Some(Palette {
        kind: PaletteKind::Slash,
        sections: vec![MenuSection {
            caption: None,
            rows,
        }],
        actions,
        default_selection: 0,
    })
}

/// Read an image file to attach, refusing one too large to send.
pub(super) fn read_image(path: &Path, mime_type: &str) -> Result<Vec<u8>, String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let unreadable = |error: std::io::Error| format!("Could not read {name}: {error}");
    let size = std::fs::metadata(path).map_err(unreadable)?.len();
    attachments::check(mime_type, usize::try_from(size).unwrap_or(usize::MAX))
        .map_err(|rejected| rejected.message())?;
    std::fs::read(path).map_err(unreadable)
}

/// The add menu: files and folders, then the session's skills and
/// prompt templates.
pub(super) fn add_palette(commands: &[SlashCommand], context_used: Option<f32>) -> Palette {
    let rows = vec![
        MenuRow {
            icon: Some("file".into()),
            title: "Files…".into(),
            ..Default::default()
        },
        MenuRow {
            icon: Some("folder".into()),
            title: "Folder…".into(),
            ..Default::default()
        },
    ];
    let mut actions = vec![PaletteAction::AttachFiles, PaletteAction::AttachFolder];
    let mut sections = vec![MenuSection {
        caption: Some("Add".into()),
        rows,
    }];
    for (caption, source) in [
        ("Skills", CommandSource::Skill),
        ("Prompts", CommandSource::Prompt),
    ] {
        let rows: Vec<MenuRow> = commands
            .iter()
            .filter(|command| command.source == source)
            .map(|command| {
                actions.push(PaletteAction::Prefix(slash_completion(command)));
                MenuRow {
                    icon: Some(command_icon(command).into()),
                    title: command.name.clone().into(),
                    detail: Some(slash_detail(command, context_used).into()),
                    ..Default::default()
                }
            })
            .collect();
        if !rows.is_empty() {
            sections.push(MenuSection {
                caption: Some(caption.into()),
                rows,
            });
        }
    }
    Palette {
        kind: PaletteKind::Add,
        sections,
        actions,
        default_selection: 0,
    }
}

/// An image cropped to a rounded square of `side` pixels.
pub(super) fn thumbnail(
    image: Arc<Image>,
    side: f32,
    radius: gpui::Rems,
    theme: &Theme,
) -> gpui::Div {
    div()
        .flex_none()
        .size(px(side))
        .rounded(radius)
        .overflow_hidden()
        .border_1()
        .border_color(theme.hairline())
        .child(
            img(image)
                .size_full()
                .rounded(radius)
                .object_fit(ObjectFit::Cover),
        )
}

/// Keep the floating card within the window when the composer is centered or docked.
pub(super) fn composer_popup(card: impl IntoElement, anchor: Anchor, inset: Pixels) -> gpui::Div {
    div()
        .absolute()
        .bottom_full()
        .when(anchor == Anchor::BottomRight, |overlay| {
            overlay.right(inset)
        })
        .when(anchor == Anchor::BottomLeft, |overlay| overlay.left(inset))
        .child(
            deferred(crate::components::window_popover(
                anchor,
                None,
                px(-6.),
                card,
            ))
            .with_priority(2),
        )
}

/// The markdown style the user's settings ask for.
pub(super) fn markdown_style(cx: &App) -> MarkdownStyle {
    let settings = SettingsStore::get(cx);
    MarkdownStyle {
        text_size: theme::sizes::CHAT_TEXT_SIZE.to_pixels(SettingsStore::ui_rem_size(cx)),
        code_font: SharedString::from(settings.code_font_family.clone()),
    }
}

/// Text that pulses while `live`, the way a working label breathes.
pub(super) fn shimmer(id: impl Into<gpui::ElementId>, text: gpui::Div, live: bool) -> AnyElement {
    match live {
        true => text
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(pulsating_between(0.45, 1.)),
                |label, delta| label.opacity(delta),
            )
            .into_any_element(),
        false => text.into_any_element(),
    }
}

/// "42s", "3m 05s", "1h 02m".
pub(crate) fn format_duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, (seconds % 3600) / 60),
    }
}

pub(crate) fn work_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let remaining = seconds % 60;
    match (hours, minutes, remaining) {
        (0, 0, _) => format!("{remaining}s"),
        (0, _, _) => format!("{minutes}m {remaining}s"),
        (_, 0, 0) => format!("{hours}h"),
        (_, 0, _) => format!("{hours}h {remaining}s"),
        _ => format!("{hours}h {minutes}m {remaining}s"),
    }
}

pub(super) fn terminal_selection_draft(current: &str, text: &str) -> String {
    let longest = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let separator = if current.trim().is_empty() {
        ""
    } else {
        "\n\n"
    };
    format!(
        "{current}{separator}Terminal output:\n{fence}text\n{}\n{fence}\n",
        text.trim_matches('\n')
    )
}

#[test]
fn terminal_selection_preserves_the_draft_and_nested_fences() {
    let draft = terminal_selection_draft("Please inspect", "log\n```\nend");
    assert_eq!(
        draft,
        "Please inspect\n\nTerminal output:\n````text\nlog\n```\nend\n````\n"
    );
}

pub(super) fn worked_label(seconds: Option<u64>) -> String {
    seconds.map_or_else(
        || "Turn activity".into(),
        |seconds| format!("Worked for {}", work_duration(seconds)),
    )
}
