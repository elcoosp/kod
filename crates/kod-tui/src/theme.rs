//! Color themes for the TUI.
//!
//! The default (`dark`) keeps the exact palette the TUI has always used so
//! existing users see no change; `light` is a higher-contrast variant for
//! bright terminals. A `theme.toml` next to the kod config (`theme = "light"`
//! or a `[theme.colors]` table) overrides the default.

use tuvix::style::Color;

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
    ///
    /// Muted lavender-violet for UI text, borders and highlights on dark
    /// backgrounds. The saturated logo purple (`logo`) is too dark and
    /// too aggressive for that: on `#0F1117` it only reaches 3.31:1
    /// contrast, below the 4.5:1 needed for readable text. This muted
    /// accent keeps the same violet hue (~255 deg) at lower saturation
    /// and higher lightness, reaching 6.82:1.
    pub accent: Color,
    /// The logo purple (`#7C3AED`), kept for brand-only use (splash /
    /// logo marks), never for body text or thin borders on dark.
    pub logo: Color,
    /// The warning color.
    pub warning: Color,
    /// The error color.
    pub error: Color,
    /// The dim text color.
    pub dim: Color,
    /// The inline code color.
    pub code: Color,
    /// The syntax keyword color.
    pub keyword: Color,
    /// Elevated container surface (`#161922`).
    pub surface_elevated: Color,
    /// Primary pill background (`#1C202B`).
    pub pill_bg: Color,
    /// Alternating pill background (`#242938`).
    pub pill_bg_alt: Color,
    /// Structural border color (`#2D3343`).
    pub border: Color,
}

impl Theme {
    /// The Violet Obsidian default theme.
    ///
    /// The violet family is one harmonious ramp, not three unrelated
    /// purples: `logo` `#7C3AED` (brand only) -> `accent` `#A08FE8`
    /// (UI highlights) -> `tool` `#A99CEF` -> `keyword` `#C4B5FD`
    /// (syntax). Surfaces carry a faint violet tint so pills and
    /// borders sit in the same family instead of cold grey.
    #[must_use]
    pub fn violet_obsidian() -> Self {
        Self {
            name: "violet-obsidian".to_string(),
            background: Color::Rgb {
                r: 15,
                g: 17,
                b: 23,
            },
            foreground: Color::Rgb {
                r: 226,
                g: 232,
                b: 240,
            },
            assistant: Color::Rgb {
                r: 226,
                g: 232,
                b: 240,
            },
            user: Color::Rgb {
                r: 52,
                g: 211,
                b: 153,
            },
            system: Color::Rgb {
                r: 148,
                g: 163,
                b: 184,
            },
            tool: Color::Rgb {
                r: 169,
                g: 156,
                b: 239,
            },
            accent: Color::Rgb {
                r: 160,
                g: 143,
                b: 232,
            },
            logo: Color::Rgb {
                r: 124,
                g: 58,
                b: 237,
            },
            warning: Color::Rgb {
                r: 251,
                g: 191,
                b: 36,
            },
            error: Color::Rgb {
                r: 248,
                g: 113,
                b: 113,
            },
            dim: Color::Rgb {
                r: 122,
                g: 138,
                b: 163,
            },
            code: Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            },
            keyword: Color::Rgb {
                r: 196,
                g: 181,
                b: 253,
            },
            surface_elevated: Color::Rgb {
                r: 22,
                g: 25,
                b: 34,
            },
            pill_bg: Color::Rgb {
                r: 30,
                g: 32,
                b: 48,
            },
            pill_bg_alt: Color::Rgb {
                r: 38,
                g: 42,
                b: 61,
            },
            border: Color::Rgb {
                r: 51,
                g: 56,
                b: 79,
            },
        }
    }

    /// The default dark theme.
    #[must_use]
    pub fn dark() -> Self {
        let mut t = Self::violet_obsidian();
        t.name = "dark".to_string();
        t
    }

    /// The light theme.
    #[must_use]
    pub fn light() -> Self {
        Self {
            name: "light".to_string(),
            background: Color::Rgb {
                r: 226,
                g: 232,
                b: 240,
            },
            foreground: Color::Black,
            assistant: Color::Black,
            user: Color::Green,
            system: Color::Yellow,
            tool: Color::Magenta,
            accent: Color::Rgb {
                r: 124,
                g: 58,
                b: 237,
            },
            logo: Color::Rgb {
                r: 124,
                g: 58,
                b: 237,
            },
            warning: Color::Red,
            error: Color::Red,
            dim: Color::Gray,
            code: Color::DarkGray,
            keyword: Color::Blue,
            surface_elevated: Color::Rgb {
                r: 244,
                g: 244,
                b: 245,
            },
            pill_bg: Color::Rgb {
                r: 228,
                g: 228,
                b: 231,
            },
            pill_bg_alt: Color::Rgb {
                r: 212,
                g: 212,
                b: 216,
            },
            border: Color::Rgb {
                r: 212,
                g: 212,
                b: 216,
            },
        }
    }

    /// Look up a theme by name (defaulting to dark).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "light" => Self::light(),
            "violet" | "violet-obsidian" => Self::violet_obsidian(),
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
    dim: Option<String>,
    code: Option<String>,
    keyword: Option<String>,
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
            theme.dim = parse(&c.dim, theme.dim);
            theme.code = parse(&c.code, theme.code);
            theme.keyword = parse(&c.keyword, theme.keyword);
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
        "white" => Some(Color::Rgb {
            r: 226,
            g: 232,
            b: 240,
        }),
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
            Some(Color::Rgb { r: r, g: g, b: b })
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
        assert_eq!(
            t.assistant,
            Color::Rgb {
                r: 226,
                g: 232,
                b: 240
            }
        );
        assert_eq!(t.name, "dark");
    }

    #[test]
    fn assistant_prose_uses_terminal_text_not_accent() {
        let d = Theme::dark();
        let l = Theme::light();
        assert_eq!(
            d.assistant,
            Color::Rgb {
                r: 226,
                g: 232,
                b: 240
            }
        );
        assert_eq!(d.assistant, d.foreground);
        assert_eq!(l.assistant, Color::Black);
        assert_eq!(l.assistant, l.foreground);
        assert_ne!(d.assistant, d.accent);
        assert_ne!(l.assistant, l.accent);
    }

    #[test]
    fn dark_accent_is_muted_lavender_and_logo_keeps_brand_purple() {
        let t = Theme::dark();
        // Brand purple is preserved, but only as `logo` — never as the
        // UI accent, where it was 3.31:1 on the dark background.
        assert_eq!(
            t.logo,
            Color::Rgb {
                r: 124,
                g: 58,
                b: 237
            }
        );
        assert_eq!(
            t.accent,
            Color::Rgb {
                r: 160,
                g: 143,
                b: 232
            }
        );
        assert_eq!(
            t.tool,
            Color::Rgb {
                r: 169,
                g: 156,
                b: 239
            }
        );
        assert_ne!(t.accent, t.logo);
        // The accent is lighter than the logo (sum of channels), which
        // is what makes it readable and less aggressive on dark.
        let lightness = |c: Color| match c {
            Color::Rgb { r, g, b } => u32::from(r) + u32::from(g) + u32::from(b),
            _ => 0,
        };
        assert!(lightness(t.accent) > lightness(t.logo));
        assert!(lightness(t.tool) > lightness(t.accent));
    }

    #[test]
    fn unknown_name_falls_back_to_dark() {
        assert_eq!(Theme::from_name("neon").name, "dark");
        assert_eq!(Theme::from_name("light").name, "light");
    }

    #[test]
    fn parses_named_and_hex_colors() {
        assert_eq!(parse_color("cyan"), Some(Color::Cyan));
        assert_eq!(
            parse_color("#ff0000"),
            Some(Color::Rgb { r: 255, g: 0, b: 0 })
        );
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
        assert_eq!(
            parse_color("#ff0000"),
            Some(Color::Rgb { r: 255, g: 0, b: 0 })
        );
        assert_eq!(
            parse_color("#000000"),
            Some(Color::Rgb { r: 0, g: 0, b: 0 })
        );
        assert_eq!(
            parse_color("#ffffff"),
            Some(Color::Rgb {
                r: 255,
                g: 255,
                b: 255
            })
        );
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
        assert_eq!(
            parse_color("#FF0000"),
            Some(Color::Rgb { r: 255, g: 0, b: 0 })
        );
        assert_eq!(
            parse_color("#Ff0000"),
            Some(Color::Rgb { r: 255, g: 0, b: 0 })
        );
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
