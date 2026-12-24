use gpui::{Rgba, rgb, rgba};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

/// Authentic shadcn/ui Zinc design tokens (Dark & Light modes).
#[derive(Clone, Copy, Debug)]
pub struct ShadcnTheme {
    pub mode: ThemeMode,
    pub background: Rgba,
    pub foreground: Rgba,
    pub card: Rgba,
    pub card_hover: Rgba,
    pub popover: Rgba,
    pub primary: Rgba,
    pub primary_hover: Rgba,
    pub primary_foreground: Rgba,
    pub secondary: Rgba,
    pub secondary_hover: Rgba,
    pub secondary_foreground: Rgba,
    pub muted: Rgba,
    pub muted_foreground: Rgba,
    pub accent: Rgba,
    pub accent_foreground: Rgba,
    pub border: Rgba,
    pub input_bg: Rgba,
    pub input_border: Rgba,
    pub ring: Rgba,
    pub destructive: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub selection: Rgba,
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
            background: rgb(0x09090b),         // zinc-950
            foreground: rgb(0xfafafa),         // zinc-50
            card: rgb(0x111114),               // elevated zinc-950/900
            card_hover: rgb(0x18181b),         // zinc-900
            popover: rgb(0x09090b),            // zinc-950
            primary: rgb(0xfafafa),            // zinc-50
            primary_hover: rgb(0xe4e4e7),      // zinc-200
            primary_foreground: rgb(0x18181b), // zinc-900
            secondary: rgb(0x27272a),          // zinc-800
            secondary_hover: rgb(0x3f3f46),    // zinc-700
            secondary_foreground: rgb(0xfafafa),
            muted: rgb(0x18181b),              // zinc-900
            muted_foreground: rgb(0xa1a1aa),   // zinc-400
            accent: rgb(0x27272a),             // zinc-800
            accent_foreground: rgb(0xfafafa),
            border: rgb(0x27272a),             // zinc-800
            input_bg: rgb(0x09090b),           // zinc-950
            input_border: rgb(0x27272a),       // zinc-800
            ring: rgb(0xd4d4d8),               // zinc-300
            destructive: rgb(0xef4444),        // red-500
            success: rgb(0x22c55e),            // green-500
            warning: rgb(0xf59e0b),            // amber-500
            selection: rgba(0xfafafa33),
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            background: rgb(0xffffff),         // white
            foreground: rgb(0x09090b),         // zinc-950
            card: rgb(0xffffff),               // white
            card_hover: rgb(0xf4f4f5),         // zinc-100
            popover: rgb(0xffffff),
            primary: rgb(0x18181b),            // zinc-900
            primary_hover: rgb(0x27272a),      // zinc-800
            primary_foreground: rgb(0xfafafa), // zinc-50
            secondary: rgb(0xf4f4f5),          // zinc-100
            secondary_hover: rgb(0xe4e4e7),    // zinc-200
            secondary_foreground: rgb(0x18181b),
            muted: rgb(0xf4f4f5),              // zinc-100
            muted_foreground: rgb(0x71717a),   // zinc-500
            accent: rgb(0xf4f4f5),             // zinc-100
            accent_foreground: rgb(0x18181b),
            border: rgb(0xe4e4e7),             // zinc-200
            input_bg: rgb(0xffffff),
            input_border: rgb(0xe4e4e7),       // zinc-200
            ring: rgb(0x18181b),               // zinc-900
            destructive: rgb(0xef4444),        // red-500
            success: rgb(0x16a34a),            // green-600
            warning: rgb(0xd97706),            // amber-600
            selection: rgba(0x18181b26),
        }
    }
}
