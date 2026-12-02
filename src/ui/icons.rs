use super::{TextInput, area, bold};
use crate::theme::{Theme, color};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::Span,
    widgets::{Block, BorderType, Paragraph},
};
use std::sync::LazyLock;

pub(super) struct Icon {
    name: &'static str,
    pub(super) glyph: char,
}

// Parsed on first use in the editor. The daemon never touches this catalog.
static ICONS: LazyLock<Vec<Icon>> = LazyLock::new(|| {
    include_str!("../../assets/nerd-icons.tsv")
        .lines()
        .map(|line| {
            let (name, hex) = line.split_once('\t').unwrap();
            let glyph = char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap();
            Icon { name, glyph }
        })
        .collect()
});

fn named_icon(value: &str) -> Option<&'static Icon> {
    let mut chars = value.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    ICONS.iter().find(|icon| icon.glyph == ch)
}
pub(super) fn is_named(value: &str) -> bool {
    named_icon(value).is_some()
}

pub(super) struct Picker {
    recent: Vec<&'static Icon>,
    query: TextInput,
    results: Vec<&'static Icon>,
    index: usize,
    offset: usize,
    rows: usize,
}

impl Picker {
    pub(super) fn new(current_icon: &str, history: &[String]) -> Self {
        let recent = history
            .iter()
            .filter_map(|value| named_icon(value))
            .collect();
        let mut picker = Self {
            query: TextInput::new(String::new()),
            results: Vec::new(),
            recent,
            index: 0,
            offset: 0,
            rows: 1,
        };
        picker.filter();
        if picker.recent.is_empty()
            && let Some(current) = named_icon(current_icon)
        {
            picker.index = picker
                .results
                .iter()
                .position(|i| i.name == current.name)
                .unwrap_or(0);
            picker.offset = picker.index;
        }
        picker
    }

    pub(super) fn selected(&self) -> Option<&'static Icon> {
        self.results.get(self.index).copied()
    }

    fn filter(&mut self) {
        let lower = self.query.value.trim().to_ascii_lowercase();
        let query = lower.strip_prefix("nf-").unwrap_or(&lower);
        let hex = query
            .strip_prefix("u+")
            .or_else(|| query.strip_prefix("0x"));
        let code = hex
            .or_else(|| (query.len() >= 4).then_some(query))
            .and_then(|s| u32::from_str_radix(s, 16).ok())
            .and_then(char::from_u32);
        let mut chars = query.chars();
        let glyph = chars.next().filter(|_| chars.next().is_none());
        let terms: Vec<_> = query
            .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
            .filter(|s| !s.is_empty())
            .collect();
        self.results.clear();
        self.results.extend(ICONS.iter().filter(|icon| {
            Some(icon.glyph) == code
                || Some(icon.glyph) == glyph
                || (hex.is_none() && terms.iter().all(|word| icon.name.contains(word)))
        }));
        if !query.is_empty() {
            // Keep alphabetical order among ties. Prefer a full name, then a
            // bare icon name (e.g. "folder"), before more specific variants.
            let bare = query.replace([' ', '-'], "_");
            self.results.sort_by_key(|icon| {
                if icon.name == query || Some(icon.glyph) == code {
                    0
                } else if icon
                    .name
                    .split_once('-')
                    .is_some_and(|(_, name)| name == bare)
                {
                    1
                } else {
                    2
                }
            });
        }
        if query.is_empty() && !self.recent.is_empty() {
            self.results
                .retain(|icon| !self.recent.iter().any(|r| r.name == icon.name));
            self.results.splice(..0, self.recent.iter().copied());
        }
        self.index = 0;
        self.offset = 0;
    }

    pub(super) fn paste(&mut self, text: &str) {
        if self.query.insert(text) {
            self.filter();
        }
    }

    pub(super) fn keypress(&mut self, key: KeyEvent) {
        let last = self.results.len().saturating_sub(1);
        match key.code {
            KeyCode::Up => self.index = self.index.saturating_sub(1),
            KeyCode::Down => self.index = (self.index + 1).min(last),
            KeyCode::PageUp => self.index = self.index.saturating_sub(self.rows),
            KeyCode::PageDown => self.index = (self.index + self.rows).min(last),
            _ if self.query.keypress(key) => self.filter(),
            _ => {}
        }
    }

    pub(super) fn draw(&mut self, f: &mut Frame, bounds: Rect, theme: &Theme) {
        let base = Style::default().fg(color(theme.text)).bg(color(theme.bg));
        let accent = base.fg(color(theme.accent));
        let muted = base.fg(color(theme.dim));
        let width = bounds.width.min(88);
        let height = bounds.height.min(32);
        let rect = Rect::new(
            bounds.x + (bounds.width - width) / 2,
            bounds.y + (bounds.height - height) / 2,
            width,
            height,
        );
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .style(base)
            .border_style(accent)
            .title(Span::styled(" Nerd Fonts icons ", bold(accent)));
        let inside = area(block.inner(rect), 1);
        f.render_widget(block, rect);
        let [search, count, list, help] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(inside);
        let [label, field] =
            Layout::horizontal([Constraint::Length(8), Constraint::Min(1)]).areas(search);
        f.render_widget(Paragraph::new("Search").style(bold(accent)), label);
        let input = base.bg(color(theme.panel));
        self.query.draw(f, field, input, true);
        if self.query.value.is_empty() {
            f.render_widget(
                Paragraph::new("Type a name or U+code").style(input.fg(color(theme.dim))),
                field,
            );
        }
        f.render_widget(
            Paragraph::new(format!(
                "{} / {} names{}",
                self.results.len(),
                ICONS.len(),
                if self.query.value.is_empty() && !self.recent.is_empty() {
                    " · Recent first"
                } else {
                    ""
                }
            ))
            .style(muted),
            count,
        );

        self.rows = usize::from(list.height);
        self.offset = self
            .offset
            .min(self.index)
            .max((self.index + 1).saturating_sub(self.rows))
            .min(self.results.len().saturating_sub(self.rows));
        if self.results.is_empty() {
            f.render_widget(Paragraph::new("No matching icons").style(base), list);
        }
        for (row, icon) in self
            .results
            .iter()
            .skip(self.offset)
            .take(self.rows)
            .enumerate()
        {
            let line = Rect::new(list.x, list.y + row as u16, list.width, 1);
            let selected = self.offset + row == self.index;
            let style = if selected {
                bold(base.bg(color(theme.select)))
            } else {
                base
            };
            let [mark, glyph, name, code] = Layout::horizontal([
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Min(1),
                Constraint::Length(8),
            ])
            .areas(line);
            f.render_widget(
                Paragraph::new(if selected { "›" } else { "" }).style(style),
                mark,
            );
            f.render_widget(
                Paragraph::new(icon.glyph.to_string()).style(style.fg(color(theme.accent))),
                glyph,
            );
            f.render_widget(Paragraph::new(icon.name).style(style), name);
            f.render_widget(
                Paragraph::new(format!("U+{:04X}", u32::from(icon.glyph)))
                    .style(style)
                    .right_aligned(),
                code,
            );
        }
        let keys = if inside.width >= 65 {
            "↑↓ Select   PgUp/PgDn Scroll   Enter Use   F3 Image   Esc Back"
        } else {
            "↑↓ Move  Enter Use  F3 Image  Esc Back"
        };
        f.render_widget(Paragraph::new(keys).style(accent), help);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::Font;
    use crossterm::event::KeyModifiers;

    #[test]
    fn every_catalog_name_has_a_glyph_in_the_bundled_font() {
        let font = crate::face::font().unwrap();
        assert_eq!(ICONS.len(), 10_995);
        assert!(ICONS.windows(2).all(|w| w[0].name < w[1].name));
        for icon in ICONS.iter() {
            assert_ne!(font.glyph_id(icon.glyph).0, 0, "{}", icon.name);
        }
    }

    #[test]
    fn find_by_name_words_code_and_pasted_glyph() {
        for query in [
            "nf-COD-TERMINAL",
            "terminal cod",
            "U+EA85",
            "ea85",
            "\u{ea85}",
        ] {
            let mut picker = Picker::new("", &[]);
            picker.paste(query);
            assert!(
                picker.results.iter().any(|i| i.name == "cod-terminal"),
                "{query}"
            );
            if query != "terminal cod" {
                assert_eq!(picker.selected().unwrap().glyph, '\u{ea85}');
            }
        }
        let mut picker = Picker::new("", &[]);
        picker.paste("folder open");
        assert!(picker.selected().unwrap().name.ends_with("-folder_open"));
        picker.keypress(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(picker.results.len(), ICONS.len());
        picker.paste("no-such-nerd-font-glyph");
        picker.keypress(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(picker.selected().is_none());
    }
}
