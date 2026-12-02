mod icons;
mod images;

use crate::{
    config::{self, Config, Key, Result},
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
struct Edit {
    fields: [TextInput; 3],
    field: usize,
    picker: Option<icons::Picker>,
    preview: Option<images::Preview>,
}
impl Edit {
    fn new(key: &Key) -> Self {
        Self {
            fields: [key.label.clone(), key.command.clone(), key.icon.clone()].map(TextInput::new),
            field: 0,
            picker: None,
            preview: None,
        }
    }
    fn select(&mut self, delta: usize) {
        self.field = (self.field + delta) % self.fields.len();
        self.fields[self.field].cursor = self.fields[self.field].value.len();
    }
    fn browse_icons(&mut self) {
        self.field = 2;
        self.picker = Some(icons::Picker::new(&self.fields[2].value));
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
    status: String,
    message: String,
    error: bool,
}
impl Editor {
    fn new() -> Result<Self> {
        let path = config::path();
        let config = config::load(&path)?;
        Ok(Self {
            path,
            config,
            theme: Theme::load(),
            page: 0,
            key: 0,
            edit: None,
            status: service::status(),
            message: String::new(),
            error: false,
        })
    }
    fn refresh(&mut self) {
        self.theme = Theme::load();
        self.status = service::status();
        if self.edit.is_none() {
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
        if let Some(path) = key.image_path(&self.path) {
            image::open(&path).map_err(|e| format!("Icon {}: {e}", path.display()))?;
        }
        self.config = config::save_key(
            &self.path,
            self.page,
            self.key,
            &self.config.pages[self.page],
            key,
        )?;
        self.edit = None;
        self.message = format!(
            "Saved key {} on {}",
            self.key + 1,
            self.config.pages[self.page].name
        );
        Ok(())
    }
    fn browse_image(&mut self) {
        let binding = &self.config.pages[self.page].keys[self.key];
        let field = self
            .edit
            .as_ref()
            .map_or(&binding.icon, |e| &e.fields[2].value);
        let current = config::image_path(field, &self.path);
        match images::choose(current.as_deref()) {
            Ok(Some(preview)) => {
                let edit = self.edit.get_or_insert_with(|| Edit::new(binding));
                edit.field = 2;
                edit.fields[2] = TextInput::new(preview.path.clone());
                edit.preview = Some(preview);
                edit.picker = None;
            }
            Ok(None) => {}
            Err(err) => {
                if let Some(edit) = &mut self.edit {
                    edit.picker = None;
                }
                self.message = err.to_string();
                self.error = true;
            }
        }
    }
    fn input(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        self.message.clear();
        self.error = false;
        if (self.edit.is_none() && key.code == K::Char('p'))
            || (self.edit.is_some() && key.code == K::F(3))
        {
            self.browse_image();
            return false;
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
                K::F(2) => e.browse_icons(),
                K::Tab | K::Down => e.select(1),
                K::BackTab | K::Up => e.select(2),
                _ => {
                    e.fields[e.field].keypress(key);
                }
            }
        } else {
            match key.code {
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
                K::Enter | K::Char('e') | K::Char('i') => {
                    let mut edit = Edit::new(&self.config.pages[self.page].keys[self.key]);
                    if key.code == K::Char('i') {
                        edit.browse_icons();
                    } else if let Some(path) = config::image_path(&edit.fields[2].value, &self.path)
                    {
                        edit.preview = images::Preview::load(&path, &edit.fields[2].value).ok();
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
    if let Some(picker) = app.edit.as_mut().and_then(|e| e.picker.as_mut()) {
        picker.draw(f, bounds, t);
        return;
    }
    let outer = area(bounds, 2);
    let [header, sub, body, feedback, footer] = Layout::vertical([
        C::Length(2),
        C::Length(2),
        C::Min(9),
        C::Length(1),
        C::Length(1),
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
    let help = if outer.width >= 65 {
        "1–9 Select   Enter Edit   i Icons   p Image   [ ] Page   q Quit"
    } else {
        "1–9 Key  Enter Edit  i Icons  p Image"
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
            "Shell command",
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
            preview.draw(f, image_area, t.bg);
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
    let mut app = Editor::new()?;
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
                        if let Some(e) = app.edit.as_mut() {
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
