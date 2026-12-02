use super::{TextInput, area, bold};
use crate::{
    config::{Config, Key, Result},
    theme::{Theme, color},
};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::{Constraint as C, Layout, Rect},
    style::Style,
    widgets::{Block, BorderType, Paragraph},
};
use std::{path::Path, process::Command};

#[derive(Clone)]
pub(super) enum Choice {
    Action(Key),
    Image(String),
    Browse,
}

struct Item {
    name: String,
    detail: String,
    value: Choice,
}
impl Item {
    fn action(key: Key) -> Self {
        Self {
            name: format!("{}  {}", key.icon, key.label),
            detail: key.command.clone(),
            value: Choice::Action(key),
        }
    }
}

// GIO handles desktop visibility, local overrides, localization and XDG search
// paths. Launch by desktop ID so Exec field codes stay with the desktop launcher.
fn applications() -> Result<Vec<Key>> {
    let output = Command::new("/usr/bin/python")
        .args([
            "-I",
            "-c",
            r#"
import json
from gi.repository import Gio
print(json.dumps([(a.get_display_name(), a.get_id(), a.get_categories() or '')
    for a in Gio.AppInfo.get_all()
    if a.should_show() and a.get_id() and hasattr(a, 'get_categories')]))
"#,
        ])
        .output()?;
    if !output.status.success() {
        return Err("Could not read installed apps".into());
    }
    let apps: Vec<(String, String, String)> = serde_json::from_slice(&output.stdout)?;
    let mut keys: Vec<_> = apps
        .into_iter()
        .map(|(label, id, categories)| {
            let icon = categories
                .split(';')
                .find_map(|c| {
                    Some(match c {
                        "Development" => '󰅩',
                        "Graphics" => '󰏘',
                        "Network" => '󰖟',
                        "Audio" | "AudioVideo" => '󰝚',
                        "Game" => '󰊗',
                        "Office" => '󰈙',
                        _ => return None,
                    })
                })
                .unwrap_or('󰣆');
            let quoted = id.replace('\'', "'\\''");
            Key {
                label,
                icon: icon.to_string(),
                command: format!("gtk-launch -- '{quoted}'"),
            }
        })
        .collect();
    keys.sort_by_cached_key(|k| k.label.to_lowercase());
    Ok(keys)
}

pub(super) struct Menu {
    title: &'static str,
    note: &'static str,
    query: TextInput,
    items: Vec<Item>,
    matches: Vec<usize>,
    selected: usize,
    rows: usize,
    offset: usize,
}
impl Menu {
    pub(super) fn actions() -> Self {
        let mut items = Vec::new();
        let mut commands = std::collections::HashSet::new();
        for key in Config::default().pages.into_iter().flat_map(|p| p.keys) {
            if commands.insert(key.command.clone()) {
                items.push(Item::action(key));
            }
        }
        let note = match applications() {
            Ok(keys) => {
                items.extend(keys.into_iter().map(Item::action));
                "Search commands and installed apps"
            }
            Err(_) => "Installed apps unavailable · showing keypad actions",
        };
        Self::new("Choose action", note, items)
    }
    pub(super) fn images(recent: &[String]) -> Self {
        let mut items = vec![Item {
            name: "Browse files…".into(),
            detail: "Choose a PNG or JPEG".into(),
            value: Choice::Browse,
        }];
        items.extend(recent.iter().map(|value| {
            Item {
                name: Path::new(value)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(value)
                    .to_owned(),
                detail: value.clone(),
                value: Choice::Image(value.clone()),
            }
        }));
        Self::new(
            "Recent images",
            "Search recent images or browse files",
            items,
        )
    }
    fn new(title: &'static str, note: &'static str, items: Vec<Item>) -> Self {
        Self {
            title,
            note,
            matches: (0..items.len()).collect(),
            items,
            query: TextInput::new(String::new()),
            selected: 0,
            rows: 1,
            offset: 0,
        }
    }
    fn filter(&mut self) {
        let query = self.query.value.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        self.matches = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let text = format!("{} {}", item.name, item.detail).to_lowercase();
                terms.iter().all(|s| text.contains(s)).then_some(i)
            })
            .collect();
        self.selected = 0;
        self.offset = 0;
    }
    pub(super) fn choice(&self) -> Option<Choice> {
        self.matches
            .get(self.selected)
            .map(|i| self.items[*i].value.clone())
    }
    pub(super) fn paste(&mut self, s: &str) {
        if self.query.insert(s) {
            self.filter();
        }
    }
    pub(super) fn input(&mut self, key: KeyEvent) {
        let last = self.matches.len().saturating_sub(1);
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(self.rows),
            KeyCode::PageDown => self.selected = (self.selected + self.rows).min(last),
            _ if self.query.keypress(key) => self.filter(),
            _ => {}
        }
    }
    pub(super) fn draw(&mut self, f: &mut Frame, rect: Rect, t: &Theme, error: Option<&str>) {
        let base = Style::default().fg(color(t.text)).bg(color(t.bg));
        let accent = base.fg(color(t.accent));
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(format!(" {} ", self.title))
            .style(base)
            .border_style(accent);
        let inside = area(block.inner(rect), 1);
        f.render_widget(block, rect);
        let [search, note, list, detail, help] = Layout::vertical([
            C::Length(1),
            C::Length(1),
            C::Min(1),
            C::Length(1),
            C::Length(1),
        ])
        .areas(inside);
        let [caption, field] = Layout::horizontal([C::Length(8), C::Min(1)]).areas(search);
        f.render_widget(Paragraph::new("Search").style(accent), caption);
        self.query.draw(f, field, base.bg(color(t.panel)), true);
        f.render_widget(Paragraph::new(self.note).style(base.fg(color(t.dim))), note);
        self.rows = list.height as usize;
        self.offset = self
            .offset
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(self.rows));
        for (n, &i) in self
            .matches
            .iter()
            .skip(self.offset)
            .take(self.rows)
            .enumerate()
        {
            let active = self.offset + n == self.selected;
            let row = Rect::new(list.x, list.y + n as u16, list.width, 1);
            f.render_widget(
                Paragraph::new(format!(
                    "{} {}",
                    if active { "›" } else { " " },
                    self.items[i].name
                ))
                .style(if active {
                    bold(base.bg(color(t.select)))
                } else {
                    base
                }),
                row,
            );
        }
        if self.matches.is_empty() {
            f.render_widget(Paragraph::new("No matches").style(base), list);
        }
        let text = error
            .or_else(|| {
                self.matches
                    .get(self.selected)
                    .map(|i| self.items[*i].detail.as_str())
            })
            .unwrap_or("");
        f.render_widget(
            Paragraph::new(text).style(base.fg(color(if error.is_some() {
                t.error
            } else {
                t.dim
            }))),
            detail,
        );
        f.render_widget(
            Paragraph::new("↑↓ Select   Enter Choose   Esc Back").style(accent),
            help,
        );
    }
}
