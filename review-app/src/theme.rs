use gpui::{Rgba, rgb, rgba};

pub const TEXT_META: f32 = 11.0;
pub const TEXT_UI: f32 = 12.0;
pub const TEXT_BODY: f32 = 13.0;
pub const TEXT_TITLE: f32 = 15.0;
pub const MONO_FONT: &str = "SF Mono";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

/// Unified Studio Zinc design tokens (Dark & Light modes).
/// All UI chrome, overlays, scrubber tracks, and semantic badges derive from this struct.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct ShadcnTheme {
    pub mode: ThemeMode,

    // Core surfaces
    pub background: Rgba,
    pub foreground: Rgba,
    pub card: Rgba,
    pub card_hover: Rgba,
    pub card_active: Rgba,
    pub popover: Rgba,
    pub stage_bg: Rgba,

    // Controls & fills
    pub primary: Rgba,
    pub primary_hover: Rgba,
    pub primary_foreground: Rgba,
    pub secondary: Rgba,
    pub secondary_hover: Rgba,
    pub secondary_foreground: Rgba,
    pub muted: Rgba,
    pub muted_foreground: Rgba,
    pub subtle_foreground: Rgba,
    pub seg_active_bg: Rgba,
    pub seg_active_border: Rgba,

    // Borders & inputs
    pub border: Rgba,
    pub border_subtle: Rgba,
    pub input_bg: Rgba,
    pub input_border: Rgba,
    pub ring: Rgba,
    pub selection: Rgba,

    // Unified accent & semantic states
    pub focus_accent: Rgba,
    pub focus_accent_soft: Rgba,
    pub destructive: Rgba,
    pub destructive_soft: Rgba,
    pub success: Rgba,
    pub success_soft: Rgba,
    pub warning: Rgba,
    pub warning_soft: Rgba,
    pub warning_fg: Rgba,

    // Scrubber, overlays & toasts (theme-aware)
    pub scrubber_rail: Rgba,
    pub scrubber_played: Rgba,
    pub scrubber_hover_line: Rgba,
    pub scrubber_tick: Rgba,
    pub playhead_fill: Rgba,
    pub playhead_casing: Rgba,
    pub hud_bg: Rgba,
    pub hud_border: Rgba,
    pub hud_fg: Rgba,
    pub toast_bg: Rgba,
    pub toast_border: Rgba,
    pub toast_fg: Rgba,
    pub toast_action_bg: Rgba,
    pub toast_action_fg: Rgba,
    pub dock_bg: Rgba,
    pub dock_border: Rgba,

    // Quieted editorial timeline layout strip colors
    pub seg_cam: Rgba,
    pub seg_pip: Rgba,
    pub seg_pip_right: Rgba,
    pub seg_screen: Rgba,
    pub seg_graphic: Rgba,
    pub seg_split: Rgba,
    pub seg_other: Rgba,
}

impl ShadcnTheme {
    pub fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            background: rgb(0x0a0a0c),
            foreground: rgb(0xf4f4f6),
            card: rgb(0x111115),
            card_hover: rgb(0x18181e),
            card_active: rgb(0x151923),
            popover: rgb(0x15151a),
            stage_bg: rgb(0x060608),

            primary: rgb(0xf4f4f6),
            primary_hover: rgb(0xe2e2e7),
            primary_foreground: rgb(0x111115),
            secondary: rgb(0x1e1e25),
            secondary_hover: rgb(0x282832),
            secondary_foreground: rgb(0xf4f4f6),
            muted: rgb(0x121216),
            muted_foreground: rgb(0xaeaebb),
            subtle_foreground: rgb(0x8a8a99),
            seg_active_bg: rgb(0x202028),
            seg_active_border: rgb(0x2d2d38),

            border: rgb(0x24242d),
            border_subtle: rgb(0x1a1a22),
            input_bg: rgb(0x0b0b0e),
            input_border: rgb(0x282833),
            ring: rgb(0x60a5fa),
            selection: rgba(0x60a5fa38),

            focus_accent: rgb(0x60a5fa),
            focus_accent_soft: rgba(0x60a5fa22),
            destructive: rgb(0xef4444),
            destructive_soft: rgba(0xef444424),
            success: rgb(0x22c55e),
            success_soft: rgba(0x22c55e22),
            warning: rgb(0xf59e0b),
            warning_soft: rgba(0xf59e0b24),
            warning_fg: rgb(0xfcd34d),

            scrubber_rail: rgb(0x1e1e26),
            scrubber_played: rgba(0xd4d4dc88),
            scrubber_hover_line: rgba(0xf4f4f678),
            scrubber_tick: rgba(0xa1a1ae55),
            playhead_fill: rgb(0xffffff),
            playhead_casing: rgba(0x09090bcc),
            hud_bg: rgba(0x121217eb),
            hud_border: rgba(0xffffff24),
            hud_fg: rgb(0xf4f4f6),
            toast_bg: rgba(0x16161cf5),
            toast_border: rgba(0xffffff24),
            toast_fg: rgb(0xf4f4f6),
            toast_action_bg: rgba(0x60a5fa2b),
            toast_action_fg: rgb(0x93c5fd),
            dock_bg: rgba(0x111116ec),
            dock_border: rgba(0xffffff22),

            seg_cam: rgba(0x3b82f696),
            seg_pip: rgba(0x8b5cf68c),
            seg_pip_right: rgba(0xa855f78c),
            seg_screen: rgba(0x10b9818c),
            seg_graphic: rgba(0x6366f196),
            seg_split: rgba(0xf59e0b8c),
            seg_other: rgba(0x71717a78),
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            background: rgb(0xf2f2f5),
            foreground: rgb(0x111115),
            card: rgb(0xffffff),
            card_hover: rgb(0xf5f5f8),
            card_active: rgb(0xf0f6ff),
            popover: rgb(0xffffff),
            stage_bg: rgb(0x16161b),

            primary: rgb(0x141418),
            primary_hover: rgb(0x272730),
            primary_foreground: rgb(0xfafafa),
            secondary: rgb(0xe7e7ec),
            secondary_hover: rgb(0xdcdce3),
            secondary_foreground: rgb(0x141418),
            muted: rgb(0xeaeaef),
            muted_foreground: rgb(0x474754),
            subtle_foreground: rgb(0x5a5a68),
            seg_active_bg: rgb(0xffffff),
            seg_active_border: rgb(0xdadbe2),

            border: rgb(0xdcdce3),
            border_subtle: rgb(0xe7e7ed),
            input_bg: rgb(0xffffff),
            input_border: rgb(0xd1d1da),
            ring: rgb(0x2563eb),
            selection: rgba(0x2563eb24),

            focus_accent: rgb(0x2563eb),
            focus_accent_soft: rgba(0x2563eb18),
            destructive: rgb(0xdc2626),
            destructive_soft: rgba(0xdc262618),
            success: rgb(0x15803d),
            success_soft: rgba(0x16a34a1a),
            warning: rgb(0xd97706),
            warning_soft: rgba(0xd977061a),
            warning_fg: rgb(0xb45309),

            scrubber_rail: rgb(0xdfdfe7),
            scrubber_played: rgba(0x18181f88),
            scrubber_hover_line: rgba(0x18181f66),
            scrubber_tick: rgba(0x47475466),
            playhead_fill: rgb(0x111115),
            playhead_casing: rgba(0xffffffcc),
            hud_bg: rgba(0x14141aeb),
            hud_border: rgba(0xffffff22),
            hud_fg: rgb(0xfafafa),
            toast_bg: rgba(0x18181ff5),
            toast_border: rgba(0xffffff1e),
            toast_fg: rgb(0xfafafa),
            toast_action_bg: rgba(0x60a5fa2b),
            toast_action_fg: rgb(0x93c5fd),
            dock_bg: rgba(0x111116ec),
            dock_border: rgba(0xffffff22),

            seg_cam: rgba(0x2563ebb0),
            seg_pip: rgba(0x7c3aeda8),
            seg_pip_right: rgba(0x9333eaa8),
            seg_screen: rgba(0x059669a8),
            seg_graphic: rgba(0x4f46e5b0),
            seg_split: rgba(0xd97706a8),
            seg_other: rgba(0x64647088),
        }
    }

    pub fn layout_segment_color(&self, layout: &str) -> Rgba {
        match layout {
            "talking_head" => self.seg_cam,
            "pip" => self.seg_pip,
            "pip_right" => self.seg_pip_right,
            "screen_only" => self.seg_screen,
            "graphic_card" => self.seg_graphic,
            "split" => self.seg_split,
            _ => self.seg_other,
        }
    }

    pub fn layout_dot_color(&self, layout: &str) -> Rgba {
        match layout {
            "talking_head" => rgb(0x3b82f6),
            "pip" => rgb(0x8b5cf6),
            "pip_right" => rgb(0xa855f7),
            "screen_only" => rgb(0x10b981),
            "graphic_card" => rgb(0x6366f1),
            "split" => rgb(0xf59e0b),
            _ => self.muted_foreground,
        }
    }

    /// Subtle, scannable semantic badge colors per note category.
    pub fn tag_badge_colors(&self, tag: &str) -> (Rgba, Rgba) {
        let dark = self.mode == ThemeMode::Dark;
        match tag {
            "Cut / Trim" => {
                if dark {
                    (rgba(0xf43f5e20), rgb(0xfda4af))
                } else {
                    (rgba(0xe11d4816), rgb(0xbe123c))
                }
            }
            "Layout" => {
                if dark {
                    (rgba(0x8b5cf624), rgb(0xc4b5fd))
                } else {
                    (rgba(0x7c3aed16), rgb(0x6d28d9))
                }
            }
            "Audio" => {
                if dark {
                    (rgba(0x06b6d422), rgb(0x67e8f9))
                } else {
                    (rgba(0x0891b216), rgb(0x0e7490))
                }
            }
            "Pacing" => {
                if dark {
                    (rgba(0x3b82f622), rgb(0x93c5fd))
                } else {
                    (rgba(0x2563eb16), rgb(0x1d4ed8))
                }
            }
            "Keep More" => {
                if dark {
                    (rgba(0x10b98122), rgb(0x6ee7b7))
                } else {
                    (rgba(0x05966916), rgb(0x047857))
                }
            }
            _ => (self.secondary, self.muted_foreground),
        }
    }
}
