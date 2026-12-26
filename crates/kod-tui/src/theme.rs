//! Color themes for the TUI.
//!
//! Two presets ship: `dark` (the default "aurora" slate palette) and
//! `light`, a higher-contrast variant for bright terminals. Both are
//! semantic: widgets ask for `accent`, `surface`, `success`, ... and
//! never hardcode an ANSI colour. A `theme.toml` next to the kod config
//! (`theme = "light"` or a `[theme.colors]` table) overrides any slot.

use ratatui::style::Color;

/// Full palette consumed by the widgets. Every color has a fixed default so
/// a partial `theme.toml` still renders sensibly.
#[derive(Debug, Clone)]
pub struct Theme {
    /// The theme name.
    pub name: String,
    /// The background color.
    pub background: Color,
    /// The foreground color.
    pub foreground: Color,
    /// The assistant text color.
    pub assistant: Color,
    /// The user text color.
    pub user: Color,
    /// The system text color.
    pub system: Color,
    /// The tool-row text color.
    pub tool: Color,
    /// The accent color.
    pub accent: Color,
    /// The warning color.
    pub warning: Color,
    /// The error color.
    pub error: Color,
    /// The success color.
    pub success: Color,
    /// The dim text color.
    pub dim: Color,
    /// Secondary body text, brighter than `dim` and quieter than `foreground`.
    pub muted: Color,
    /// The inline code color.
    pub code: Color,
    /// The syntax keyword color.
    pub keyword: Color,
    /// Elevated bar and panel background (header, overlay chrome).
    pub surface: Color,
    /// Higher-contrast surface for chips, the prompt bar and inputs.
    pub surface_alt: Color,
    /// Hairline borders and rails.
    pub border: Color,
}

impl Theme {
    /// The default dark theme.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            name: "dark".to_string(),
            background: Color::Rgb(11, 15, 25),
            foreground: Color::Rgb(203, 213, 225),
            assistant: Color::Rgb(203, 213, 225),
            user: Color::Rgb(129, 140, 248),
            system: Color::Rgb(251, 191, 36),
            tool: Color::Rgb(196, 181, 253),
            accent: Color::Rgb(125, 211, 252),
            warning: Color::Rgb(251, 191, 36),
            error: Color::Rgb(251, 113, 133),
            success: Color::Rgb(52, 211, 153),
            dim: Color::Rgb(100, 116, 139),
            muted: Color::Rgb(148, 163, 184),
            code: Color::Rgb(110, 231, 183),
            keyword: Color::Rgb(196, 181, 253),
            surface: Color::Rgb(17, 24, 39),
            surface_alt: Color::Rgb(30, 41, 59),
            border: Color::Rgb(71, 85, 105),
        }
    }

    /// The light theme.
    #[must_use]
    pub fn light() -> Self {
        Self {
            name: "light".to_string(),
            background: Color::Rgb(250, 251, 253),
            foreground: Color::Rgb(30, 41, 59),
            assistant: Color::Rgb(30, 41, 59),
            user: Color::Rgb(79, 70, 229),
            system: Color::Rgb(180, 83, 9),
            tool: Color::Rgb(124, 58, 237),
            accent: Color::Rgb(2, 132, 199),
            warning: Color::Rgb(180, 83, 9),
            error: Color::Rgb(220, 38, 38),
            success: Color::Rgb(5, 150, 105),
            dim: Color::Rgb(100, 116, 139),
            muted: Color::Rgb(71, 85, 105),
            code: Color::Rgb(15, 118, 110),
            keyword: Color::Rgb(124, 58, 237),
            surface: Color::Rgb(241, 245, 249),
            surface_alt: Color::Rgb(226, 232, 240),
            border: Color::Rgb(180, 193, 210),
        }
    }

    /// Look up a theme by name (defaulting to dark).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "light" => Self::light(),
            _ => Self::dark(),
        }
    }

    /// Best-effort load: `theme = "light"` (or a full `[theme]` table) in the
    /// kod config dir, or a `.kod-theme.toml` in the current project.
    /// Anything unreadable falls back to `dark` — theming must never break
    /// startup.
    #[must_use]
    pub fn load() -> Self {
        let paths: [std::path::PathBuf; 2] = [
            std::path::PathBuf::from(".kod-theme.toml"),
            dirs::config_dir()
                .map(|d| d.join("kod").join("theme.toml"))
                .unwrap_or_default(),
        ];
        for path in &paths {
            if path.as_os_str().is_empty() {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(path) {
                if let Ok(parsed) = toml::from_str::<ThemeFile>(&raw) {
                    return parsed.into_theme();
                }
                // Also accept a bare `theme = "light"` line.
                if let Ok(simple) = toml::from_str::<SimpleTheme>(&raw) {
                    return Self::from_name(&simple.theme);
                }
            }
        }
        Self::dark()
    }
}

#[derive(Debug, serde::Deserialize)]
struct SimpleTheme {
    #[serde(default)]
    theme: String,
}

#[derive(Debug, serde::Deserialize)]
struct ThemeFile {
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    colors: Option<ThemeColors>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct ThemeColors {
    background: Option<String>,
    foreground: Option<String>,
    assistant: Option<String>,
    user: Option<String>,
    system: Option<String>,
    tool: Option<String>,
    accent: Option<String>,
    warning: Option<String>,
    error: Option<String>,
    success: Option<String>,
    dim: Option<String>,
    muted: Option<String>,
    code: Option<String>,
    keyword: Option<String>,
    surface: Option<String>,
    surface_alt: Option<String>,
    border: Option<String>,
}

impl ThemeFile {
    fn into_theme(self) -> Theme {
        let mut theme = Theme::from_name(self.theme.as_deref().unwrap_or("dark"));
        if let Some(c) = self.colors {
            let parse =
                |s: &Option<String>, cur: Color| s.as_deref().and_then(parse_color).unwrap_or(cur);
            theme.background = parse(&c.background, theme.background);
            theme.foreground = parse(&c.foreground, theme.foreground);
            theme.assistant = parse(&c.assistant, theme.assistant);
            theme.user = parse(&c.user, theme.user);
            theme.system = parse(&c.system, theme.system);
            theme.tool = parse(&c.tool, theme.tool);
            theme.accent = parse(&c.accent, theme.accent);
            theme.warning = parse(&c.warning, theme.warning);
            theme.error = parse(&c.error, theme.error);
            theme.success = parse(&c.success, theme.success);
            theme.dim = parse(&c.dim, theme.dim);
            theme.muted = parse(&c.muted, theme.muted);
            theme.code = parse(&c.code, theme.code);
            theme.keyword = parse(&c.keyword, theme.keyword);
            theme.surface = parse(&c.surface, theme.surface);
            theme.surface_alt = parse(&c.surface_alt, theme.surface_alt);
            theme.border = parse(&c.border, theme.border);
        }
        theme
    }
}

fn parse_color(s: &str) -> Option<Color> {
    match s.trim().to_ascii_lowercase().as_str() {
        "black" => Some(Color::Black),
        "red" => Some(Color::Red),
        "green" => Some(Color::Green),
        "yellow" => Some(Color::Yellow),
        "blue" => Some(Color::Blue),
        "magenta" => Some(Color::Magenta),
        "cyan" => Some(Color::Cyan),
        "white" => Some(Color::White),
        "gray" | "grey" => Some(Color::Gray),
        "darkgray" | "dark-gray" | "dark_grey" => Some(Color::DarkGray),
        // Bug-hunt: the guard was `s.starts_with('#') && s.len() == 7`
        // followed by fixed-offset slices `&s[1..3]`, `&s[3..5]`,
        // `&s[5..7]`. Byte 7 length does not imply the string is
        // ASCII — `"#aébcd"` is 7 bytes (the `é` is 2) and byte index
        // 3 lands inside `é`, panicking with "byte index 3 is not a
        // char boundary".
        //
        // Hex digits are always ASCII, so any non-ASCII payload would
        // fail `from_str_radix(_, 16)` below anyway. Gating on
        // `is_ascii()` makes the early-return path identical to the
        // eventual parse failure while making the slices safe by
        // construction.
        s if s.starts_with('#') && s.len() == 7 && s.is_ascii() => {
            let r = u8::from_str_radix(&s[1..3], 16).ok()?;
            let g = u8::from_str_radix(&s[3..5], 16).ok()?;
            let b = u8::from_str_radix(&s[5..7], 16).ok()?;
            Some(Color::Rgb(r, g, b))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_is_default_palette() {
        let t = Theme::dark();
        assert_eq!(t.assistant, Color::Rgb(203, 213, 225));
        assert_eq!(t.name, "dark");
    }

    #[test]
    fn assistant_prose_uses_terminal_text_not_accent() {
        let d = Theme::dark();
        let l = Theme::light();
        assert_eq!(d.assistant, Color::Rgb(203, 213, 225));
        assert_eq!(d.assistant, d.foreground);
        assert_eq!(l.assistant, Color::Rgb(30, 41, 59));
        assert_eq!(l.assistant, l.foreground);
        assert_ne!(d.assistant, d.accent);
        assert_ne!(l.assistant, l.accent);
    }

    #[test]
    fn semantic_slots_are_all_distinct_per_preset() {
        for t in [Theme::dark(), Theme::light()] {
            assert_ne!(t.surface, t.background, "surface must lift off the bg");
            assert_ne!(t.surface_alt, t.surface, "alt surface is a step up");
            assert_ne!(t.border, t.surface_alt, "border must separate");
            assert_ne!(t.muted, t.dim, "muted gives a second text tier");
            assert_ne!(t.success, t.error);
            assert_ne!(t.success, t.accent);
        }
    }

    #[test]
    fn unknown_name_falls_back_to_dark() {
        assert_eq!(Theme::from_name("neon").name, "dark");
        assert_eq!(Theme::from_name("light").name, "light");
    }

    #[test]
    fn parses_named_and_hex_colors() {
        assert_eq!(parse_color("cyan"), Some(Color::Cyan));
        assert_eq!(parse_color("#ff0000"), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(parse_color("nope"), None);
    }
}

#[cfg(test)]
mod coverage_color_parsing {
    //! `parse_color` is the loader's only input parser. A silent
    //! failure (returning `None` for a valid color) makes a theme
    //! partially applied without a warning; a permissive one
    //! (accepting malformed hex) sets a color the terminal cannot
    //! render, and the widget falls back to a default that looks
    //! like a bug.
    use super::*;

    #[test]
    fn named_colors_parse_case_insensitively() {
        for name in ["RED", "Red", "red"] {
            assert_eq!(parse_color(name), Some(Color::Red), "{name}");
        }
        for name in ["CYAN", "Cyan", "cyan"] {
            assert_eq!(parse_color(name), Some(Color::Cyan), "{name}");
        }
    }

    #[test]
    fn leading_and_trailing_whitespace_is_trimmed() {
        assert_eq!(parse_color("  red  "), Some(Color::Red));
        assert_eq!(parse_color("\tblue\n"), Some(Color::Blue));
    }

    #[test]
    fn dark_gray_accepts_the_three_spellings() {
        for name in ["darkgray", "dark-gray", "dark_grey"] {
            assert_eq!(parse_color(name), Some(Color::DarkGray), "{name}");
        }
        // And the base gray.
        for name in ["gray", "grey"] {
            assert_eq!(parse_color(name), Some(Color::Gray), "{name}");
        }
    }

    #[test]
    fn hex_requires_exactly_six_digits() {
        // A three-digit hex (#f00) is valid CSS but not accepted
        // here; a regression that accepted it would silently set a
        // color from the wrong digits.
        assert_eq!(parse_color("#ff0000"), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(parse_color("#000000"), Some(Color::Rgb(0, 0, 0)));
        assert_eq!(parse_color("#ffffff"), Some(Color::Rgb(255, 255, 255)));
        // Wrong length.
        assert_eq!(parse_color("#f00"), None);
        assert_eq!(parse_color("#ff00001"), None);
    }

    #[test]
    fn hex_requires_the_hash_prefix() {
        assert_eq!(parse_color("ff0000"), None);
    }

    #[test]
    fn hex_digits_must_be_valid_hex() {
        assert_eq!(parse_color("#gg0000"), None);
        assert_eq!(parse_color("#ff00zz"), None);
        assert_eq!(parse_color("#ff 000"), None);
    }

    #[test]
    fn hex_is_case_insensitive() {
        assert_eq!(parse_color("#FF0000"), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(parse_color("#Ff0000"), Some(Color::Rgb(255, 0, 0)));
    }

    /// Guard: `parse_color` must not slice mid-char. The pre-fix
    /// shape guarded with `s.len() == 7` then sliced `&s[1..3]`,
    /// `&s[3..5]`, `&s[5..7]`. A 7-byte string that starts with
    /// `#` but contains a multibyte char at bytes 2..4 (e.g. `é` =
    /// `0xC3 0xA9`) makes byte 3 a mid-char offset — the slice
    /// panics with "byte index 3 is not a char boundary".
    #[test]
    fn parse_color_handles_non_ascii_length_7_strings() {
        // `#` (1) + `a` (1) + `é` (2 bytes, 0xC3 0xA9) + `bcd` (3) = 7 bytes.
        let _ = parse_color("#a\u{00E9}bcd");
        // A few more 7-byte shapes with a multibyte char at each of the
        // three interior boundaries.
        let _ = parse_color("#\u{00E9}12345");
        let _ = parse_color("#12\u{00E9}45");
        let _ = parse_color("#1234\u{00E9}");
    }

    #[test]
    fn unknown_name_returns_none() {
        assert_eq!(parse_color("chartreuse"), None);
        assert_eq!(parse_color(""), None);
        assert_eq!(parse_color("reset"), None);
    }

    #[test]
    fn from_name_is_light_on_exact_match_only() {
        // The match is on the lowercased trimmed name, so " light"
        // and "Light" both work but "lighting" does not.
        assert_eq!(Theme::from_name("light").name, "light");
        assert_eq!(Theme::from_name("LIGHT").name, "light");
        assert_eq!(Theme::from_name("  light  ").name, "light");
        assert_eq!(Theme::from_name("lighting").name, "dark");
        assert_eq!(Theme::from_name("").name, "dark");
    }

    #[test]
    fn light_and_dark_have_distinct_palettes() {
        let d = Theme::dark();
        let l = Theme::light();
        assert_ne!(d.assistant, l.assistant);
        assert_ne!(d.background, l.background);
        assert_eq!(d.name, "dark");
        assert_eq!(l.name, "light");
    }

    #[test]
    fn default_theme_matches_dark() {
        // The three ways to get "the default" — `Theme::dark()`,
        // `Theme::from_name("dark")`, `Theme::from_name("unknown")`
        // — must agree, or a typo in a config file silently produces
        // a palette nothing else uses.
        assert_eq!(Theme::dark().assistant, Theme::from_name("dark").assistant);
        assert_eq!(
            Theme::dark().assistant,
            Theme::from_name("no-such-theme").assistant,
        );
    }
}
