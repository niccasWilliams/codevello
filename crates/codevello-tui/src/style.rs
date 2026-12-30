//! The active theme resolved to terminal colors, plus the few styles every view shares.

use codevello_agent::ApprovalDecision;
use codevello_core::{DataBoundary, PermissionMode, RgbColor, Theme};
use ratatui::style::{Color, Modifier, Style};

pub(crate) fn rgb(c: RgbColor) -> Color {
    Color::Rgb(c.r, c.g, c.b)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Palette {
    pub bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub primary: Color,
    pub accent: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub diff_add: Color,
    pub diff_add_bg: Color,
    pub diff_remove: Color,
    pub diff_remove_bg: Color,
    pub code_bg: Color,
    pub badge_fg: Color,
}

impl From<&Theme> for Palette {
    fn from(theme: &Theme) -> Self {
        let p = &theme.palette;
        Self {
            bg: rgb(p.bg),
            surface: rgb(p.surface),
            surface_alt: rgb(p.surface_alt),
            border: rgb(p.border),
            text: rgb(p.text),
            muted: rgb(p.text_muted),
            primary: rgb(p.primary),
            accent: rgb(p.accent),
            success: rgb(p.success),
            warning: rgb(p.warning),
            error: rgb(p.error),
            diff_add: rgb(p.diff_add),
            diff_add_bg: rgb(p.diff_add_bg),
            diff_remove: rgb(p.diff_remove),
            diff_remove_bg: rgb(p.diff_remove_bg),
            code_bg: rgb(p.code_bg),
            badge_fg: rgb(p.badge_fg),
        }
    }
}

impl Palette {
    /// Inverted label on a colored background, used for key caps and tags.
    pub fn badge(&self, bg: Color) -> Style {
        Style::new()
            .fg(self.badge_fg)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    }

    /// Text that is being edited in place.
    pub fn editing(&self) -> Style {
        Style::new()
            .fg(self.warning)
            .bg(self.code_bg)
            .add_modifier(Modifier::BOLD)
    }

    pub fn row_bg(&self, selected: bool) -> Color {
        if selected {
            self.surface_alt
        } else {
            self.surface
        }
    }

    pub fn mode(&self, mode: PermissionMode) -> Color {
        match mode {
            PermissionMode::ReadOnly => self.accent,
            PermissionMode::AskOnWrite => self.warning,
            PermissionMode::Auto => self.error,
        }
    }

    pub fn decision(&self, decision: ApprovalDecision) -> Color {
        match decision {
            ApprovalDecision::AllowOnce => self.success,
            ApprovalDecision::AllowForSession
            | ApprovalDecision::AllowAlike
            | ApprovalDecision::AllowAlways => self.accent,
            ApprovalDecision::Deny => self.error,
        }
    }

    pub fn boundary(&self, boundary: DataBoundary) -> Color {
        match boundary {
            DataBoundary::Local => self.success,
            DataBoundary::Internal => self.accent,
            DataBoundary::External => self.warning,
        }
    }
}
