//! The header at the top of the conversation: logo, model, workspace and status at a glance.

use super::{dot, home_relative};
use crate::state::AppState;
use crate::style::Palette;
use codevello_mcp::McpServerHealth;
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};

const DEFAULT_LOGO: [&str; 3] = [" ▗▖  ▗▖ ", "  ▝▚▞▘  ", "   ▝▘   "];
const IDLE_PULSE: [&str; 6] = ["· ✦ ·", "· ✦ ·", "· ✧ ·", "· · ·", "· ✧ ·", "· ✦ ·"];
const BUSY_PULSE: [&str; 6] = ["✢ ✳ ✶", "✳ ✶ ✻", "✶ ✻ ✽", "✻ ✽ ✶", "✽ ✶ ✳", "✶ ✳ ✢"];
/// The idle pulse breathes slowly: one frame per this many ticks, dimmed on its empty frame.
const IDLE_TICKS_PER_FRAME: usize = 6;
const IDLE_DIM_FRAME: usize = 3;

pub(super) fn lines(state: &AppState, p: &Palette) -> [Line<'static>; 4] {
    let (_, profile) = state.config.active_model_profile();
    // While busy, the logo flashes the accent color on every fourth tick.
    let logo_color = match state.tick % 4 {
        0 if state.is_busy() => p.accent,
        _ => p.primary,
    };
    let separator = || " · ".fg(p.border);

    let mut title = vec![
        logo(state, 0, logo_color),
        state.display_name().to_owned().fg(p.text).bold(),
        format!(" v{}", env!("CARGO_PKG_VERSION")).fg(p.muted),
    ];
    if let Some(badge) = state.badge() {
        let badge = Span::styled(format!(" {badge} "), p.badge(p.primary));
        title.extend(["  ".into(), badge]);
    }
    if state.is_demo() {
        let demo = Span::styled(" demo model ", p.badge(p.accent));
        title.extend(["  ".into(), demo]);
    }
    let model = vec![
        logo(state, 1, logo_color),
        profile.model.clone().fg(p.primary).bold(),
        separator(),
        profile
            .data_boundary
            .label()
            .fg(p.boundary(profile.data_boundary)),
        separator(),
        "● ".fg(p.mode(state.mode)),
        state.mode.label().fg(p.text),
    ];
    let workspace = vec![
        logo(state, 2, p.accent),
        home_relative(&state.workspace_root).fg(p.muted),
    ];
    [title, model, workspace, status(state, p)].map(Line::from)
}

/// One row of the three-line logo; a theme may bring its own.
fn logo(state: &AppState, row: usize, color: Color) -> Span<'static> {
    let art = match &state.theme.branding.logo {
        Some(rows) if rows.len() >= DEFAULT_LOGO.len() => rows[row].as_str(),
        _ => DEFAULT_LOGO[row],
    };
    format!("  {art:<8}  ").fg(color).bold()
}

/// The pulse and the at-a-glance indicators: project rules, MCP servers, theme.
fn status(state: &AppState, p: &Palette) -> Vec<Span<'static>> {
    let indicator = |on: bool, label: String| {
        let color = if on { p.success } else { p.border };
        [dot(on).fg(color), label.fg(p.muted), "   ".into()]
    };
    let connected = state
        .mcp_statuses
        .iter()
        .filter(|server| matches!(server.health, McpServerHealth::Connected { .. }))
        .count();
    let (pulse, pulse_color) = pulse(state, p);

    let mut spans = vec![format!("   {pulse:<7}  ").fg(pulse_color)];
    spans.extend(indicator(
        state.context.has_project_rules(),
        "AGENTS.md".to_owned(),
    ));
    spans.extend(indicator(connected > 0, format!("MCP {connected}")));
    spans.extend(["◆ ".fg(p.primary), state.theme.name.clone().fg(p.muted)]);
    spans
}

fn pulse(state: &AppState, p: &Palette) -> (&'static str, Color) {
    if state.is_busy() {
        return (BUSY_PULSE[state.tick % BUSY_PULSE.len()], p.accent);
    }
    let frame = state.tick / IDLE_TICKS_PER_FRAME % IDLE_PULSE.len();
    let color = if frame == IDLE_DIM_FRAME {
        p.border
    } else {
        p.primary
    };
    (IDLE_PULSE[frame], color)
}
