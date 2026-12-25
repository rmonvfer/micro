use super::*;

pub(super) enum Menu {
    Add,
    Access,
    Models(Entity<ModelPicker>),
    Attempts,
    /// The model list for one of the attempts.
    AttemptModel(Entity<ModelPicker>),
}

/// The toolbar control a menu opens from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuAnchor {
    Add,
    Access,
    Model,
    Attempts,
}

impl Menu {
    pub(super) fn anchor(&self) -> MenuAnchor {
        match self {
            Menu::Add => MenuAnchor::Add,
            Menu::Access => MenuAnchor::Access,
            Menu::Models(_) => MenuAnchor::Model,
            Menu::Attempts | Menu::AttemptModel(_) => MenuAnchor::Attempts,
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
    /// Choose how many parallel attempts the next prompt runs as.
    Attempts,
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
/// extension commands.
/// `attempts` is how many attempts the next prompt runs as, when the thread
/// works in a repository and can run several.
pub(super) fn add_palette(
    commands: &[SlashCommand],
    context_used: Option<f32>,
    attempts: Option<usize>,
) -> Palette {
    let mut rows = vec![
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
    if let Some(count) = attempts {
        rows.push(MenuRow {
            icon: Some("git-branch".into()),
            title: "Parallel attempts".into(),
            detail: Some(match count {
                1 => "Run the next prompt in several worktrees at once".into(),
                count => format!("Next prompt runs as {count} attempts").into(),
            }),
            ..Default::default()
        });
        actions.push(PaletteAction::Attempts);
    }
    let mut sections = vec![MenuSection {
        caption: Some("Add".into()),
        rows,
    }];
    for (caption, source) in [
        ("Skills", CommandSource::Skill),
        ("Prompts", CommandSource::Prompt),
        ("Commands", CommandSource::Extension),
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
pub(super) fn thumbnail(image: Arc<Image>, side: f32, radius: Pixels, theme: &Theme) -> gpui::Div {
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

pub(super) fn access_icon(access: Access) -> &'static str {
    match access {
        Access::AskForApproval => "lock",
        Access::ReadOnly => "eye",
        Access::Full => "shield-off",
    }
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
        text_size: px(settings.ui_font_size),
        code_font: SharedString::from(settings.code_font_family.clone()),
    }
}

/// What the thread's model is called, as best known before and after its
/// session starts.
/// A model's name without the vendor prefix aggregators put on it:
/// "Z.ai: GLM 5.3" reads "GLM 5.3".
pub(crate) fn short_model_name(name: &str) -> &str {
    name.split_once(": ").map_or(name, |(_, rest)| rest)
}

/// Text that pulses while `live`, the way a working label breathes.
pub(super) fn shimmer(id: impl Into<gpui::ElementId>, text: String, live: bool) -> AnyElement {
    match live {
        true => div()
            .child(text)
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(pulsating_between(0.45, 1.)),
                |label, delta| label.opacity(delta),
            )
            .into_any_element(),
        false => div().child(text).into_any_element(),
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
        || "Worked".into(),
        |seconds| format!("Worked for {}", work_duration(seconds)),
    )
}
