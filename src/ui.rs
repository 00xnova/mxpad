mod icons;
mod images;
mod library;

use crate::{
    config::{self, Change, Config, Key, RecentArtwork, Result},
    service,
    theme::{Theme, color},
};
use crossterm::{
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode as K, KeyEvent,
        KeyEventKind, KeyModifiers as M,
    },
    execute,
};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint as C, Layout, Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

struct TextInput {
    value: String,
    cursor: usize,
}
impl TextInput {
    fn new(value: String) -> Self {
        Self {
            cursor: value.len(),
            value,
        }
    }
    fn insert(&mut self, input: &str) -> bool {
        let clean: String = input.chars().filter(|c| !c.is_control()).collect();
        self.value.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        !clean.is_empty()
    }
    fn keypress(&mut self, key: KeyEvent) -> bool {
        let s = &mut self.value;
        let before = s.len();
        let prev = s[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.cursor + s[self.cursor..].chars().next().map_or(0, char::len_utf8);
        match key.code {
            K::Left => self.cursor = prev,
            K::Right => self.cursor = next,
            K::Home => self.cursor = 0,
            K::End => self.cursor = s.len(),
            K::Backspace => {
                s.replace_range(prev..self.cursor, "");
                self.cursor = prev;
            }
            K::Delete => {
                s.replace_range(self.cursor..next, "");
            }
            K::Char('u') if key.modifiers.contains(M::CONTROL) => {
                s.clear();
                self.cursor = 0;
            }
            K::Char(c) if !key.modifiers.intersects(M::CONTROL | M::ALT) => {
                self.insert(&c.to_string());
            }
            _ => {}
        }
        self.value.len() != before
    }
    fn draw(&self, f: &mut Frame, rect: Rect, style: Style, focused: bool) {
        let mut start = 0;
        if focused && rect.width > 0 {
            let prefix = &self.value[..self.cursor];
            start = self.cursor;
            for (i, _) in prefix.char_indices().rev() {
                if prefix[i..].width() >= usize::from(rect.width) {
                    break;
                }
                start = i;
            }
            f.set_cursor_position((rect.x + prefix[start..].width() as u16, rect.y));
        }
        f.render_widget(Paragraph::new(&self.value[start..]).style(style), rect);
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ImageMode {
    Copy,
    Link,
}
#[derive(Clone, Copy)]
enum TransferKind {
    Copy,
    Swap,
}
struct Transfer {
    kind: TransferKind,
    source: Change,
}

struct Edit {
    fields: [TextInput; 3],
    field: usize,
    picker: Option<icons::Picker>,
    preview: Option<images::Preview>,
    image_mode: Option<ImageMode>,
}
impl Edit {
    fn new(key: &Key) -> Self {
        Self {
            fields: [key.label.clone(), key.command.clone(), key.icon.clone()].map(TextInput::new),
            field: 0,
            picker: None,
            preview: None,
            image_mode: None,
        }
    }
    fn select(&mut self, delta: usize) {
        self.field = (self.field + delta) % self.fields.len();
        self.fields[self.field].cursor = self.fields[self.field].value.len();
    }
    fn browse_icons(&mut self, recent: &[String]) {
        self.field = 2;
        self.picker = Some(icons::Picker::new(&self.fields[2].value, recent));
    }
    fn active_image_mode(&self) -> Option<ImageMode> {
        self.preview
            .as_ref()
            .filter(|p| p.path == self.fields[2].value)
            .and(self.image_mode)
    }
    fn paste(&mut self, text: &str) {
        if let Some(p) = &mut self.picker {
            p.paste(text);
        } else {
            self.fields[self.field].insert(text);
        }
    }
}
struct Editor {
    path: PathBuf,
    config: Config,
    theme: Theme,
    page: usize,
    key: usize,
    edit: Option<Edit>,
    menu: Option<library::Menu>,
    transfer: Option<Transfer>,
    undo: Vec<Vec<Change>>,
    status: String,
    message: String,
    error: bool,
}
impl Editor {
    fn new(path: PathBuf) -> Result<Self> {
        let config = config::load(&path)?;
        Ok(Self {
            path,
            config,
            theme: Theme::load(),
            page: 0,
            key: 0,
            edit: None,
            menu: None,
            transfer: None,
            undo: Vec::new(),
            status: service::status(),
            message: String::new(),
            error: false,
        })
    }
    fn refresh(&mut self) {
        self.theme = Theme::load();
        self.status = service::status();
        if self.edit.is_none() && self.transfer.is_none() && self.menu.is_none() {
            match config::load(&self.path) {
                Ok(c) => {
                    self.config = c;
                    self.page = self.page.min(self.config.pages.len() - 1);
                }
                Err(e) => {
                    self.error = true;
                    self.message = format!("Config error · {e}");
                }
            }
        }
    }
    fn save(&mut self) -> Result<()> {
        let e = self.edit.as_ref().unwrap();
        let key = Key {
            label: e.fields[0].value.trim().into(),
            command: e.fields[1].value.trim().into(),
            icon: e.fields[2].value.trim().into(),
        };
        let mode = e.active_image_mode();
        let mut changes = [Change::new(&self.config, self.page, self.key, key)];
        let profile = &self.path;
        self.config = config::save_changes(profile, &mut changes, |changes, recent| {
            let key = &mut changes[0].after;
            if let Some(path) = key.image_path(profile) {
                if mode == Some(ImageMode::Copy) {
                    key.icon = images::import(&path, profile)?;
                } else {
                    image::open(&path).map_err(|e| format!("Icon {}: {e}", path.display()))?;
                }
                RecentArtwork::remember(&mut recent.images, &key.icon);
            } else if icons::is_named(&key.icon) {
                RecentArtwork::remember(&mut recent.icons, &key.icon);
            }
            Ok(())
        })?;
        self.record_undo(&changes);
        self.edit = None;
        self.message = format!(
            "Saved key {} on {}",
            self.key + 1,
            self.config.pages[self.page].name
        );
        Ok(())
    }
    fn record_undo(&mut self, changes: &[Change]) {
        let reverse: Vec<_> = changes
            .iter()
            .filter(|c| c.before != c.after)
            .map(Change::reverse)
            .collect();
        if !reverse.is_empty() {
            if self.undo.len() == 32 {
                self.undo.remove(0);
            }
            self.undo.push(reverse);
        }
    }
    fn undo_last(&mut self) -> Result<()> {
        let Some(changes) = self.undo.last_mut() else {
            self.message = "Nothing to undo in this session".into();
            return Ok(());
        };
        self.config = config::save_changes(&self.path, changes, |_, _| Ok(()))?;
        self.page = changes[0].page;
        self.key = changes[0].index;
        self.undo.pop();
        self.message = "Undid last change".into();
        Ok(())
    }
    fn start_transfer(&mut self, kind: TransferKind) {
        let key = self.config.pages[self.page].keys[self.key].clone();
        self.transfer = Some(Transfer {
            kind,
            source: Change::new(&self.config, self.page, self.key, key),
        });
    }
    fn finish_transfer(&mut self) -> Result<()> {
        let transfer = self.transfer.as_ref().unwrap();
        let source = &transfer.source;
        if (self.page, self.key) == (source.page, source.index) {
            return Err("Choose a different destination key".into());
        }
        let dest = Change::new(&self.config, self.page, self.key, source.before.clone());
        let mut changes = vec![dest];
        if matches!(transfer.kind, TransferKind::Swap) {
            changes.push(Change {
                after: changes[0].before.clone(),
                ..source.clone()
            });
        }
        self.config = config::save_changes(&self.path, &mut changes, |_, _| Ok(()))?;
        self.message = format!(
            "{} key {} · u Undo",
            if changes.len() == 2 {
                "Swapped with"
            } else {
                "Copied to"
            },
            self.key + 1
        );
        self.record_undo(&changes);
        self.transfer = None;
        Ok(())
    }
    fn draft(&mut self) -> &mut Edit {
        let binding = &self.config.pages[self.page].keys[self.key];
        self.edit.get_or_insert_with(|| Edit::new(binding))
    }
    fn set_image(&mut self, preview: images::Preview, mode: Option<ImageMode>) {
        let edit = self.draft();
        edit.field = 2;
        edit.fields[2] = TextInput::new(preview.path.clone());
        edit.preview = Some(preview);
        edit.image_mode = mode;
        edit.picker = None;
        self.menu = None;
    }
    fn browse_image(&mut self) -> Result<()> {
        let field = self
            .edit
            .as_ref()
            .map_or(&self.config.pages[self.page].keys[self.key].icon, |e| {
                &e.fields[2].value
            });
        let current = config::image_path(field, &self.path);
        if let Some(preview) = images::choose(current.as_deref())? {
            self.set_image(preview, Some(ImageMode::Copy));
        }
        Ok(())
    }
    fn open_images(&mut self) -> Result<()> {
        if self.config.recent.images.is_empty() {
            return self.browse_image();
        }
        self.menu = Some(library::Menu::images(&self.config.recent.images));
        Ok(())
    }
    fn choose(&mut self, choice: library::Choice) -> Result<()> {
        match choice {
            library::Choice::Action(key) => {
                self.edit = Some(Edit::new(&key));
                self.menu = None;
            }
            library::Choice::Browse => self.browse_image()?,
            library::Choice::Image(value) => {
                let path = config::image_path(&value, &self.path).ok_or("Invalid image path")?;
                let preview = images::Preview::load(&path, &value)
                    .map_err(|e| format!("Image unavailable · {e}"))?;
                let mode = (!std::path::Path::new(&value).starts_with("artwork"))
                    .then_some(ImageMode::Link);
                self.set_image(preview, mode);
            }
        }
        Ok(())
    }
    fn report(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.error = true;
            self.message = error.to_string();
        }
    }
    fn input(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        self.message.clear();
        self.error = false;
        if let Some(menu) = &mut self.menu {
            match key.code {
                K::Esc => self.menu = None,
                K::Enter => {
                    if let Some(choice) = menu.choice() {
                        let result = self.choose(choice);
                        self.report(result);
                    }
                }
                _ => menu.input(key),
            }
            return false;
        }
        if self.transfer.is_none() {
            if (self.edit.is_none() && key.code == K::Char('a')) || key.code == K::F(5) {
                self.menu = Some(library::Menu::actions());
                return false;
            }
            if (self.edit.is_none() && key.code == K::Char('p')) || key.code == K::F(3) {
                let result = self.open_images();
                if result.is_err()
                    && let Some(edit) = self.edit.as_mut()
                {
                    edit.picker = None;
                }
                self.report(result);
                return false;
            }
        }
        if let Some(e) = self.edit.as_mut() {
            if let Some(p) = &mut e.picker {
                match key.code {
                    K::Esc => e.picker = None,
                    K::Enter => {
                        if let Some(icon) = p.selected() {
                            e.fields[2] = TextInput::new(icon.glyph.to_string());
                            e.picker = None;
                        }
                    }
                    _ => p.keypress(key),
                }
                return false;
            }
            match key.code {
                K::Esc => {
                    self.edit = None;
                    self.refresh();
                }
                K::Enter => {
                    if let Err(err) = self.save() {
                        self.error = true;
                        self.message = err.to_string();
                    }
                }
                K::Char('s') if key.modifiers.contains(M::CONTROL) => {
                    if let Err(err) = self.save() {
                        self.error = true;
                        self.message = err.to_string();
                    }
                }
                K::F(2) => e.browse_icons(&self.config.recent.icons),
                K::F(4) => {
                    if let Some(mode) = e.active_image_mode() {
                        e.image_mode = Some(if mode == ImageMode::Copy {
                            ImageMode::Link
                        } else {
                            ImageMode::Copy
                        });
                    }
                }
                K::Tab | K::Down => e.select(1),
                K::BackTab | K::Up => e.select(2),
                _ => {
                    e.fields[e.field].keypress(key);
                }
            }
        } else {
            match key.code {
                K::Esc if self.transfer.is_some() => {
                    self.transfer = None;
                    self.refresh();
                }
                K::Enter if self.transfer.is_some() => {
                    let result = self.finish_transfer();
                    self.report(result);
                }
                K::Char('c') if key.modifiers.is_empty() && self.transfer.is_none() => {
                    self.start_transfer(TransferKind::Copy)
                }
                K::Char('s') if self.transfer.is_none() => self.start_transfer(TransferKind::Swap),
                K::Char('u') | K::Char('z')
                    if self.transfer.is_none()
                        && (key.code == K::Char('u') || key.modifiers.contains(M::CONTROL)) =>
                {
                    let result = self.undo_last();
                    self.report(result);
                }
                K::Char('q') | K::Esc => return true,
                K::Char('c') if key.modifiers.contains(M::CONTROL) => return true,
                K::Left | K::Char('h') if !self.key.is_multiple_of(3) => self.key -= 1,
                K::Right | K::Char('l') if self.key % 3 < 2 => self.key += 1,
                K::Up | K::Char('k') if self.key >= 3 => self.key -= 3,
                K::Down | K::Char('j') if self.key < 6 => self.key += 3,
                K::Char(c @ '1'..='9') => self.key = c as usize - '1' as usize,
                K::Char('[') | K::PageUp => {
                    self.page = (self.page + self.config.pages.len() - 1) % self.config.pages.len()
                }
                K::Char(']') | K::PageDown => self.page = (self.page + 1) % self.config.pages.len(),
                K::Enter | K::Char('e') | K::Char('i') if self.transfer.is_none() => {
                    let mut edit = Edit::new(&self.config.pages[self.page].keys[self.key]);
                    if key.code == K::Char('i') {
                        edit.browse_icons(&self.config.recent.icons);
                    } else if let Some(path) = config::image_path(&edit.fields[2].value, &self.path)
                    {
                        edit.preview = images::Preview::load(&path, &edit.fields[2].value).ok();
                        if !std::path::Path::new(&edit.fields[2].value).starts_with("artwork") {
                            edit.image_mode = Some(ImageMode::Link);
                        }
                    }
                    self.edit = Some(edit);
                }
                _ => {}
            }
        }
        false
    }
}
fn bold(style: Style) -> Style {
    style.add_modifier(Modifier::BOLD)
}
fn area(rect: Rect, margin: u16) -> Rect {
    rect.inner(Margin {
        horizontal: margin,
        vertical: 0,
    })
}
fn draw(f: &mut Frame, app: &mut Editor) {
    let t = &app.theme;
    let base = Style::default().fg(color(t.text)).bg(color(t.bg));
    let muted = base.fg(color(t.dim));
    let accent = base.fg(color(t.accent));
    let bounds = f.area();
    f.render_widget(Block::default().style(base), bounds);
    if bounds.width < 42 || bounds.height < 16 {
        f.render_widget(
            Paragraph::new("MX Creative Keypad\nResize to at least 42 × 16.").style(base),
            bounds,
        );
        return;
    }
    if let Some(menu) = &mut app.menu {
        menu.draw(f, bounds, t, app.error.then_some(app.message.as_str()));
        return;
    }
    if let Some(picker) = app.edit.as_mut().and_then(|e| e.picker.as_mut()) {
        picker.draw(f, bounds, t);
        return;
    }
    let outer = area(bounds, 2);
    let [header, sub, body, feedback, footer] = Layout::vertical([
        C::Length(2),
        C::Length(2),
        C::Min(8),
        C::Length(1),
        C::Length(2),
    ])
    .areas(outer);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("MX ", bold(accent)),
            Span::styled("Creative Keypad", bold(base)),
        ]))
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(muted),
        ),
        header,
    );
    f.render_widget(
        Paragraph::new(format!("{}  ", t.name))
            .style(accent)
            .right_aligned(),
        Rect {
            height: 1,
            ..header
        },
    );
    let page = &app.config.pages[app.page];
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{}  ", page.name), bold(base)),
            Span::styled(
                format!("{}/{}", app.page + 1, app.config.pages.len()),
                muted,
            ),
        ])),
        sub,
    );
    let (grid, detail) = if outer.width >= 74 {
        let [a, b] = Layout::horizontal([C::Ratio(3, 5), C::Ratio(2, 5)]).areas(body);
        (a, Some(area(b, 1)))
    } else {
        (body, None)
    };
    let rows = Layout::vertical([C::Ratio(1, 3); 3]).split(grid);
    for (row, region) in rows.iter().enumerate() {
        let cols = Layout::horizontal([C::Ratio(1, 3); 3]).split(*region);
        for (col, &tile) in cols.iter().enumerate() {
            let i = row * 3 + col;
            let key = &page.keys[i];
            let selected = i == app.key;
            let style = base.bg(color(if selected { t.select } else { t.panel }));
            let edge = style.fg(color(if selected { t.accent } else { t.dim }));
            let block = Block::bordered()
                .border_type(if selected {
                    BorderType::Thick
                } else {
                    BorderType::Rounded
                })
                .border_style(edge)
                .style(style)
                .title(Span::styled(format!(" {} ", i + 1), edge));
            let inside = block.inner(tile);
            f.render_widget(block, tile);
            let label = if key.label.is_empty() {
                "Unassigned"
            } else {
                &key.label
            };
            let icon = if key.image_path(&app.path).is_some() {
                "▧"
            } else {
                &key.icon
            };
            let lines = if inside.height >= 2 {
                vec![
                    Line::styled(icon, bold(style.fg(color(t.accent)))),
                    Line::styled(label, style),
                ]
            } else {
                vec![Line::styled(label, style)]
            };
            let top = inside.y + inside.height.saturating_sub(lines.len() as u16) / 2;
            f.render_widget(
                Paragraph::new(lines).alignment(Alignment::Center),
                Rect {
                    y: top,
                    height: inside.bottom() - top,
                    ..inside
                },
            );
        }
    }
    if let Some(rect) = detail {
        let key = &page.keys[app.key];
        let item = |label: &str| Line::styled(label.to_owned(), muted);
        let info = vec![
            Line::styled(format!("Key {}  ·  {}", app.key + 1, key.label), bold(base)),
            Line::default(),
            item("Command"),
            Line::styled(
                if key.command.is_empty() {
                    "Unassigned"
                } else {
                    &key.command
                },
                base,
            ),
            Line::default(),
            item("Icon"),
            Line::styled(
                if key.icon.is_empty() {
                    "Key number"
                } else {
                    &key.icon
                },
                accent,
            ),
        ];
        f.render_widget(Paragraph::new(info).wrap(Wrap { trim: false }), rect);
    }
    let error = base.fg(color(t.error));
    let msg = if app.message.is_empty() {
        &app.status
    } else {
        &app.message
    };
    f.render_widget(
        Paragraph::new(msg.as_str()).style(if app.error { error } else { muted }),
        feedback,
    );
    let help = if let Some(transfer) = &app.transfer {
        format!(
            "{} {} · key {} → select destination\n[ ] Page   Enter Apply   Esc Cancel",
            match transfer.kind {
                TransferKind::Copy => "Copy",
                TransferKind::Swap => "Swap",
            },
            transfer.source.page_name,
            transfer.source.index + 1
        )
    } else if outer.width >= 64 {
        "1–9 Select   Enter Edit   a Action   i Icons   p Image\nc Copy   s Swap   u Undo   [ ] Page   q Quit".into()
    } else {
        "Enter Edit  a Action  i Icons  p Image\nc Copy  s Swap  u Undo  [] Page  q Quit".into()
    };
    f.render_widget(Paragraph::new(help).style(accent), footer);
    if let Some(e) = &app.edit {
        let w = outer.width.min(76);
        let preview = e.preview.as_ref().filter(|p| p.path == e.fields[2].value);
        let h = if preview.is_some() {
            outer.height.min(23)
        } else {
            14
        };
        let popup = Rect::new(
            outer.x + (outer.width - w) / 2,
            outer.y + (outer.height - h) / 2,
            w,
            h,
        );
        f.render_widget(Clear, popup);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(accent)
            .style(base)
            .title(Span::styled(
                format!(" Edit key {} · {} ", app.key + 1, page.name),
                bold(accent),
            ));
        let inside = area(block.inner(popup), 1);
        f.render_widget(block, popup);
        for (i, caption) in [
            "Label",
            "Shell command · F5 choose action",
            "Icon · F2 search · F3 choose image",
        ]
        .iter()
        .enumerate()
        {
            let pos = Rect::new(inside.x, inside.y + 3 * i as u16, inside.width, 1);
            f.render_widget(
                Paragraph::new(*caption).style(if e.field == i { accent } else { muted }),
                pos,
            );
            let field = Rect {
                y: pos.y + 1,
                ..pos
            };
            let style = base.bg(color(if i == e.field { t.select } else { t.panel }));
            e.fields[i].draw(f, field, style, i == e.field);
        }
        if let Some(preview) = preview {
            let image_area = Rect::new(inside.x, inside.y + 8, inside.width, inside.height - 11);
            if let Some(mode) = e.active_image_mode() {
                let caption = match mode {
                    ImageMode::Copy => "Keep copy · F4 Link original",
                    ImageMode::Link => "Link original · F4 Keep copy",
                };
                f.render_widget(
                    Paragraph::new(caption).style(accent),
                    Rect {
                        height: 1,
                        ..image_area
                    },
                );
                preview.draw(
                    f,
                    Rect {
                        y: image_area.y + 1,
                        height: image_area.height - 1,
                        ..image_area
                    },
                    t.bg,
                );
            } else {
                preview.draw(f, image_area, t.bg);
            }
        }
        let help = "Tab Field   Ctrl+U Clear   Enter Save   Esc Cancel";
        f.render_widget(
            Paragraph::new(help)
                .style(accent)
                .wrap(Wrap { trim: false }),
            Rect::new(inside.x, inside.bottom() - 3, inside.width, 2),
        );
        if app.error {
            f.render_widget(
                Paragraph::new(app.message.as_str()).style(error),
                Rect::new(inside.x, inside.bottom() - 1, inside.width, 1),
            );
        }
    }
}
pub fn run() -> Result<()> {
    let mut app = Editor::new(config::path())?;
    let mut terminal = ratatui::try_init()?;
    let result = (|| -> Result<()> {
        execute!(io::stdout(), EnableBracketedPaste)?;
        let mut refreshed = Instant::now();
        loop {
            terminal.draw(|f| draw(f, &mut app))?;
            if event::poll(Duration::from_millis(400))? {
                match event::read()? {
                    Event::Key(k) if app.input(k) => break,
                    Event::Paste(s) => {
                        if let Some(menu) = app.menu.as_mut() {
                            menu.paste(&s);
                        } else if let Some(e) = app.edit.as_mut() {
                            e.paste(&s)
                        }
                    }
                    _ => {}
                }
            }
            if refreshed.elapsed() >= Duration::from_millis(750) {
                app.refresh();
                refreshed = Instant::now();
            }
        }
        Ok(())
    })();
    let paste = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::try_restore()?;
    paste?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(editor: &mut Editor, key: K) {
        assert!(!editor.input(KeyEvent::new(key, M::NONE)));
    }

    #[test]
    fn cross_page_swap_and_undo_detect_external_edits_to_either_key() {
        let tmp = tempfile::tempdir().unwrap();
        let mut editor = Editor::new(tmp.path().join("profile.toml")).unwrap();
        let original = editor.config.clone();
        for k in [K::Char('s'), K::Char(']'), K::Char('3'), K::Enter] {
            press(&mut editor, k);
        }
        let swapped = config::load(&editor.path).unwrap();
        assert_eq!(swapped.pages[0].keys[0], original.pages[1].keys[2]);
        assert_eq!(swapped.pages[1].keys[2], original.pages[0].keys[0]);
        let mut other = [Change::new(&swapped, 0, 0, Key::default())];
        config::save_changes(&editor.path, &mut other, |_, _| Ok(())).unwrap();
        press(&mut editor, K::Char('u'));
        assert!(editor.error);
        let actual = config::load(&editor.path).unwrap();
        assert_eq!(actual.pages[0].keys[0], Key::default());
        assert_eq!(actual.pages[1].keys[2], swapped.pages[1].keys[2]);
    }

    #[test]
    fn imported_artwork_and_recents_survive_removing_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        let mut editor = Editor::new(tmp.path().join("profile.toml")).unwrap();
        let file = tmp.path().join("tile.png");
        image::RgbImage::new(2, 3).save(&file).unwrap();
        let preview = || images::Preview::load(&file, file.to_str().unwrap()).unwrap();
        editor.set_image(preview(), Some(ImageMode::Copy));
        press(&mut editor, K::Esc);
        assert!(!tmp.path().join("artwork").exists());
        editor.set_image(preview(), Some(ImageMode::Copy));
        editor.save().unwrap();
        let first = editor.config.pages[0].keys[0].clone();
        let bytes = std::fs::read(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(
            std::fs::read(first.image_path(&editor.path).unwrap()).unwrap(),
            bytes
        );
        let mut reopened = Editor::new(editor.path).unwrap();
        press(&mut reopened, K::Char('2'));
        press(&mut reopened, K::Char('p'));
        press(&mut reopened, K::Down);
        press(&mut reopened, K::Enter);
        press(&mut reopened, K::Enter);
        assert_eq!(reopened.config.pages[0].keys[1].icon, first.icon);
        assert_eq!(reopened.config.recent.images, vec![first.icon]);
    }
}
