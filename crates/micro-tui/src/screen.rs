//! Terminal screen ownership, inline/fullscreen viewport management, and teardown.

use crate::app::App;
use crate::capabilities;
use crate::images;
use crate::render;
use crate::render::pictures::Placement;
use crate::runtime::set_terminal_title;
use anyhow::Result;
use crossterm::event::DisableBracketedPaste;
use crossterm::event::DisableFocusChange;
use crossterm::event::DisableMouseCapture;
use crossterm::event::EnableBracketedPaste;
use crossterm::event::EnableFocusChange;
use crossterm::event::EnableMouseCapture;
use crossterm::execute;
use crossterm::terminal::disable_raw_mode;
use crossterm::terminal::enable_raw_mode;
use crossterm::terminal::EnterAlternateScreen;
use crossterm::terminal::LeaveAlternateScreen;
use ratatui::backend::Backend as _;
use ratatui::backend::CrosstermBackend;
use ratatui::text::Line;
use ratatui::Terminal;
use std::collections::HashSet;
use std::io::Stdout;
use std::sync::Once;

/// The terminal, and the inline region the interface lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TuiMode {
    /// A region at the cursor, as tall as the interface needs.
    Inline,
    /// The whole screen, which leaves the scrollback untouched and scrolls internally.
    #[default]
    Fullscreen,
}

/// How tall the inline region starts.
const INLINE_ROWS: u16 = 8;

/// Bracket an escape that moves the cursor, so the interface keeps the one it was drawn with.
pub(crate) const SAVE_CURSOR: &str = "\x1b7";
pub(crate) const RESTORE_CURSOR: &str = "\x1b8";

/// The terminal, with the one question micro can answer itself answered here.
pub(crate) struct Anchored<B> {
    pub(crate) inner: B,
    /// The row to anchor the next inline region at.
    pub(crate) anchor: Option<u16>,
}

/// The backend micro draws through, which is crossterm with that one question answered.
type Backing = Anchored<CrosstermBackend<Stdout>>;

impl Backing {
    pub(crate) fn new(anchor: Option<u16>) -> Self {
        Anchored::over(CrosstermBackend::new(std::io::stdout()), anchor)
    }
}

impl<B> Anchored<B> {
    pub(crate) fn over(inner: B, anchor: Option<u16>) -> Self {
        Anchored { inner, anchor }
    }
}

impl<B: ratatui::backend::Backend> ratatui::backend::Backend for Anchored<B> {
    type Error = B::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), B::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        self.inner.draw(content)
    }

    fn get_cursor_position(&mut self) -> Result<ratatui::layout::Position, B::Error> {
        let Some(row) = self.anchor else {
            return self.inner.get_cursor_position();
        };

        let position = ratatui::layout::Position { x: 0, y: row };
        self.inner.set_cursor_position(position)?;
        Ok(position)
    }

    fn append_lines(&mut self, lines: u16) -> Result<(), B::Error> {
        self.inner.append_lines(lines)
    }

    fn hide_cursor(&mut self) -> Result<(), B::Error> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> Result<(), B::Error> {
        self.inner.show_cursor()
    }

    fn set_cursor_position<P: Into<ratatui::layout::Position>>(
        &mut self,
        position: P,
    ) -> Result<(), B::Error> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> Result<(), B::Error> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ratatui::backend::ClearType) -> Result<(), B::Error> {
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> Result<ratatui::layout::Size, B::Error> {
        self.inner.size()
    }

    fn window_size(&mut self) -> Result<ratatui::backend::WindowSize, B::Error> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> Result<(), B::Error> {
        self.inner.flush()
    }
}

pub(crate) trait Fresh: ratatui::backend::Backend + Sized {
    fn fresh(&self) -> Self;
}

impl Fresh for CrosstermBackend<Stdout> {
    /// Another handle on the process's stdout, which is the same terminal.
    fn fresh(&self) -> Self {
        CrosstermBackend::new(std::io::stdout())
    }
}

#[cfg(test)]
impl Fresh for ratatui::backend::TestBackend {
    /// A copy carries the whole simulated screen.
    fn fresh(&self) -> Self {
        self.clone()
    }
}

pub(crate) struct Screen<B: ratatui::backend::Backend = CrosstermBackend<Stdout>> {
    pub(crate) terminal: Terminal<Anchored<B>>,
    pub(crate) mode: TuiMode,
    /// How tall the inline region is now, so a change in what the interface needs can be noticed
    /// and the region resized to match.
    pub(crate) rows: u16,
    /// The row an inline region starts at.
    pub(crate) anchor: Option<u16>,
    /// The terminal's size when the region was last built.
    pub(crate) size: ratatui::layout::Size,
    /// The images the terminal is already holding, so each one is only sent the once.
    pub(crate) held: HashSet<u32>,
    /// Where the images were put last time, so they are only moved when they have moved.
    pub(crate) shown: Vec<Placement>,
    /// Whether this screen owns an active terminal session that must be restored on drop.
    pub(crate) active: bool,
}

impl<B: ratatui::backend::Backend> Drop for Screen<B> {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            leave();
        }
    }
}

/// Build an inline region `rows` tall at the backend's anchor.
pub(crate) fn inline_region<B>(backend: Anchored<B>, rows: u16) -> Result<Terminal<Anchored<B>>>
where
    B: ratatui::backend::Backend,
    B::Error: std::error::Error + Send + Sync + 'static,
{
    let mut terminal = Terminal::with_options(
        backend,
        ratatui::TerminalOptions {
            viewport: ratatui::Viewport::Inline(rows),
        },
    )?;
    let landed = Some(terminal.get_frame().area().y);
    terminal.backend_mut().anchor = landed;
    Ok(terminal)
}

impl Screen {
    /// Take the terminal and enable the input modes the interface handles.
    pub(crate) fn enter(mode: TuiMode) -> Result<Self> {
        enable_raw_mode()?;
        TERMINAL_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        let result = (|| {
            let anchor = crossterm::cursor::position().ok().map(|(_, row)| row);
            match mode {
                TuiMode::Fullscreen => {
                    execute!(
                        std::io::stdout(),
                        EnterAlternateScreen,
                        EnableBracketedPaste,
                        EnableMouseCapture,
                        EnableFocusChange
                    )?;
                    let mut terminal = Terminal::new(Anchored::new(anchor))?;
                    terminal.clear()?;
                    let size = terminal.size()?;
                    let mut screen = Screen {
                        terminal,
                        mode,
                        rows: 0,
                        anchor,
                        size,
                        held: HashSet::new(),
                        shown: Vec::new(),
                        active: true,
                    };
                    screen.measure_cells();
                    Ok(screen)
                }
                TuiMode::Inline => {
                    execute!(
                        std::io::stdout(),
                        EnableBracketedPaste,
                        EnableMouseCapture,
                        EnableFocusChange
                    )?;

                    let terminal = inline_region(Anchored::new(anchor), INLINE_ROWS)?;
                    let size = terminal.size()?;
                    let mut screen = Screen {
                        terminal,
                        mode,
                        rows: 0,
                        anchor: None,
                        size,
                        held: HashSet::new(),
                        shown: Vec::new(),
                        active: true,
                    };
                    screen.settle();
                    screen.measure_cells();
                    Ok(screen)
                }
            }
        })();
        if result.is_err() {
            leave();
        }
        result
    }

    /// Release the terminal back to its normal mode (idempotent).
    pub(crate) fn leave(&mut self) {
        if self.active {
            self.active = false;
            leave();
        }
    }

    /// Switch between the terminal's scrollback and an alternate screen without ending the session.
    pub(crate) fn set_mode(&mut self, mode: TuiMode) -> Result<()> {
        if mode == self.mode {
            return Ok(());
        }

        match mode {
            TuiMode::Fullscreen => {
                self.anchor = Some(self.terminal.get_frame().area().y);
                execute!(
                    std::io::stdout(),
                    EnterAlternateScreen,
                    EnableBracketedPaste,
                    EnableMouseCapture,
                    EnableFocusChange
                )?;
                let mut terminal = Terminal::new(Anchored::new(self.anchor))?;
                terminal.clear()?;
                self.size = terminal.size()?;
                self.terminal = terminal;
                self.rows = 0;
            }
            TuiMode::Inline => {
                execute!(
                    std::io::stdout(),
                    LeaveAlternateScreen,
                    EnableBracketedPaste,
                    EnableMouseCapture,
                    EnableFocusChange
                )?;

                self.size = self.terminal.size()?;
                self.rebuild(INLINE_ROWS, true)?;
            }
        }
        self.mode = mode;
        Ok(())
    }

    /// Take the terminal back after another program has had it.
    pub(crate) fn reopen(&mut self) -> Result<()> {
        enable_raw_mode()?;
        TERMINAL_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        self.active = true;
        match self.mode {
            TuiMode::Fullscreen => {
                execute!(
                    std::io::stdout(),
                    EnterAlternateScreen,
                    EnableBracketedPaste,
                    EnableMouseCapture,
                    EnableFocusChange
                )?;
                self.terminal.clear()?;
            }
            TuiMode::Inline => {
                execute!(
                    std::io::stdout(),
                    EnableBracketedPaste,
                    EnableMouseCapture,
                    EnableFocusChange
                )?;

                if let Ok((_, row)) = crossterm::cursor::position() {
                    self.anchor = Some(row);
                }
                self.size = self.terminal.size()?;
                self.rebuild(self.rows.max(1), true)?;
            }
        }
        Ok(())
    }
}

impl<B> Screen<B>
where
    B: Fresh,
    B::Error: std::error::Error + Send + Sync + 'static,
{
    /// Record where the region actually is.
    pub(crate) fn settle(&mut self) {
        let area = self.terminal.get_frame().area();
        self.rows = area.height;
        self.anchor = Some(area.y);
    }

    /// Say that the screen no longer holds the images where they were left, so the next frame
    /// puts them back rather than trusting what is already there.
    fn moved(&mut self) {
        self.shown.clear();
    }

    /// Take the terminal's word for how large one of its cells is.
    ///
    /// This is what a picture's shape is worked out against, so it is asked again whenever the
    /// window changes: the reader may have changed the font size rather than the window.
    fn measure_cells(&mut self) {
        if !self.active {
            return;
        }
        if let Ok(window) = self.terminal.backend_mut().window_size() {
            images::note_cell_size(
                (window.pixels.width, window.pixels.height),
                (window.columns_rows.width, window.columns_rows.height),
            );
        }
    }

    /// Replace the region with one `rows` tall at the kept anchor.
    fn rebuild(&mut self, rows: u16, clear_below: bool) -> Result<()> {
        self.moved();
        if clear_below {
            if let Some(row) = self.anchor {
                let backend = self.terminal.backend_mut();
                backend.set_cursor_position(ratatui::layout::Position { x: 0, y: row })?;
                backend.clear_region(ratatui::backend::ClearType::AfterCursor)?;
            }
        }
        let backend = Anchored::over(self.terminal.backend().inner.fresh(), self.anchor);
        self.terminal = inline_region(backend, rows)?;
        self.settle();
        Ok(())
    }

    /// Blank every row the region stands on, leaving the rest of the screen alone.
    fn blank_footprint(&mut self) -> Result<()> {
        self.moved();
        let area = self.terminal.get_frame().area();
        let backend = self.terminal.backend_mut();
        for row in area.top()..area.bottom() {
            backend.set_cursor_position(ratatui::layout::Position { x: 0, y: row })?;
            backend.clear_region(ratatui::backend::ClearType::CurrentLine)?;
        }
        backend.flush()?;
        Ok(())
    }

    /// Notice a resize that ratatui handles itself, whose redraw still costs the screen its
    /// pictures and may cost the terminal the images it was holding.
    pub(crate) fn notice_resize(&mut self) -> Result<()> {
        let size = self.terminal.size()?;
        if size != self.size {
            self.size = size;
            self.moved();
            self.held.clear();
            self.measure_cells();
        }
        Ok(())
    }

    /// Follow the terminal through a resize, before ratatui tries to.
    pub(crate) fn fit_screen(&mut self) -> Result<()> {
        let size = self.terminal.size()?;
        if size == self.size {
            return Ok(());
        }
        self.size = size;
        // A terminal may drop the images it holds when its window is resized, so every picture
        // is sent again rather than trusted to have survived.
        self.held.clear();
        self.measure_cells();
        let rows = self.rows.clamp(1, size.height.max(1));
        self.anchor = self
            .anchor
            .map(|row| row.min(size.height.saturating_sub(rows)));

        self.rebuild(rows, true)
    }

    /// Hand what the conversation has finished with to the terminal, above the region.
    pub(crate) fn insert(&mut self, finished: &[Line<'_>]) -> Result<()> {
        if finished.is_empty() {
            return Ok(());
        }
        self.moved();
        let rows = finished.len() as u16;
        self.terminal.insert_before(rows, |buffer| {
            for (offset, line) in finished.iter().enumerate() {
                buffer.set_line(0, offset as u16, line, buffer.area.width);
            }
        })?;

        self.anchor = Some(self.terminal.get_frame().area().y);
        self.terminal.backend_mut().anchor = self.anchor;
        Ok(())
    }

    /// Make the region as tall as the interface has turned out to be.
    pub(crate) fn fit_rows(&mut self, wanted: u16, clear_on_shrink: bool) -> Result<()> {
        if wanted == self.rows {
            return Ok(());
        }
        match wanted < self.rows && !clear_on_shrink {
            true => {
                self.blank_footprint()?;
                self.rebuild(wanted, false)
            }
            false => self.rebuild(wanted, true),
        }
    }

    pub(crate) fn render(&mut self, app: &mut App) -> Result<()> {
        if self.mode == TuiMode::Inline {
            self.fit_screen()?;

            let finished = app.take_scrolled_out();
            self.insert(&finished)?;
            let wanted = render::interface_rows(app, &app.theme, self.size.width, self.rows).max(1);
            self.fit_rows(wanted, app.settings().clear_on_shrink)?;
        } else {
            self.notice_resize()?;
        }
        let frame_area = self.terminal.get_frame().area();
        render::prepare_frame(frame_area, app);
        let mut effects = render::FrameEffects::default();
        let vacated = match app.pictures().protocol() {
            Some(capabilities::ImageProtocol::ITerm2) => {
                let shown = self.shown.clone();
                let mut vacated = String::new();
                self.terminal.draw(|frame| {
                    effects = render::draw(frame, app);
                    if effects.placements != shown.as_slice() {
                        vacated = vacated_blanks(&shown, frame.buffer_mut());
                    }
                })?;
                vacated
            }
            _ => {
                self.terminal.draw(|frame| {
                    effects = render::draw(frame, app);
                })?;
                String::new()
            }
        };
        render::apply_frame_effects(app, effects);
        self.show_pictures(app, &vacated);
        if let Some(title) = app.take_title_change() {
            set_terminal_title(&title);
        }
        Ok(())
    }

    /// Put this frame's images on the screen.
    ///
    /// An image is not a cell and cannot travel in the frame's buffer: the escape that draws one
    /// carries the whole picture and leaves the cursor somewhere the buffer does not expect. So the
    /// images go on afterwards, over the blank rows the transcript held open for them, and the
    /// cursor is put back where the frame left it.
    ///
    /// Every frame that moves an image first takes the last frame's images off the screen, so a
    /// picture is never left behind over rows that have since been redrawn. What the terminal holds
    /// survives that, so each picture is sent once however often it is drawn.
    fn show_pictures(&mut self, app: &App, vacated: &str) {
        let Some(protocol) = app.pictures().protocol() else {
            return;
        };

        if app.placements() == self.shown {
            return;
        }
        let escapes = picture_escapes(
            protocol,
            vacated,
            &self.shown,
            app.placements(),
            app.pictures(),
            &mut self.held,
        );

        use std::io::Write as _;
        let mut stdout = std::io::stdout();
        if stdout
            .write_all(escapes.as_bytes())
            .and_then(|()| stdout.flush())
            .is_ok()
        {
            self.shown = app.placements().to_vec();
        }
    }
}

/// The escapes that take the images in `shown` off the screen and put the ones in `wanted` on,
/// sending any picture the terminal is not holding yet and adding it to `held`.
///
/// A terminal whose images are cell content has nothing to name a picture by once it is drawn, so
/// the cells its pictures vacated are handed in as `vacated` and painted over instead.
pub(crate) fn picture_escapes(
    protocol: capabilities::ImageProtocol,
    vacated: &str,
    shown: &[Placement],
    wanted: &[Placement],
    pictures: &render::pictures::Pictures,
    held: &mut HashSet<u32>,
) -> String {
    let mut out = String::from(SAVE_CURSOR);
    out.push_str(vacated);

    let mut taken_off = HashSet::new();
    for placement in shown {
        if taken_off.insert(placement.id) {
            out.push_str(&images::remove(protocol, placement.id));
        }
    }
    for placement in wanted {
        let Some(data) = pictures.data(placement.id) else {
            continue;
        };
        if held.insert(placement.id) {
            out.push_str(&images::transmit(protocol, data, placement.id));
        }

        out.push_str(&format!(
            "\x1b[{};{}H",
            placement.row + 1,
            placement.column + 1
        ));
        out.push_str(&images::place(
            protocol,
            data,
            placement.id,
            placement.columns,
            placement.rows,
            placement.band,
        ));
    }
    out.push_str(RESTORE_CURSOR);
    out
}

/// The cells iTerm2 images were drawn over, blanked wherever this frame still leaves them blank.
///
/// An iTerm2 image is cell content with no handle to take it off the screen by, so a picture that
/// moved or went away would stay painted: to ratatui the cells it held are spaces, and it repaints
/// only what changed. A row the transcript has since written words over repaints itself, so only
/// the rows the frame left blank are painted over here.
pub(crate) fn vacated_blanks(shown: &[Placement], drawn: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for placement in shown {
        for row in 0..placement.rows {
            let y = placement.row as usize + row;
            let Ok(y16) = u16::try_from(y) else {
                continue;
            };
            let blank = (0..placement.columns).all(|column| {
                let x = placement.column as usize + column;
                let Ok(x16) = u16::try_from(x) else {
                    return true;
                };
                drawn
                    .cell(ratatui::layout::Position { x: x16, y: y16 })
                    .is_none_or(|cell| cell.symbol() == " ")
            });
            if blank {
                out.push_str(&format!(
                    "\x1b[{};{}H{}",
                    y + 1,
                    placement.column + 1,
                    " ".repeat(placement.columns)
                ));
            }
        }
    }
    out
}

/// The image protocol the running interface draws with, for whatever tears the terminal down to
/// erase what it drew.
pub(crate) static IMAGES_IN_USE: std::sync::OnceLock<Option<capabilities::ImageProtocol>> =
    std::sync::OnceLock::new();

/// Tracks whether raw mode / terminal modes are currently active so [`leave`] is idempotent.
static TERMINAL_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn leave() {
    if !TERMINAL_ACTIVE.swap(false, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let images = IMAGES_IN_USE
        .get()
        .copied()
        .unwrap_or_else(|| capabilities::detect(&capabilities::Overrides::default()).images);
    if let Some(protocol) = images {
        if let Some(escape) = images::forget_all(protocol) {
            use std::io::Write as _;
            let mut out = std::io::stdout();
            let _ = out.write_all(escape.as_bytes());
        }
    }
    let _ = execute!(
        std::io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture,
        DisableFocusChange,
        LeaveAlternateScreen
    );
    let _ = disable_raw_mode();
}

/// A panic would otherwise leave the terminal in raw mode with the message swallowed.
pub(crate) fn install_panic_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            leave();
            previous(info);
        }));
    });
}
