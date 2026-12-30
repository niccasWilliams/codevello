//! The settings dialog: tab bar, field rows, help and status, key hints.

use super::modal::theme_row;
use super::{
    dot, feedback, footer_area, home_relative, key_hints, list_row, open_dialog, to_u16, wrapped,
};
use crate::settings::{model_list, Field, Settings, Tab};
use crate::state::AppState;
use crate::style::Palette;
use crate::text::fit;
use codevello_core::{AuthType, Effort, ImageInput, WireApi};
use codevello_mcp::McpServerHealth;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const HEIGHT: u16 = 24;
const LABEL_WIDTH: usize = 22;
const SECTION_INDENT: &str = "    ";

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    state: &AppState,
    settings: &Settings,
    p: &Palette,
) {
    let inner = open_dialog(frame, area, HEIGHT, "Settings", state, p);
    let [tabs, rows, info, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(3),
        Constraint::Length(1),
    ])
    .areas(inner);
    let fields = settings.fields(&state.themes);
    let width = usize::from(inner.width.saturating_sub(1));

    let [tab_row, rule] = tab_bar(settings.tab, tabs.width, p);
    frame.render_widget(Paragraph::new(vec![fit(tab_row, width), rule]), tabs);
    let (field_rows, focused) = field_rows(state, settings, &fields, p);
    let field_rows: Vec<Line> = field_rows.into_iter().map(|row| fit(row, width)).collect();
    // A dialog shorter than its rows scrolls just far enough to show the focused one.
    let top = to_u16((focused + 1).saturating_sub(usize::from(rows.height)));
    frame.render_widget(Paragraph::new(field_rows).scroll((top, 0)), rows);

    let help = fields
        .get(settings.selected)
        .map_or("", |field| field.text().1);
    let pending = settings.testing.then_some("Testing the connection…");
    let status = settings.status.as_ref();
    let status = status.map(|status| status.as_deref().map_err(String::as_str));
    let mut info_lines = vec![Line::from(help.fg(p.muted))];
    info_lines.extend(feedback(pending, status, state.tick, p));
    frame.render_widget(wrapped(info_lines).bg(p.code_bg), info);

    let footer = footer_area(footer);
    frame.render_widget(fit(footer_hints(settings, p), footer.width.into()), footer);
}

/// The tabs, and the rule below them that is drawn heavier under the active one.
fn tab_bar(active: Tab, width: u16, p: &Palette) -> [Line<'static>; 2] {
    let mut tabs = vec![Span::raw("  ")];
    let mut rule = vec!["──".fg(p.border)];
    for tab in Tab::ALL {
        let label = format!(" {} ", tab.label());
        let (label, stroke, color) = if tab == active {
            (Span::styled(label, p.badge(p.primary)), "━", p.primary)
        } else {
            (label.fg(p.muted), "─", p.border)
        };
        rule.extend([stroke.repeat(label.width()).fg(color), "──".fg(p.border)]);
        tabs.extend([label, "  ".into()]);
    }
    let used: usize = rule.iter().map(Span::width).sum();
    rule.push(
        "─"
            .repeat(usize::from(width).saturating_sub(used))
            .fg(p.border),
    );
    [Line::from(tabs), Line::from(rule)]
}

fn field_rows(
    state: &AppState,
    settings: &Settings,
    fields: &[Field],
    p: &Palette,
) -> (Vec<Line<'static>>, usize) {
    let mut rows = vec![Line::default()];
    let mut focused = 0;
    for (index, field) in fields.iter().enumerate() {
        let selected = index == settings.selected;
        match field {
            Field::Provider => rows.extend([
                Line::default(),
                format!("{SECTION_INDENT}Advanced").fg(p.muted).into(),
            ]),
            Field::Seasonal => rows.push(Line::default()),
            _ => {}
        }
        if selected {
            focused = rows.len();
        }
        rows.push(match field {
            Field::Theme(id) => {
                let saved = state.config.theme == *id;
                theme_row(&state.themes.get(id), selected, saved, p)
            }
            Field::DefaultMode => labelled(field, selected, mode_switch(state, p), p),
            _ => {
                let mut value = vec![value_span(field, state, settings, p)];
                if field.is_locked(state.floor) {
                    value.push("  · set by your organisation".fg(p.muted));
                }
                labelled(field, selected, value, p)
            }
        });
    }

    if let Some(edit) = &settings.editing {
        if edit.field == Field::NewConnection {
            let name = Span::styled(format!("{}▏", edit.buffer), p.editing());
            rows.extend([Line::default(), labelled(&edit.field, true, vec![name], p)]);
            focused = rows.len() - 1;
        }
    }
    if settings.tab == Tab::Preferences {
        rows.extend(mcp_and_paths(state, p));
    }
    (rows, focused)
}

fn labelled(
    field: &Field,
    selected: bool,
    value: Vec<Span<'static>>,
    p: &Palette,
) -> Line<'static> {
    let label = format!("{:<LABEL_WIDTH$}", field.text().0).fg(p.text);
    let mut spans = vec![if selected { label.bold() } else { label }];
    spans.extend(value);
    list_row(selected, spans, p)
}

fn value_span(field: &Field, state: &AppState, settings: &Settings, p: &Palette) -> Span<'static> {
    match &settings.editing {
        Some(edit) if edit.field == *field => {
            let shown = if *field == Field::ApiKey {
                "•".repeat(edit.buffer.chars().count())
            } else {
                edit.buffer.clone()
            };
            Span::styled(format!("{shown}▏"), p.editing())
        }
        _ => value(field, state, settings.has_api_key, p),
    }
}

/// The default mode as a switch with the current choice marked.
fn mode_switch(state: &AppState, p: &Palette) -> Vec<Span<'static>> {
    let current = state.config.security.default_mode;
    let choices = crate::modal::DEFAULT_MODES.iter().flat_map(|&mode| {
        let color = if mode == current {
            p.mode(mode)
        } else {
            p.muted
        };
        [
            dot(mode == current).fg(color),
            format!("{}   ", mode.label()).fg(color),
        ]
    });
    choices.collect()
}

fn value(field: &Field, state: &AppState, has_api_key: bool, p: &Palette) -> Span<'static> {
    let config = &state.config;
    let security = &config.security;
    let (name, profile) = config.active_model_profile();
    let switch = |on: bool, on_color: Color, off_color: Color| {
        if on {
            "● on".fg(on_color)
        } else {
            "○ off".fg(off_color)
        }
    };
    let optional = |value: &Option<String>, placeholder: &str| {
        value.as_deref().unwrap_or(placeholder).to_owned()
    };
    match field {
        Field::ActiveConnection => {
            let label = profile.effective_label(name);
            let position = config.profiles.keys().position(|key| key == name);
            let (position, saved) = (position.map_or(1, |i| i + 1), config.profiles.len());
            format!("{label} ({name})  ·  {position} of {saved}").fg(p.primary)
        }
        Field::NewConnection => Span::default(),
        Field::BaseUrl => profile.base_url.clone().fg(p.text),
        Field::Model => profile.model.clone().fg(p.primary),
        Field::Models => model_list(profile).fg(p.accent),
        Field::ApiKey if profile.auth_type == AuthType::None => "not needed".fg(p.muted),
        Field::ApiKey if has_api_key => "● stored in the OS keychain".fg(p.success),
        Field::ApiKey => "○ missing · Enter to set".fg(p.warning),
        Field::Provider => profile.provider.label().fg(p.text),
        Field::AuthScheme => profile.auth_type.label().fg(p.text),
        Field::AuthHeader => optional(&profile.auth_header_name, "(default)").fg(p.muted),
        Field::TokenParameter => token_parameter(profile.use_max_completion_tokens).fg(p.accent),
        Field::Route => match profile.wire_api {
            WireApi::Auto => "auto",
            WireApi::Chat => "/chat/completions",
            WireApi::Responses => "/responses",
        }
        .fg(p.accent),
        Field::Images => match profile.images {
            ImageInput::Auto => "auto",
            ImageInput::Yes => "yes",
            ImageInput::No => "no",
        }
        .fg(p.accent),
        Field::Effort => profile
            .reasoning_effort
            .map_or("model default", Effort::as_str)
            .fg(p.accent),
        Field::Boundary => profile
            .data_boundary
            .label()
            .fg(p.boundary(profile.data_boundary)),
        Field::Theme(id) => id.clone().fg(p.text),
        Field::Seasonal => config.seasonal_effect.label().fg(p.accent),
        Field::BrandName => {
            let default = format!("{} (default)", state.brand.display_name);
            optional(&config.branding.display_name, &default).fg(p.text)
        }
        Field::BrandBadge => optional(&config.branding.badge, "(none)").fg(p.muted),
        Field::DefaultMode => security
            .default_mode
            .label()
            .fg(p.mode(security.default_mode)),
        Field::ConfirmDiffs => switch(security.require_diff_confirmation, p.success, p.warning),
        Field::AllowShell => switch(security.allow_shell_commands, p.warning, p.success),
        Field::AuditMcp => switch(security.audit_mcp_calls, p.success, p.muted),
        Field::OtherRepositories => switch(security.allow_other_repositories, p.warning, p.success),
        Field::ReadableFolders => match security.readable_folders.as_slice() {
            [] => "none".fg(p.muted),
            folders => folders.join("; ").fg(p.text),
        },
        Field::Language => config.preferences.language.clone().fg(p.text),
        Field::ResponseStyle => config.preferences.response_style.clone().fg(p.text),
        Field::DocsDir => match &config.preferences.docs_dir {
            Some(folder) => folder.clone().fg(p.text),
            None => "not set".fg(p.muted),
        },
        Field::ShowThinking => switch(config.preferences.show_thinking, p.accent, p.muted),
    }
}

fn token_parameter(use_max_completion_tokens: Option<bool>) -> &'static str {
    match use_max_completion_tokens {
        None => "auto",
        Some(true) => "max_completion_tokens",
        Some(false) => "max_tokens",
    }
}

fn mcp_and_paths(state: &AppState, p: &Palette) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::default(),
        format!("{SECTION_INDENT}MCP servers and paths")
            .fg(p.accent)
            .bold()
            .into(),
    ];
    if state.mcp_statuses.is_empty() {
        lines.push(
            format!("{SECTION_INDENT}○ No MCP servers configured")
                .fg(p.muted)
                .into(),
        );
    }
    lines.extend(state.mcp_statuses.iter().map(|server| {
        let (icon, color) = match server.health {
            McpServerHealth::Connected { .. } => ("●", p.success),
            McpServerHealth::AuthRequired { .. } => ("◐", p.warning),
            McpServerHealth::Error { .. } => ("✗", p.error),
            McpServerHealth::Disabled | McpServerHealth::Starting => ("○", p.border),
        };
        Line::from(vec![
            format!("{SECTION_INDENT}{icon} ").fg(color),
            format!("{} [{}]", server.name, server.transport_label).fg(p.text),
        ])
    }));
    let paths = [
        ("Config", &state.paths.user_config_file),
        ("Themes", &state.paths.user_themes_dir),
    ];
    lines.extend(paths.map(|(label, path)| {
        let path = home_relative(path);
        format!("{SECTION_INDENT}{label}:  {path}")
            .fg(p.muted)
            .into()
    }));
    lines
}

fn footer_hints(settings: &Settings, p: &Palette) -> Line<'static> {
    if settings.editing.is_some() {
        return key_hints([("Enter", p.primary, "save"), ("Esc", p.text, "cancel")], p);
    }
    let mut hints = vec![("←→", p.text, "tabs"), ("Enter", p.primary, "change")];
    if settings.tab == Tab::Connection {
        let advanced = if settings.show_advanced {
            "less"
        } else {
            "more"
        };
        hints.extend([
            ("n", p.text, "new"),
            ("t", p.text, "test"),
            ("e", p.text, advanced),
        ]);
    }
    hints.push(("Esc", p.text, "close"));
    key_hints(hints, p)
}
