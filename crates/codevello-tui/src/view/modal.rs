//! Dialogs: the theme, model and mode pickers and the help overlay.

use super::{
    dot, feedback, footer_area, home_relative, key_hints, list_row, open_dialog, scroll_position,
    settings, to_u16,
};
use crate::commands::COMMANDS;
use crate::input::KEYS;
use crate::modal::{describe, Modal, ModelOption, ModelPicker, ANSWERS, DECISIONS, MODES};
use crate::state::{AppState, Scroll};
use crate::style::{rgb, Palette};
use crate::text::fit;
use codevello_core::{PermissionMode, Theme};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const HELP_HEIGHT: u16 = 46;
const HELP_KEY_WIDTH: usize = 14;

/// A list dialog: rows, one of them selected, above a footer of notes and key hints.
struct Picker {
    title: &'static str,
    rows: Vec<Line<'static>>,
    selected: usize,
    footer: Vec<Line<'static>>,
}

pub(super) fn draw(frame: &mut Frame, area: Rect, state: &AppState, modal: &Modal, p: &Palette) {
    let picker = match modal {
        Modal::Settings(settings) => return settings::draw(frame, area, state, settings, p),
        Modal::Help(scroll) => return draw_help(frame, area, state, scroll, p),
        Modal::Theme { selected, .. } => theme_picker(state, *selected, p),
        Modal::Model(picker) => model_picker(state, picker, p),
        Modal::Mode { selected } => mode_picker(state, *selected, p),
    };
    draw_picker(frame, area, state, picker, p);
}

fn theme_picker(state: &AppState, selected: usize, p: &Palette) -> Picker {
    let themes = state.themes.list().into_iter().enumerate();
    let rows =
        themes.map(|(i, theme)| theme_row(theme, i == selected, theme.id == state.config.theme, p));
    let custom = home_relative(&state.paths.user_themes_dir);
    let note = format!("Your own themes (*.toml) go in {custom}");
    Picker {
        title: "Theme",
        rows: rows.collect(),
        selected,
        footer: vec![
            note.fg(p.muted).into(),
            picker_keys("preview", "save", "cancel", p),
        ],
    }
}

fn model_picker(state: &AppState, picker: &ModelPicker, p: &Palette) -> Picker {
    let rows = picker.options.iter().enumerate();
    let rows = rows.map(|(i, option)| model_row(option, i == picker.selected, p));
    let pending = picker
        .loading
        .then_some("Asking the endpoint for its models…");
    let answer = feedback(pending, picker.note.as_deref().map(Err), state.tick, p);
    let keys = picker_keys("select", "switch", "close", p);
    Picker {
        title: "Switch model",
        rows: rows.collect(),
        selected: picker.selected,
        footer: answer.into_iter().chain([keys]).collect(),
    }
}

fn mode_picker(state: &AppState, selected: usize, p: &Palette) -> Picker {
    let rows = MODES.iter().enumerate();
    let rows = rows.map(|(i, mode)| mode_row(i, *mode, i == selected, *mode == state.mode, p));
    let note = "Keys 1–3 choose directly. Shift+Tab switches without this dialog.";
    Picker {
        title: "Permission mode",
        rows: rows.collect(),
        selected,
        footer: vec![
            note.fg(p.muted).into(),
            picker_keys("select", "apply", "close", p),
        ],
    }
}

fn picker_keys(
    select: &'static str,
    confirm: &'static str,
    leave: &'static str,
    p: &Palette,
) -> Line<'static> {
    let hints = [
        ("↑↓", p.text, select),
        ("Enter", p.primary, confirm),
        ("Esc", p.text, leave),
    ];
    key_hints(hints, p)
}

/// Sized to its rows, and scrolled so the selection stays in view when they do not all fit.
fn draw_picker(frame: &mut Frame, area: Rect, state: &AppState, picker: Picker, p: &Palette) {
    // Borders, a blank row above the list and one between list and footer.
    let height = to_u16(picker.rows.len() + picker.footer.len() + 4);
    let inner = open_dialog(frame, area, height, picker.title, state, p);
    let [_, list, _, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(to_u16(picker.footer.len())),
    ])
    .areas(inner);

    let width = usize::from(inner.width.saturating_sub(1));
    let first = (picker.selected + 1).saturating_sub(usize::from(list.height));
    let rows = picker.rows.into_iter().skip(first);
    let rows: Vec<Line> = rows.map(|row| fit(row, width)).collect();
    frame.render_widget(Paragraph::new(rows), list);
    let foot = footer_area(foot);
    let footer = picker.footer.into_iter();
    let footer: Vec<Line> = footer.map(|line| fit(line, foot.width.into())).collect();
    frame.render_widget(Paragraph::new(footer), foot);
}

pub(super) fn theme_row(theme: &Theme, selected: bool, saved: bool, p: &Palette) -> Line<'static> {
    let palette = &theme.palette;
    let spans = vec![
        dot(saved).fg(if saved { p.success } else { p.border }),
        "██".fg(rgb(palette.bg)),
        "██".fg(rgb(palette.primary)),
        "██  ".fg(rgb(palette.accent)),
        format!("{:<18}", theme.name).fg(p.text).bold(),
        theme.description.clone().fg(p.muted),
    ];
    list_row(selected, spans, p)
}

fn model_row(option: &ModelOption, selected: bool, p: &Palette) -> Line<'static> {
    let dot_color = if option.is_active {
        p.success
    } else {
        p.border
    };
    let spans = vec![
        dot(option.is_active).fg(dot_color),
        format!("{:<28}", option.model).fg(p.text).bold(),
        option.detail.clone().fg(p.muted),
    ];
    list_row(selected, spans, p)
}

fn mode_row(
    index: usize,
    mode: PermissionMode,
    selected: bool,
    current: bool,
    p: &Palette,
) -> Line<'static> {
    let spans = vec![
        dot(current).fg(p.mode(mode)),
        format!("{}  {:<11}", index + 1, mode.label())
            .fg(p.text)
            .bold(),
        describe(mode).1.fg(p.muted),
    ];
    list_row(selected, spans, p)
}

/// Every key and command, read from the tables that also dispatch them.
fn draw_help(frame: &mut Frame, area: Rect, state: &AppState, scroll: &Scroll, p: &Palette) {
    let inner = open_dialog(frame, area, HELP_HEIGHT, "Help", state, p);
    let [body, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let width = usize::from(inner.width.saturating_sub(1));
    let section = |title: &'static str, rows: Vec<(String, &'static str)>| {
        let title = [
            Line::default(),
            format!("  {title}").fg(p.accent).bold().into(),
        ];
        let rows = rows.into_iter().map(move |(key, text)| {
            let key = format!("    {key:<HELP_KEY_WIDTH$}").fg(p.text).bold();
            fit(Line::from(vec![key, text.fg(p.muted)]), width)
        });
        title.into_iter().chain(rows)
    };
    let joined = |keys: Vec<String>| keys.join(" / ");

    // Keys that do the same thing in two directions share their help text and one row.
    let keys = KEYS.chunk_by(|a, b| a.help == b.help).map(|group| {
        let chords = group.iter().map(|binding| binding.chord.to_string());
        (joined(chords.collect()), group[0].help)
    });
    let commands = COMMANDS
        .iter()
        .map(|spec| (spec.name.to_owned(), spec.description));
    let decisions = DECISIONS.iter().map(|(keys, _, label)| {
        (
            joined(keys.iter().map(ToString::to_string).collect()),
            label.as_ref(),
        )
    });
    let answers = ANSWERS.map(|(keys, _, help)| (keys.to_owned(), help));
    let lines: Vec<Line> = section("Keys", keys.collect())
        .chain(section("Commands", commands.collect()))
        .chain(section(
            "When asked to approve a change",
            decisions.collect(),
        ))
        .chain(section("When the agent asks a question", answers.into()))
        .collect();

    let top = scroll.resolve(lines.len(), body.height);
    let position = scroll_position(top, body.height, lines.len(), p);
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), body);
    let scroll = position.is_some().then_some(("↑↓", p.text, "scroll"));
    let hints = scroll.into_iter().chain([("Esc", p.text, "close")]);
    frame.render_widget(key_hints(hints, p), footer_area(footer));
    frame.render_widget(position.unwrap_or_default(), footer_area(footer));
}
