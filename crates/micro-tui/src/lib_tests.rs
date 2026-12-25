use crate::app::App;
use crate::app::Outcome;
use crate::external_editor::*;
use crate::render::pictures::Placement;
use crate::runtime::*;
use crate::screen::*;
use crate::*;
use crossterm::event::Event;
use ratatui::text::Line;
use ratatui::Terminal;
use std::collections::HashSet;
use std::path::Path;

use crate::capabilities::ImageProtocol;
use crate::render::pictures::Pictures;

#[test]
fn the_terminal_title_names_the_workspace() {
    assert_eq!(workspace_title(Path::new("/work/micro")), "micro — micro");
    assert_eq!(workspace_title(Path::new("/")), "micro — workspace");
}

#[test]
fn the_configured_editor_comes_before_the_environment() {
    let environment = |name: &str| match name {
        "VISUAL" => Some("hx".to_string()),
        "EDITOR" => Some("nano".to_string()),
        _ => None,
    };
    assert_eq!(
        editor_command(Some("code --wait"), environment),
        "code --wait"
    );
    assert_eq!(editor_command(Some("  "), environment), "hx");
    assert_eq!(editor_command(None, environment), "hx");
    assert_eq!(
        editor_command(None, |name| (name == "EDITOR").then(|| "nano".to_string())),
        "nano"
    );
    assert_eq!(editor_command(None, |_| None), "vi");
}

#[test]
fn simple_editor_commands_avoid_shell_interpolation() {
    let path = Path::new("/tmp/my prompt.md");
    let command = editor_process("code --wait", path);
    assert_eq!(command.get_program(), "code");
    let args: Vec<&std::ffi::OsStr> = command.get_args().collect();
    assert_eq!(args, vec!["--wait", "/tmp/my prompt.md"]);
}

#[cfg(unix)]
#[test]
fn an_editor_command_with_arguments_runs_as_a_shell_would_read_it() {
    let directory = secure_temp_directory().expect("temporary directory");
    let path = directory.join("prompt with space.md");
    std::fs::write(&path, "draft").unwrap();

    let status = editor_process("printf edited >", &path)
        .status()
        .expect("runs");
    assert!(status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn an_editor_buffer_has_a_private_temporary_directory() {
    let directory = secure_temp_directory().expect("temporary directory");
    let metadata = std::fs::metadata(&directory).expect("directory metadata");
    assert!(metadata.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(metadata.permissions().mode() & 0o077, 0);
    }
    std::fs::remove_dir_all(directory).expect("remove temporary directory");
}

#[test]
fn phone_actions_use_the_local_queue_and_interrupt_rules() {
    let mut app = App::new(&[], TuiOptions::default());
    assert_eq!(
        handle_remote(&mut app, crate::remote::FromPhone::Submit("first".into())),
        Outcome::Handled
    );
    assert_eq!(app.take_submission().as_deref(), Some("first"));

    app.begin_turn("active");
    assert_eq!(
        handle_remote(&mut app, crate::remote::FromPhone::Steer("urgent".into())),
        Outcome::Interrupt
    );
    assert_eq!(app.take_submission().as_deref(), Some("urgent"));
}

/// A picture, and where the frame put it.
fn pictured(data: &str, row: u16) -> (Pictures, Vec<Placement>) {
    let mut pictures = Pictures::new(Some(ImageProtocol::Kitty));
    pictures.reserve(data, 40, row as usize).expect("reserved");
    let placements = pictures.placements(ratatui::layout::Rect::new(0, 0, 40, 20), 0, 0);
    (pictures, placements)
}

/// A base64 PNG header describing an image of the given size.
fn png(width: u32, height: u32) -> String {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend([0, 0, 0, 13]);
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    crate::typeset::base64(&bytes)
}

/// The interface is drawn from the cursor, so the images must hand it back untouched.
#[test]
fn drawing_the_images_leaves_the_cursor_where_the_frame_left_it() {
    let (pictures, placements) = pictured(&png(90, 18), 3);
    let escapes = picture_escapes(
        ImageProtocol::Kitty,
        "",
        &[],
        &placements,
        &pictures,
        &mut HashSet::new(),
    );

    assert!(escapes.starts_with(SAVE_CURSOR));
    assert!(escapes.ends_with(RESTORE_CURSOR));

    assert!(escapes.contains("C=1"));
}

/// The rows an image sits on are redrawn as the conversation moves, so a picture comes off the
/// screen before it goes back on, and is never left behind over what replaced it.
#[test]
fn a_picture_comes_off_the_screen_before_it_goes_back_on() {
    let (pictures, placements) = pictured(&png(90, 18), 3);
    let moved = pictures.placements(ratatui::layout::Rect::new(0, 0, 40, 20), 0, 2);
    let escapes = picture_escapes(
        ImageProtocol::Kitty,
        "",
        &placements,
        &moved,
        &pictures,
        &mut HashSet::new(),
    );

    let id = placements[0].id;
    let off = escapes
        .find(&format!("a=d,d=i,i={id}"))
        .expect("taken off the screen");
    let on = escapes.find("a=p").expect("and then put back");
    assert!(off < on, "off before on");
}

/// Whatever the terminal was showing before the session started is not ours to take away.
#[test]
fn the_first_frame_takes_nothing_off_the_screen() {
    let (pictures, placements) = pictured(&png(90, 18), 3);
    let escapes = picture_escapes(
        ImageProtocol::Kitty,
        "",
        &[],
        &placements,
        &pictures,
        &mut HashSet::new(),
    );

    assert!(!escapes.contains("a=d"), "nothing was ours yet");
}

/// A picture crosses the wire once. Redrawing it afterwards costs a handful of bytes, not the
/// whole image, which is what kept the interface from answering the keyboard.
#[test]
fn a_picture_is_only_sent_to_the_terminal_once() {
    let image = png(90, 18);
    let (pictures, placements) = pictured(&image, 3);
    let mut held = HashSet::new();

    let first = picture_escapes(
        ImageProtocol::Kitty,
        "",
        &[],
        &placements,
        &pictures,
        &mut held,
    );
    assert!(first.contains(&image), "the picture itself goes once");

    let again = picture_escapes(
        ImageProtocol::Kitty,
        "",
        &placements,
        &placements,
        &pictures,
        &mut held,
    );
    assert!(!again.contains(&image), "and never again");
    assert!(again.contains("a=p"), "it is still drawn");
    assert!(again.len() < 120, "{} bytes to redraw", again.len());
}

/// The escape carries the row and column the transcript left for the picture, counted from one
/// the way a terminal counts.
#[test]
fn a_picture_is_drawn_on_the_row_the_transcript_held_for_it() {
    let (pictures, placements) = pictured(&png(90, 18), 3);
    let escapes = picture_escapes(
        ImageProtocol::Kitty,
        "",
        &[],
        &placements,
        &pictures,
        &mut HashSet::new(),
    );

    assert!(escapes.contains("\x1b[4;1H"), "{escapes:?}");
}

/// An iTerm2 image is cell content that nothing can name once it is drawn: when its placement
/// moves, the cells the frame left blank are painted over, while a row the transcript has
/// written words over is left to the words.
#[test]
fn an_iterm_picture_that_moves_has_its_blank_rows_painted_over() {
    let mut pictures = Pictures::new(Some(ImageProtocol::ITerm2));
    pictures
        .reserve_sized(&png(90, 36), (10, 2), 40, 3)
        .expect("reserved");
    let shown = pictures.placements(ratatui::layout::Rect::new(0, 0, 40, 20), 0, 0);
    assert_eq!(shown[0].rows, 2);

    // The frame after a one-line scroll: words landed on the picture's first row, and its
    // second row is still blank.
    let mut drawn = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 40, 20));
    drawn.set_string(
        0,
        3,
        "words the transcript wrote",
        ratatui::style::Style::default(),
    );

    let vacated = vacated_blanks(&shown, &drawn);
    assert!(
        !vacated.contains("\x1b[4;1H"),
        "the written row keeps its words: {vacated:?}"
    );
    assert!(
        vacated.contains("\x1b[5;1H"),
        "the blank row is painted over: {vacated:?}"
    );
}

/// Waiting answers three different ways, and two of them are not the end of the session.
#[test]
fn only_the_input_ending_ends_the_session() {
    assert!(matches!(arrived(None), Next::Ended));
    assert!(matches!(
        arrived(Some(Err(std::io::Error::other("gone")))),
        Next::Ended
    ));
    assert!(matches!(
        arrived(Some(Ok(Event::FocusGained))),
        Next::Event(_)
    ));
}

/// The row [`Anchored`] reports is the row the cursor is left on.
#[test]
fn the_reported_row_is_the_row_the_cursor_is_left_on() {
    use ratatui::backend::Backend as _;

    let mut backend = Anchored::over(ratatui::backend::TestBackend::new(20, 10), Some(4));
    backend
        .set_cursor_position(ratatui::layout::Position { x: 7, y: 9 })
        .unwrap();

    let reported = backend.get_cursor_position().unwrap();

    assert_eq!(reported, ratatui::layout::Position { x: 0, y: 4 });
    assert_eq!(backend.inner.cursor_position(), reported);
}

/// A region rebuilt while the cursor sits at the foot of the one it replaces.
#[test]
fn a_rebuilt_region_is_where_it_says_it_is() {
    use ratatui::backend::Backend as _;

    let screen = [
        "row0", "row1", "row2", "row3", "row4", "row5", "row6", "row7", "row8", "row9",
    ];
    let mut backend = Anchored::over(ratatui::backend::TestBackend::with_lines(screen), Some(2));

    backend
        .set_cursor_position(ratatui::layout::Position { x: 3, y: 9 })
        .unwrap();

    let mut terminal = inline_region(backend, 8).unwrap();

    assert_eq!(
        terminal.get_frame().area(),
        ratatui::layout::Rect::new(0, 2, 4, 8)
    );
    assert_eq!(terminal.backend().anchor, Some(2));
    terminal.backend().inner.assert_buffer_lines(screen);
}

#[test]
fn a_region_that_scrolled_reports_where_it_landed() {
    let backend = Anchored::over(ratatui::backend::TestBackend::new(20, 10), Some(6));

    let mut terminal = inline_region(backend, 10).unwrap();

    assert_eq!(terminal.get_frame().area().y, 0);
    assert_eq!(terminal.backend().anchor, Some(0));
}

fn inline_screen(
    backend: ratatui::backend::TestBackend,
    anchor: u16,
    rows: u16,
) -> Screen<ratatui::backend::TestBackend> {
    let terminal = inline_region(Anchored::over(backend, Some(anchor)), rows).unwrap();
    let size = terminal.size().unwrap();
    let mut screen = Screen {
        terminal,
        mode: TuiMode::Inline,
        rows: 0,
        anchor: None,
        size,
        held: HashSet::new(),
        shown: Vec::new(),
        active: false,
    };
    screen.settle();
    screen
}

/// Paint every row of the region as `glyph` and its offset, left-aligned: the blank cells to
/// the right are the point.
fn paint(screen: &mut Screen<ratatui::backend::TestBackend>, glyph: char) {
    screen
        .terminal
        .draw(|frame| {
            let area = frame.area();
            for (offset, y) in (area.top()..area.bottom()).enumerate() {
                frame.buffer_mut().set_string(
                    area.x,
                    y,
                    format!("{glyph}{offset}"),
                    ratatui::style::Style::default(),
                );
            }
        })
        .unwrap();
}

/// The slash-menu session, played out on a simulated screen: the menu opens (grow), filters
/// down (shrink), and reopens (grow).
#[test]
fn a_menu_opening_filtering_and_reopening_leaves_only_the_current_frame() {
    let backend = ratatui::backend::TestBackend::with_lines([
        "history-00",
        "history-01",
        "history-02",
        "history-03",
        "history-04",
        "history-05",
        "history-06",
        "history-07",
        "          ",
        "          ",
        "          ",
        "          ",
    ]);
    let mut screen = inline_screen(backend, 8, 3);
    paint(&mut screen, 'A');
    screen.terminal.backend().inner.assert_buffer_lines([
        "history-00",
        "history-01",
        "history-02",
        "history-03",
        "history-04",
        "history-05",
        "history-06",
        "history-07",
        "A0        ",
        "A1        ",
        "A2        ",
        "          ",
    ]);

    screen.fit_rows(9, false).unwrap();
    paint(&mut screen, 'B');
    assert_eq!(screen.anchor, Some(3));
    assert_eq!(screen.rows, 9);
    screen.terminal.backend().inner.assert_buffer_lines([
        "history-05",
        "history-06",
        "history-07",
        "B0        ",
        "B1        ",
        "B2        ",
        "B3        ",
        "B4        ",
        "B5        ",
        "B6        ",
        "B7        ",
        "B8        ",
    ]);
    screen.terminal.backend().inner.assert_scrollback_lines([
        "history-00",
        "history-01",
        "history-02",
        "history-03",
        "history-04",
    ]);

    screen.fit_rows(4, false).unwrap();
    paint(&mut screen, 'C');
    assert_eq!(screen.anchor, Some(3));
    screen.terminal.backend().inner.assert_buffer_lines([
        "history-05",
        "history-06",
        "history-07",
        "C0        ",
        "C1        ",
        "C2        ",
        "C3        ",
        "          ",
        "          ",
        "          ",
        "          ",
        "          ",
    ]);

    screen.fit_rows(6, false).unwrap();
    paint(&mut screen, 'D');
    screen.terminal.backend().inner.assert_buffer_lines([
        "history-05",
        "history-06",
        "history-07",
        "D0        ",
        "D1        ",
        "D2        ",
        "D3        ",
        "D4        ",
        "D5        ",
        "          ",
        "          ",
        "          ",
    ]);
}

#[test]
fn clear_on_shrink_sweeps_to_the_foot_of_the_screen() {
    let backend = ratatui::backend::TestBackend::new(10, 12);
    let mut screen = inline_screen(backend, 2, 9);
    paint(&mut screen, 'A');

    screen.fit_rows(3, true).unwrap();
    paint(&mut screen, 'B');
    screen.terminal.backend().inner.assert_buffer_lines([
        "          ",
        "          ",
        "B0        ",
        "B1        ",
        "B2        ",
        "          ",
        "          ",
        "          ",
        "          ",
        "          ",
        "          ",
        "          ",
    ]);
}

#[test]
fn inserted_lines_land_above_the_region_and_the_region_follows() {
    let backend = ratatui::backend::TestBackend::new(10, 12);
    let mut screen = inline_screen(backend, 4, 4);
    paint(&mut screen, 'A');

    screen
        .insert(&[Line::raw("said-00"), Line::raw("said-01")])
        .unwrap();
    paint(&mut screen, 'B');
    screen.terminal.backend().inner.assert_buffer_lines([
        "          ",
        "          ",
        "          ",
        "          ",
        "said-00   ",
        "said-01   ",
        "B0        ",
        "B1        ",
        "B2        ",
        "B3        ",
        "          ",
        "          ",
    ]);

    screen.fit_rows(2, false).unwrap();
    paint(&mut screen, 'C');
    screen.terminal.backend().inner.assert_buffer_lines([
        "          ",
        "          ",
        "          ",
        "          ",
        "said-00   ",
        "said-01   ",
        "C0        ",
        "C1        ",
        "          ",
        "          ",
        "          ",
        "          ",
    ]);
}

#[test]
fn a_resize_rebuilds_the_region_on_the_screen_that_remains() {
    let backend = ratatui::backend::TestBackend::new(10, 12);
    let mut screen = inline_screen(backend, 4, 8);
    paint(&mut screen, 'A');

    screen.terminal.backend_mut().inner.resize(10, 6);
    screen.fit_screen().unwrap();
    paint(&mut screen, 'B');
    assert_eq!(screen.size, ratatui::layout::Size::new(10, 6));
    assert_eq!(screen.anchor, Some(0));
    assert_eq!(screen.rows, 6);
    screen.terminal.backend().inner.assert_buffer_lines([
        "B0        ",
        "B1        ",
        "B2        ",
        "B3        ",
        "B4        ",
        "B5        ",
    ]);

    screen.terminal.backend_mut().inner.resize(10, 12);
    screen.fit_screen().unwrap();
    paint(&mut screen, 'C');
    assert_eq!(screen.anchor, Some(0));
    assert_eq!(screen.rows, 6);
}

/// A terminal may drop the images it holds when its window is resized: what looked stored is
/// gone, and placing a picture by number alone draws nothing. The frame after a resize must
/// send every picture again, not merely place it.
#[test]
fn a_resize_forgets_what_the_terminal_held_so_pictures_are_sent_again() {
    let backend = ratatui::backend::TestBackend::new(10, 12);
    let mut screen = inline_screen(backend, 4, 8);
    screen.held.insert(7);
    screen.shown.push(Placement {
        id: 7,
        column: 0,
        row: 0,
        columns: 4,
        rows: 2,
        band: None,
    });

    screen.terminal.backend_mut().inner.resize(10, 6);
    screen.fit_screen().unwrap();

    assert!(screen.held.is_empty(), "the pictures are sent afresh");
    assert!(screen.shown.is_empty(), "and placed afresh");
}

/// A fullscreen resize is ratatui's to redraw, but the pictures are still the screen's: the
/// redraw wipes them, and the terminal may have dropped what it held, so both are forgotten
/// and the next frame sends and places them again.
#[test]
fn a_fullscreen_resize_forgets_the_pictures_so_they_are_drawn_again() {
    let backend = ratatui::backend::TestBackend::new(10, 12);
    let terminal = Terminal::new(Anchored::over(backend, None)).unwrap();
    let size = terminal.size().unwrap();
    let mut screen = Screen {
        terminal,
        mode: TuiMode::Fullscreen,
        rows: 0,
        anchor: None,
        size,
        held: HashSet::new(),
        shown: Vec::new(),
        active: false,
    };
    screen.held.insert(7);
    screen.shown.push(Placement {
        id: 7,
        column: 0,
        row: 0,
        columns: 4,
        rows: 2,
        band: None,
    });

    screen.notice_resize().unwrap();
    assert_eq!(screen.held.len(), 1, "the same size forgets nothing");

    screen.terminal.backend_mut().inner.resize(10, 6);
    screen.notice_resize().unwrap();

    assert!(screen.held.is_empty(), "the pictures are sent afresh");
    assert!(screen.shown.is_empty(), "and placed afresh");
}

/// A key offered to `setEditorComponent`'s replacement carries the built-in editor's text along
/// with it.
#[tokio::test]
async fn a_key_offered_to_the_editor_replacement_carries_the_buffers_text() {
    use crossterm::event::KeyCode;
    use crossterm::event::KeyEvent;
    use crossterm::event::KeyModifiers;

    let (asker, mut asks) = crate::ui::host_ask_channel();
    let mut app = App::new(&[], TuiOptions::default());
    let (request, _answered) = crate::ui::UiRequest::for_test(
        "set_editor_component",
        "component-1",
        None,
        vec!["> ".to_string()],
    );
    app.ask_question(request);
    app.editor.insert_str("draft");
    assert_eq!(app.editor_text(), "draft");

    let event = Event::Key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
    let asking =
        tokio::spawn(
            async move { offer_editor_component_input(&Some(asker), &mut app, &event).await },
        );

    let mut ask = asks.recv().await.expect("a component_input ask");
    assert_eq!(ask.event, "component_input");
    assert_eq!(ask.payload["text"], "draft");
    ask.answer(serde_json::json!({ "consume": false, "lines": ["> "] }));

    assert!(
        !asking.await.unwrap(),
        "the component did not consume the key"
    );
}
