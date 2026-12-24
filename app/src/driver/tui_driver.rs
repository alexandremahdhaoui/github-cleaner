// Copyright 2026 Alexandre Mahdhaoui
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use ghc_core::controller::{
    place_name, usage_by_place, CleanResult, Cleaner, Planner, SavedPlan, Scanner,
};
use ghc_core::types::{
    CleanOutcome, ItemKey, Kind, PlanEntry, Policy, Removal, Rule, ScanSnapshot, StoredItem,
};
use ghc_core::util::human_bytes;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use super::scan_text::count_text;
use crate::util::{age_text, utc_minute};

const ACCENT: Color = Color::Cyan;
const DELETE: Color = Color::Red;
const QUIET: Color = Color::DarkGray;
const SEGMENT_COLORS: [Color; 5] = [
    Color::Cyan,
    Color::Magenta,
    Color::Yellow,
    Color::Blue,
    Color::Green,
];
const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];
const GB: u64 = 1_000_000_000;

fn quiet(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(QUIET))
}

fn bold(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().add_modifier(Modifier::BOLD))
}

fn key_hints(hints: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (key, action) in hints {
        spans.push(bold(key.to_string()));
        spans.push(quiet(format!(" {action}   ")));
    }
    Line::from(spans)
}

fn size_span(bytes: Option<u64>) -> Span<'static> {
    let style = match bytes {
        Some(b) if b >= 10 * GB => Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
        Some(b) if b >= GB => Style::default().add_modifier(Modifier::BOLD),
        Some(b) if b >= 100_000_000 => Style::default(),
        _ => Style::default().fg(QUIET),
    };
    let text = bytes.map_or_else(|| "unknown".to_string(), human_bytes);
    Span::styled(format!("{text:>9}"), style)
}

fn strip(segments: &[(u64, Color)], total: u64, width: usize) -> Line<'static> {
    let mut spans = Vec::new();
    let mut used = 0;
    for (bytes, color) in segments {
        let share = match total {
            0 => 0,
            _ => ((*bytes as f64 / total as f64) * width as f64).round() as usize,
        }
        .min(width - used);
        used += share;
        if share > 0 {
            spans.push(Span::styled("█".repeat(share), Style::default().fg(*color)));
        }
    }
    spans.push(quiet("░".repeat(width - used)));
    Line::from(spans)
}

fn with_terminal<T>(body: impl FnOnce(&mut DefaultTerminal) -> Result<T>) -> Result<T> {
    let mut terminal = ratatui::init();
    let result = body(&mut terminal);
    ratatui::restore();
    result
}

fn next_key() -> Result<Option<KeyCode>> {
    match event::read().context("reading a terminal event")? {
        Event::Key(key) if key.kind == KeyEventKind::Press => {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                return Ok(Some(KeyCode::Char('q')));
            }
            Ok(Some(key.code))
        }
        _ => Ok(None),
    }
}

fn wait_with_spinner<T: Send>(
    terminal: &mut DefaultTerminal,
    title: impl Fn() -> String,
    may_quit: bool,
    work: impl FnOnce() -> T + Send,
) -> Result<T> {
    let started = Instant::now();
    thread::scope(|scope| {
        let handle = scope.spawn(work);
        let mut tick = 0;
        while !handle.is_finished() {
            terminal
                .draw(|frame| draw_waiting(frame, &title(), tick, started.elapsed(), may_quit))
                .context("drawing the progress view")?;
            if event::poll(Duration::from_millis(120)).context("polling terminal events")? {
                if let (Some(KeyCode::Char('q')), true) = (next_key()?, may_quit) {
                    ratatui::restore();
                    std::process::exit(130);
                }
            }
            tick += 1;
        }
        handle
            .join()
            .map_err(|_| anyhow!("{}: the work panicked", title()))
    })
}

fn draw_waiting(frame: &mut Frame, title: &str, tick: usize, elapsed: Duration, may_quit: bool) {
    let hint = match may_quit {
        true => "     q quits",
        false => "     keep this terminal open until the deletes finish",
    };
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(SPINNER[tick % SPINNER.len()], Style::default().fg(ACCENT)),
            Span::raw("  "),
            Span::raw(title.to_string()),
        ]),
        Line::from(vec![
            quiet(format!("   {} s", elapsed.as_secs())),
            quiet(hint),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines), padded(frame.area()));
}

fn padded(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(2),
        ..area
    }
}

fn render_scrolled(
    frame: &mut Frame,
    area: Rect,
    mut lines: Vec<Line<'static>>,
    cursor_line: Option<usize>,
    offset: &mut usize,
) {
    let height = usize::from(area.height).max(1);
    if let Some(cursor) = cursor_line {
        if cursor < *offset {
            *offset = cursor;
        }
        if cursor >= *offset + height {
            *offset = cursor + 1 - height;
        }
        if let Some(line) = lines.get_mut(cursor) {
            *line = line
                .clone()
                .patch_style(Style::default().add_modifier(Modifier::REVERSED));
        }
    }
    let scroll = u16::try_from(*offset).unwrap_or(u16::MAX);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), area);
}

fn move_cursor(cursor: &mut usize, key: KeyCode, len: usize) {
    if len == 0 {
        return;
    }
    *cursor = match key {
        KeyCode::Up | KeyCode::Char('k') => cursor.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => (*cursor + 1).min(len - 1),
        KeyCode::PageUp => cursor.saturating_sub(20),
        KeyCode::PageDown => (*cursor + 20).min(len - 1),
        KeyCode::Home => 0,
        KeyCode::End => len - 1,
        _ => *cursor,
    };
}

fn frame_layout(frame: &Frame, header: u16) -> [Rect; 3] {
    Layout::vertical([
        Constraint::Length(header),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(padded(frame.area()))
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Continue,
    Quit,
    Run,
}

struct ScanRow {
    key: String,
    depth: usize,
    label: String,
    bytes: Option<u64>,
    note: String,
    expandable: bool,
}

struct ScanView {
    snapshot: ScanSnapshot,
    expanded: HashSet<String>,
    cursor: usize,
    offset: usize,
}

impl ScanView {
    fn new(snapshot: ScanSnapshot) -> Self {
        Self {
            snapshot,
            expanded: HashSet::new(),
            cursor: 0,
            offset: 0,
        }
    }

    fn rows(&self) -> Vec<ScanRow> {
        let mut rows = Vec::new();
        for place in usage_by_place(&self.snapshot) {
            let place_key = place.name.clone();
            rows.push(ScanRow {
                key: place_key.clone(),
                depth: 0,
                label: place.name.clone(),
                bytes: Some(place.bytes),
                note: count_text(&place),
                expandable: true,
            });
            if !self.expanded.contains(&place_key) {
                continue;
            }
            for kind in &place.children {
                let kind_key = format!("{place_key}\n{}", kind.name);
                rows.push(ScanRow {
                    key: kind_key.clone(),
                    depth: 1,
                    label: kind.name.clone(),
                    bytes: Some(kind.bytes),
                    note: count_text(kind),
                    expandable: true,
                });
                if self.expanded.contains(&kind_key) {
                    rows.extend(self.item_rows(&place.name, &kind.name));
                }
            }
        }
        rows
    }

    fn item_rows(&self, place: &str, kind: &str) -> Vec<ScanRow> {
        let mut items: Vec<&StoredItem> = self
            .snapshot
            .items
            .iter()
            .filter(|item| item.kind.label() == kind && !item.is_image_part())
            .filter(|item| place_name(&self.snapshot.account, item) == place)
            .collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.known_bytes()));
        items
            .into_iter()
            .map(|item| ScanRow {
                key: String::new(),
                depth: 2,
                label: item.title(),
                bytes: item.bytes,
                note: format!("{} old", age_text(self.snapshot.taken_at, item.created_at)),
                expandable: false,
            })
            .collect()
    }

    fn handle(&mut self, key: KeyCode) -> Action {
        let rows = self.rows();
        match key {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right | KeyCode::Left => {
                if let Some(row) = rows.get(self.cursor).filter(|row| row.expandable) {
                    if !self.expanded.remove(&row.key) {
                        self.expanded.insert(row.key.clone());
                    }
                }
            }
            _ => move_cursor(&mut self.cursor, key, rows.len()),
        }
        Action::Continue
    }

    fn render(&mut self, frame: &mut Frame) {
        let places = usage_by_place(&self.snapshot);
        let total: u64 = places.iter().map(|place| place.bytes).sum();
        let [header, body, footer] = frame_layout(frame, 5);
        let top: Vec<(u64, Color)> = places
            .iter()
            .zip(SEGMENT_COLORS)
            .map(|(place, color)| (place.bytes, color))
            .collect();
        let legend: Vec<Span> = places
            .iter()
            .zip(SEGMENT_COLORS)
            .flat_map(|(place, color)| {
                [
                    Span::styled("█ ", Style::default().fg(color)),
                    quiet(format!("{}   ", place.name)),
                ]
            })
            .collect();
        let failures = match self.snapshot.failures.len() {
            0 => quiet(""),
            count => Span::styled(
                format!("   {count} places could not be read"),
                Style::default().fg(DELETE),
            ),
        };
        let head = vec![
            Line::from(vec![
                bold(format!(
                    "{} holds {}",
                    self.snapshot.account,
                    human_bytes(total)
                )),
                quiet(format!(
                    " in {} items, scanned {}",
                    self.snapshot.items.len(),
                    utc_minute(self.snapshot.taken_at)
                )),
                failures,
            ]),
            Line::from(""),
            strip(&top, total, usize::from(header.width)),
            Line::from(legend),
        ];
        frame.render_widget(Paragraph::new(head), header);
        let lines = self.rows().iter().map(scan_row_line).collect();
        render_scrolled(frame, body, lines, Some(self.cursor), &mut self.offset);
        let hints = key_hints(&[("↑↓", "move"), ("enter", "open or close"), ("q", "quit")]);
        frame.render_widget(Paragraph::new(hints), footer);
    }
}

fn scan_row_line(row: &ScanRow) -> Line<'static> {
    let label = match row.depth {
        0 => bold(row.label.clone()),
        _ => Span::raw(row.label.clone()),
    };
    Line::from(vec![
        Span::raw("  ".repeat(row.depth)),
        size_span(row.bytes),
        Span::raw("  "),
        label,
        quiet(format!("   {}", row.note)),
    ])
}

#[derive(Debug, PartialEq, Eq)]
enum Stage {
    Select,
    Confirm,
    Done,
}

struct CleanView {
    saved: SavedPlan,
    policy: Policy,
    log_path: String,
    rows: Vec<usize>,
    selected: HashSet<ItemKey>,
    typed: String,
    results: Vec<CleanResult>,
    stage: Stage,
    cursor: usize,
    offset: usize,
}

impl CleanView {
    fn new(saved: SavedPlan, policy: Policy, log_path: String) -> Self {
        let has_rule = |entry: &PlanEntry| {
            entry
                .refusal
                .as_ref()
                .is_none_or(|refusal| refusal.rule != Rule::NoRule)
        };
        let rows = (0..saved.plan.entries.len())
            .filter(|index| {
                let entry = &saved.plan.entries[*index];
                has_rule(entry) && !entry.item.is_image_part()
            })
            .collect();
        Self {
            saved,
            policy,
            log_path,
            rows,
            selected: HashSet::new(),
            typed: String::new(),
            results: Vec::new(),
            stage: Stage::Select,
            cursor: 0,
            offset: 0,
        }
    }

    fn entry(&self, row: usize) -> &PlanEntry {
        &self.saved.plan.entries[self.rows[row]]
    }

    fn handle(&mut self, key: KeyCode) -> Action {
        match self.stage {
            Stage::Select => self.handle_select(key),
            Stage::Confirm => self.handle_confirm(key),
            Stage::Done => match key {
                KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
                _ => {
                    move_cursor(&mut self.cursor, key, self.results.len() + 2);
                    Action::Continue
                }
            },
        }
    }

    fn handle_select(&mut self, key: KeyCode) -> Action {
        match key {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
            KeyCode::Char(' ') | KeyCode::Enter => {
                if let Some(entry) = self.rows.get(self.cursor).map(|_| self.entry(self.cursor)) {
                    let key = entry.item.key();
                    if entry.refusal.is_none() && !self.selected.remove(&key) {
                        self.selected.insert(key);
                    }
                }
            }
            KeyCode::Char('a') => {
                self.selected = self.saved.plan.selectable().map(StoredItem::key).collect();
            }
            KeyCode::Char('n') => self.selected.clear(),
            KeyCode::Char('y') if !self.selected.is_empty() => {
                self.typed.clear();
                self.stage = Stage::Confirm;
            }
            _ => move_cursor(&mut self.cursor, key, self.rows.len()),
        }
        Action::Continue
    }

    fn handle_confirm(&mut self, key: KeyCode) -> Action {
        match key {
            KeyCode::Esc => self.stage = Stage::Select,
            KeyCode::Backspace => {
                self.typed.pop();
            }
            KeyCode::Char(c) => self.typed.push(c),
            KeyCode::Enter if self.typed == self.saved.plan.account => return Action::Run,
            _ => {}
        }
        Action::Continue
    }

    fn finish(&mut self, results: Vec<CleanResult>) {
        self.results = results;
        self.stage = Stage::Done;
        self.cursor = 0;
        self.offset = 0;
    }

    fn going_count(&self) -> usize {
        self.saved.plan.going(&self.selected).len()
    }

    fn header_lines(&self) -> Vec<Line<'static>> {
        let plan = &self.saved.plan;
        let selectable = plan.selectable().count();
        vec![
            Line::from(vec![
                bold(format!("Cleanup plan for {}", plan.account)),
                quiet(format!(
                    ", from the scan of {}",
                    utc_minute(plan.scan_taken_at)
                )),
            ]),
            Line::from(vec![
                Span::styled(
                    format!(
                        "{} of {selectable} selected, {} freed",
                        self.selected.len(),
                        human_bytes(plan.freed_bytes_of(&self.selected))
                    ),
                    Style::default().fg(ACCENT),
                ),
                quiet(format!(
                    "   {} image parts go with the selected images",
                    self.going_count() - self.selected.len()
                )),
            ]),
            Line::from(quiet(format!("plan file {}", self.saved.path))),
            Line::from(""),
        ]
    }

    fn select_lines(&self) -> (Vec<Line<'static>>, Option<usize>) {
        let plan = &self.saved.plan;
        let mut lines = Vec::new();
        let mut cursor_line = None;
        let mut group: Option<(Kind, &str)> = None;
        for (row, index) in self.rows.iter().enumerate() {
            let entry = &plan.entries[*index];
            let item = &entry.item;
            if group != Some((item.kind, item.place.as_str())) {
                group = Some((item.kind, item.place.as_str()));
                let rule = self
                    .policy
                    .rule_for(item.kind, &item.place)
                    .map(|rule| {
                        format!(
                            "older than {} days, keep the newest {}",
                            rule.max_age_days, rule.keep_newest
                        )
                    })
                    .unwrap_or_default();
                lines.push(Line::from(vec![
                    bold(format!(
                        "{}, {}",
                        place_name(&plan.account, item),
                        item.kind.label()
                    )),
                    quiet(format!("   {rule}")),
                ]));
            }
            if row == self.cursor {
                cursor_line = Some(lines.len());
            }
            lines.push(self.entry_line(entry));
        }
        if self.rows.is_empty() {
            lines.push(Line::from(
                "No rule of the config names a place that holds items, so the plan is empty.",
            ));
        }
        (lines, cursor_line)
    }

    fn entry_line(&self, entry: &PlanEntry) -> Line<'static> {
        let item = &entry.item;
        let age = age_text(self.saved.plan.made_at, item.created_at);
        match &entry.refusal {
            None => {
                let mark = match self.selected.contains(&item.key()) {
                    true => Span::styled("  [x] ", Style::default().fg(DELETE)),
                    false => Span::raw("  [ ] "),
                };
                Line::from(vec![
                    mark,
                    size_span(item.bytes),
                    Span::raw(format!("  {}", item.title())),
                    quiet(format!("   {age} old")),
                ])
            }
            Some(refusal) => Line::from(vec![
                quiet("  kept "),
                size_span(item.bytes),
                quiet(format!(
                    "  {}   {}: {}",
                    item.title(),
                    refusal.rule.name(),
                    refusal.detail
                )),
            ]),
        }
    }

    fn done_lines(&self) -> Vec<Line<'static>> {
        let count = |wanted: fn(&CleanOutcome) -> bool| {
            self.results
                .iter()
                .filter(|(_, outcome)| wanted(outcome))
                .count()
        };
        let mut lines = vec![
            Line::from(bold(format!(
                "{} deleted, {} already gone, {} refused by a guard, {} failed",
                count(|o| matches!(o, CleanOutcome::Removed(Removal::Deleted))),
                count(|o| matches!(o, CleanOutcome::Removed(Removal::Gone))),
                count(|o| matches!(o, CleanOutcome::Refused(_))),
                count(|o| matches!(o, CleanOutcome::Failed(_))),
            ))),
            Line::from(quiet(format!("delete log {}", self.log_path))),
        ];
        for (item, outcome) in &self.results {
            let what = format!(
                "{} {}",
                place_name(&self.saved.plan.account, item),
                item.title()
            );
            lines.push(match outcome {
                CleanOutcome::Removed(Removal::Deleted) => {
                    Line::from(vec![quiet("  deleted  "), Span::raw(what)])
                }
                CleanOutcome::Removed(Removal::Gone) => {
                    Line::from(vec![quiet("  gone     "), Span::raw(what)])
                }
                CleanOutcome::Refused(refusal) => Line::from(vec![
                    Span::styled("  refused  ", Style::default().fg(ACCENT)),
                    Span::raw(what),
                    quiet(format!("   {}: {}", refusal.rule.name(), refusal.detail)),
                ]),
                CleanOutcome::Failed(reason) => Line::from(vec![
                    Span::styled("  failed   ", Style::default().fg(DELETE)),
                    Span::raw(what),
                    quiet(format!("   {reason}")),
                ]),
            });
        }
        lines
    }

    fn render(&mut self, frame: &mut Frame) {
        let [header, body, footer] = frame_layout(frame, 4);
        match self.stage {
            Stage::Select => {
                frame.render_widget(Paragraph::new(self.header_lines()), header);
                let (lines, cursor_line) = self.select_lines();
                render_scrolled(frame, body, lines, cursor_line, &mut self.offset);
                let hints = key_hints(&[
                    ("↑↓", "move"),
                    ("space", "select"),
                    ("a", "all"),
                    ("n", "none"),
                    ("y", "delete the selection"),
                    ("q", "quit"),
                ]);
                frame.render_widget(Paragraph::new(hints), footer);
            }
            Stage::Confirm => {
                frame.render_widget(Paragraph::new(self.header_lines()), header);
                let lines = vec![
                    Line::from(Span::styled(
                        format!(
                            "This deletes {} items from GitHub. GitHub has no undo.",
                            self.going_count()
                        ),
                        Style::default().fg(DELETE).add_modifier(Modifier::BOLD),
                    )),
                    Line::from(""),
                    Line::from(format!(
                        "Type the account name {} and press enter.",
                        self.saved.plan.account
                    )),
                    Line::from(vec![Span::raw("> "), bold(self.typed.clone())]),
                ];
                frame.render_widget(Paragraph::new(lines), body);
                let hints = key_hints(&[("enter", "delete"), ("esc", "back")]);
                frame.render_widget(Paragraph::new(hints), footer);
            }
            Stage::Done => {
                let lines = self.done_lines();
                let area = header.union(body);
                render_scrolled(frame, area, lines, Some(self.cursor), &mut self.offset);
                let hints = key_hints(&[("↑↓", "move"), ("q", "quit")]);
                frame.render_widget(Paragraph::new(hints), footer);
            }
        }
    }
}

pub fn run_scan(scanner: &dyn Scanner) -> Result<()> {
    with_terminal(|terminal| {
        let title = || "Reading every repo and image of your GitHub account".to_string();
        let snapshot = wait_with_spinner(terminal, title, true, || scanner.scan())?
            .context("scanning GitHub")?;
        let mut view = ScanView::new(snapshot);
        loop {
            terminal
                .draw(|frame| view.render(frame))
                .context("drawing the scan view")?;
            let Some(key) = next_key()? else {
                continue;
            };
            if view.handle(key) == Action::Quit {
                return Ok(());
            }
        }
    })
}

fn wants_the_saved_scan(terminal: &mut DefaultTerminal, saved: &ScanSnapshot) -> Result<bool> {
    loop {
        let lines = vec![
            Line::from(""),
            Line::from(bold(format!(
                "A scan of {} from {} is saved.",
                saved.account,
                utc_minute(saved.taken_at)
            ))),
            Line::from(""),
            key_hints(&[("u", "use that scan"), ("s", "scan again"), ("q", "quit")]),
        ];
        terminal
            .draw(|frame| frame.render_widget(Paragraph::new(lines), padded(frame.area())))
            .context("drawing the scan choice")?;
        match next_key()? {
            Some(KeyCode::Char('u')) => return Ok(true),
            Some(KeyCode::Char('s')) => return Ok(false),
            Some(KeyCode::Char('q') | KeyCode::Esc) => {
                ratatui::restore();
                std::process::exit(130);
            }
            _ => {}
        }
    }
}

fn plan_for_the_view(
    terminal: &mut DefaultTerminal,
    scanner: &dyn Scanner,
    planner: &dyn Planner,
    plan_path: Option<&str>,
) -> Result<SavedPlan> {
    if let Some(path) = plan_path {
        return planner.load_plan(path).context("loading the plan file");
    }
    let saved = planner.recent_scan().context("reading the saved scans")?;
    let reuse = match &saved {
        Some(scan) => wants_the_saved_scan(terminal, scan)?,
        None => false,
    };
    let snapshot = match (saved, reuse) {
        (Some(scan), true) => scan,
        _ => {
            let title = || "Reading every repo and image of your GitHub account".to_string();
            wait_with_spinner(terminal, title, true, || scanner.scan())?
                .context("scanning GitHub")?
        }
    };
    planner.plan(&snapshot).context("building the cleanup plan")
}

pub fn run_clean(
    scanner: &dyn Scanner,
    planner: &dyn Planner,
    cleaner: &dyn Cleaner,
    policy: &Policy,
    log_path: &str,
    plan_path: Option<&str>,
) -> Result<()> {
    with_terminal(|terminal| {
        let saved = plan_for_the_view(terminal, scanner, planner, plan_path)?;
        let mut view = CleanView::new(saved, policy.clone(), log_path.to_string());
        loop {
            terminal
                .draw(|frame| view.render(frame))
                .context("drawing the clean view")?;
            let Some(key) = next_key()? else {
                continue;
            };
            match view.handle(key) {
                Action::Quit => return Ok(()),
                Action::Continue => {}
                Action::Run => {
                    let total = view.going_count();
                    let done = AtomicUsize::new(0);
                    let title = || {
                        format!(
                            "Deleting from GitHub: {} of {total} checked",
                            done.load(Ordering::SeqCst)
                        )
                    };
                    let results = wait_with_spinner(terminal, title, false, || {
                        cleaner.clean(&view.saved.plan, &view.selected, &mut |_, _| {
                            done.fetch_add(1, Ordering::SeqCst);
                        })
                    })?
                    .context("cleaning GitHub")?;
                    view.finish(results);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use ghc_core::types::{CleanRule, CleanupPlan, Refusal};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;

    const DAY: i64 = 86_400;

    fn entry(id: u64, tag: &str, refusal: Option<Rule>) -> PlanEntry {
        PlanEntry {
            item: StoredItem {
                kind: Kind::Release,
                place: "tool".into(),
                id,
                name: tag.into(),
                bytes: Some(2 * GB),
                created_at: 0,
                tags: vec![tag.into()],
                parts: vec![],
                blobs: vec![],
                latest: false,
            },
            refusal: refusal.map(|rule| Refusal {
                rule,
                detail: "detail".into(),
            }),
        }
    }

    fn view() -> CleanView {
        let policy = Policy::new(vec![CleanRule {
            kind: Kind::Release,
            place: "tool".into(),
            max_age_days: 30,
            keep_newest: 1,
        }])
        .unwrap();
        let mut hidden = entry(9, "v0", Some(Rule::NoRule));
        hidden.item.place = "other".into();
        let plan = CleanupPlan {
            account: "octo".into(),
            scan_taken_at: 0,
            made_at: 400 * DAY,
            entries: vec![
                hidden,
                entry(3, "v3", Some(Rule::NewestKept)),
                entry(2, "v2", None),
                entry(1, "v1", None),
            ],
        };
        let saved = SavedPlan {
            plan,
            path: "/state/plans/plan.json".into(),
        };
        CleanView::new(saved, policy, "/state/deleted.jsonl".into())
    }

    fn screen(view: &mut CleanView) -> String {
        let mut terminal = Terminal::new(TestBackend::new(110, 14)).unwrap();
        terminal.draw(|frame| view.render(frame)).unwrap();
        format!("{}", terminal.backend())
    }

    fn type_text(view: &mut CleanView, text: &str) {
        for c in text.chars() {
            assert_eq!(view.handle(KeyCode::Char(c)), Action::Continue);
        }
    }

    #[test]
    fn nothing_is_selected_at_first_and_a_kept_entry_can_never_be_selected() {
        let mut view = view();
        assert_eq!(view.rows.len(), 3);
        assert!(view.selected.is_empty());
        view.handle(KeyCode::Char(' '));
        assert!(view.selected.is_empty(), "the cursor is on the kept v3");
        assert_eq!(view.handle(KeyCode::Char('y')), Action::Continue);
        assert_eq!(
            view.stage,
            Stage::Select,
            "y does nothing with no selection"
        );
        view.handle(KeyCode::Down);
        view.handle(KeyCode::Char(' '));
        assert_eq!(view.selected.len(), 1);
        view.handle(KeyCode::Char('a'));
        assert_eq!(view.selected.len(), 2);
        view.handle(KeyCode::Char('n'));
        assert!(view.selected.is_empty());
    }

    #[test]
    fn a_delete_starts_only_after_the_account_name_is_typed_in_full() {
        let mut view = view();
        view.handle(KeyCode::Char('a'));
        view.handle(KeyCode::Char('y'));
        assert_eq!(view.stage, Stage::Confirm);
        assert_eq!(view.handle(KeyCode::Enter), Action::Continue);
        type_text(&mut view, "oct");
        assert_eq!(view.handle(KeyCode::Enter), Action::Continue);
        type_text(&mut view, "oq");
        assert_eq!(view.handle(KeyCode::Enter), Action::Continue);
        view.handle(KeyCode::Backspace);
        assert_eq!(view.handle(KeyCode::Enter), Action::Run);
        view.handle(KeyCode::Esc);
        assert_eq!(view.stage, Stage::Select);
    }

    #[test]
    fn the_select_screen_shows_the_rule_the_kept_reason_and_the_freed_size() {
        let mut view = view();
        view.handle(KeyCode::Down);
        view.handle(KeyCode::Char(' '));
        let text = screen(&mut view);
        for expected in [
            "Cleanup plan for octo",
            "1 of 2 selected, 2.0 GB freed",
            "plan file /state/plans/plan.json",
            "tool, releases   older than 30 days, keep the newest 1",
            "kept    2.0 GB  v3   newest-kept: detail",
            "[x]    2.0 GB  v2   400 days old",
            "[ ]    2.0 GB  v1   400 days old",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in\n{text}");
        }
        assert!(!text.contains("v0"), "an entry with no rule is not listed");
    }

    #[test]
    fn the_confirm_and_done_screens_say_what_happens_and_what_happened() {
        let mut view = view();
        view.handle(KeyCode::Char('a'));
        view.handle(KeyCode::Char('y'));
        let confirm = screen(&mut view);
        assert!(confirm.contains("This deletes 2 items from GitHub. GitHub has no undo."));
        assert!(confirm.contains("Type the account name octo and press enter."));

        let item = |index: usize| view.saved.plan.entries[index].item.clone();
        let results = vec![
            (item(2), CleanOutcome::Removed(Removal::Deleted)),
            (
                item(3),
                CleanOutcome::Refused(Refusal {
                    rule: Rule::ChangedSincePlan,
                    detail: "GitHub now reports another size".into(),
                }),
            ),
        ];
        view.finish(results);
        let done = screen(&mut view);
        for expected in [
            "1 deleted, 0 already gone, 1 refused by a guard, 0 failed",
            "delete log /state/deleted.jsonl",
            "deleted  tool v2",
            "refused  tool v1   changed-since-plan: GitHub now reports another size",
        ] {
            assert!(done.contains(expected), "missing {expected:?} in\n{done}");
        }
        assert_eq!(view.handle(KeyCode::Char('q')), Action::Quit);
    }

    #[test]
    fn the_scan_view_opens_a_place_and_then_a_kind() {
        let item = |id: u64, bytes: u64| StoredItem {
            kind: Kind::Release,
            place: "tool".into(),
            id,
            name: format!("v{id}"),
            bytes: Some(bytes),
            created_at: 0,
            tags: vec![format!("v{id}")],
            parts: vec![],
            blobs: vec![],
            latest: false,
        };
        let mut view = ScanView::new(ScanSnapshot {
            account: "octo".into(),
            taken_at: 3 * DAY,
            items: vec![item(1, GB), item(2, 3 * GB)],
            ..ScanSnapshot::default()
        });
        assert_eq!(view.rows().len(), 1);
        view.handle(KeyCode::Enter);
        view.handle(KeyCode::Down);
        view.handle(KeyCode::Enter);
        let labels: Vec<String> = view.rows().iter().map(|row| row.label.clone()).collect();
        assert_eq!(labels, vec!["tool", "releases", "v2", "v1"]);
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|frame| view.render(frame)).unwrap();
        let text = format!("{}", terminal.backend());
        assert!(text.contains("octo holds 4.0 GB in 2 items"), "{text}");
        assert!(text.contains("3.0 GB  v2   3 days old"), "{text}");
        view.handle(KeyCode::Up);
        view.handle(KeyCode::Enter);
        assert_eq!(view.rows().len(), 1);
        assert_eq!(view.handle(KeyCode::Char('q')), Action::Quit);
    }
}
