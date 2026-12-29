//! Contextual badge & icon classifier for agent activity steps (thinking + tool calls).
//!
//! Resolves shell commands (unwrapping env vars, sudo, npx/pnpm/npm/uvx, and
//! chained `&&`/`;`/`|` pipelines) into dedicated Nerd Font v3 tool icons
//! (Vitest, ESLint, Jest, Vite, Prettier, Biome, Go, Node, Rust, Python, Docker, Git)
//! with crisp Unicode fallbacks and signature RGB colors.

use tuvix::style::Color;

/// Visual metadata for a single step in the activity pill rail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepBadge {
    /// Nerd Font v3 glyph.
    pub nerd_icon: &'static str,
    /// Fallback ASCII/Unicode symbol when Nerd Fonts are disabled.
    pub fallback_icon: &'static str,
    /// Signature accent color for the tool or runtime.
    pub color: Color,
    /// Short human-readable status label (e.g. `"Vitest: vitest run"`).
    pub label: String,
}

impl StepBadge {
    /// Pick the active glyph based on whether Nerd Fonts are enabled.
    #[must_use]
    pub fn icon(&self, nerd_fonts: bool) -> &'static str {
        if nerd_fonts {
            self.nerd_icon
        } else {
            self.fallback_icon
        }
    }
}

/// Badge for a reasoning / thinking step.
#[must_use]
pub fn thinking_badge() -> StepBadge {
    StepBadge {
        nerd_icon: "\u{f48e}", //    nf-md-brain
        fallback_icon: "◈",
        color: Color::Rgb {
            r: 196,
            g: 181,
            b: 253,
        }, // Soft lavender (#C4B5FD)
        label: "Thinking...".to_string(),
    }
}

/// Classify a tool call from its name, brief/arguments, and error state.
#[must_use]
pub fn classify_tool(tool_name: &str, brief: &str, is_error: bool) -> StepBadge {
    if is_error {
        let short = truncate(&compact_brief(tool_name, brief), 40);
        return StepBadge {
            nerd_icon: "\u{f00d}", //    nf-md-close_circle
            fallback_icon: "✗",
            color: Color::Rgb {
                r: 248,
                g: 113,
                b: 113,
            }, // Coral red (#F87171)
            label: format!("Failed: {short}"),
        };
    }

    let args = brief.strip_prefix(tool_name).unwrap_or(brief).trim();

    match tool_name {
        "execute_command" | "bash" | "sh" | "run_command" => classify_shell_command(args),
        "read_file" | "view_file" => classify_file_op(
            args,
            "Reading",
            "\u{e612}", //    nf-md-book_open_page_variant
            "📖",
            Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            }, // Sky cyan (#38BDF8)
        ),
        "write_file" | "patch_file" | "edit_file" => classify_file_op(
            args,
            "Editing",
            "\u{e640}", //    nf-md-pencil
            "✎",
            Color::Rgb {
                r: 52,
                g: 211,
                b: 153,
            }, // Emerald (#34D399)
        ),
        "list_files" | "tree" => StepBadge {
            nerd_icon: "\u{e5ff}", //    nf-md-folder
            fallback_icon: "📁",
            color: Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            },
            label: format!("Listing {}", truncate(strip_kv_prefix(args), 36)),
        },
        "grep" | "search_files" | "find_files" | "codebase_search" | "repomap" => StepBadge {
            nerd_icon: "\u{e60b}", //    nf-md-magnify
            fallback_icon: "⌕",
            color: Color::Rgb {
                r: 192,
                g: 132,
                b: 252,
            },
            label: format!("Searching {}", truncate(strip_kv_prefix(args), 36)),
        },
        "git_diff" | "git_status" | "git_commit" | "git_log" | "git_branch_create" => StepBadge {
            nerd_icon: "\u{e702}", //    nf-md-git
            fallback_icon: "⎇",
            color: Color::Rgb {
                r: 251,
                g: 146,
                b: 60,
            },
            label: format!("Git: {}", truncate(&compact_brief(tool_name, brief), 36)),
        },
        "web_fetch" | "web_search" => StepBadge {
            nerd_icon: "\u{f0ac}", //    nf-md-web
            fallback_icon: "🌐",
            color: Color::Rgb {
                r: 96,
                g: 165,
                b: 250,
            },
            label: format!("Fetching {}", truncate(strip_kv_prefix(args), 36)),
        },
        "ask_user" => StepBadge {
            nerd_icon: "\u{f128}", //    nf-md-help_circle
            fallback_icon: "?",
            color: Color::Rgb {
                r: 251,
                g: 191,
                b: 36,
            },
            label: "Waiting for input".to_string(),
        },
        _ => StepBadge {
            nerd_icon: "\u{e615}", //    nf-md-cog
            fallback_icon: "⚙",
            // Muted tool violet (#A99CEF), matching theme.tool — the old
            // saturated #8B5CF6 leaked the aggressive logo purple here.
            color: Color::Rgb {
                r: 169,
                g: 156,
                b: 239,
            },
            label: truncate(&compact_brief(tool_name, brief), 40),
        },
    }
}

/// Classify a shell command string into a dedicated tool or runtime badge.
#[must_use]
pub fn classify_shell_command(raw_args: &str) -> StepBadge {
    let cmd = strip_kv_prefix(raw_args).trim();
    if cmd.is_empty() {
        return badge(
            "\u{e795}",
            ">_",
            Color::Rgb {
                r: 148,
                g: 163,
                b: 184,
            },
            "Running command".to_string(),
        );
    }

    let primary_segment = first_meaningful_segment(cmd);
    let tokens: Vec<&str> = primary_segment.split_whitespace().collect();
    let (bin, args) = unwrap_runner(&tokens);
    let short = truncate(primary_segment, 38);

    // Tier 1: Dedicated Tool Icons
    match bin {
        "vitest" => {
            return badge(
                "\u{e8d9}", //  nf-dev-vitest
                "✓",
                Color::Rgb {
                    r: 52,
                    g: 211,
                    b: 153,
                },
                format!("Vitest: {short}"),
            );
        }
        "jest" => {
            return badge(
                "\u{e752}", //  nf-dev-jest
                "✓",
                Color::Rgb {
                    r: 244,
                    g: 114,
                    b: 182,
                },
                format!("Jest: {short}"),
            );
        }
        "eslint" => {
            return badge(
                "\u{e655}", //  nf-seti-eslint
                "⚡",
                Color::Rgb {
                    r: 129,
                    g: 140,
                    b: 248,
                },
                format!("ESLint: {short}"),
            );
        }
        "prettier" => {
            return badge(
                "\u{e6b4}", //  nf-seti-prettier
                "✦",
                Color::Rgb {
                    r: 244,
                    g: 114,
                    b: 182,
                },
                format!("Prettier: {short}"),
            );
        }
        "vite" => {
            return badge(
                "\u{e8d6}", //  nf-dev-vitejs
                "⚡",
                Color::Rgb {
                    r: 251,
                    g: 191,
                    b: 36,
                },
                format!("Vite: {short}"),
            );
        }
        "biome" => {
            return badge(
                "\u{e62a}", //    nf-md-leaf
                "🌿",
                Color::Rgb {
                    r: 96,
                    g: 165,
                    b: 250,
                },
                format!("Biome: {short}"),
            );
        }
        "pytest" | "playwright" | "cypress" => {
            return badge(
                "\u{f0c3}", //    nf-md-flask
                "🧪",
                Color::Rgb {
                    r: 56,
                    g: 189,
                    b: 248,
                },
                format!("Test: {short}"),
            );
        }
        "docker" | "podman" | "docker-compose" => {
            return badge(
                "\u{f308}", //  nf-linux-docker
                "🐳",
                Color::Rgb {
                    r: 56,
                    g: 189,
                    b: 248,
                },
                format!("Docker: {short}"),
            );
        }
        "kubectl" | "helm" | "k9s" => {
            return badge(
                "\u{e7b0}", //    nf-md-kubernetes
                "☸",
                Color::Rgb {
                    r: 96,
                    g: 165,
                    b: 250,
                },
                format!("K8s: {short}"),
            );
        }
        "git" | "gh" => {
            return badge(
                "\u{e702}", //    nf-md-git
                "⎇",
                Color::Rgb {
                    r: 251,
                    g: 146,
                    b: 60,
                },
                format!("Git: {short}"),
            );
        }
        "rg" | "grep" | "ag" | "fd" | "find" => {
            return badge(
                "\u{e60b}", //    nf-md-magnify
                "⌕",
                Color::Rgb {
                    r: 192,
                    g: 132,
                    b: 252,
                },
                format!("Search: {short}"),
            );
        }
        "curl" | "wget" | "http" | "xh" => {
            return badge(
                "\u{f0ac}", //    nf-md-web
                "🌐",
                Color::Rgb {
                    r: 96,
                    g: 165,
                    b: 250,
                },
                format!("HTTP: {short}"),
            );
        }
        "make" | "cmake" | "just" | "ninja" => {
            return badge(
                "\u{e673}", //  nf-seti-makefile
                "⚒",
                Color::Rgb {
                    r: 251,
                    g: 191,
                    b: 36,
                },
                format!("Build: {short}"),
            );
        }
        "psql" | "sqlite3" | "mysql" | "redis-cli" | "sqlx" | "prisma" => {
            return badge(
                "\u{e706}", //  nf-dev-database
                "🗄",
                Color::Rgb {
                    r: 148,
                    g: 163,
                    b: 184,
                },
                format!("DB: {short}"),
            );
        }
        _ => {}
    }

    // Tier 2: Runtime / Language Icons
    match bin {
        "node" | "nodejs" => badge(
            "\u{e718}", //    nf-md-nodejs
            "⬢",
            Color::Rgb {
                r: 104,
                g: 160,
                b: 99,
            },
            format!("Node: {short}"),
        ),
        "bun" => badge(
            "\u{e76f}", //  nf-dev-bun
            "🥟",
            Color::Rgb {
                r: 251,
                g: 240,
                b: 223,
            },
            format!("Bun: {short}"),
        ),
        "deno" => badge(
            "\u{e7c0}", //  nf-dev-denojs
            "🦕",
            Color::Rgb {
                r: 112,
                g: 214,
                b: 255,
            },
            format!("Deno: {short}"),
        ),
        "npm" | "pnpm" | "yarn" | "corepack" => {
            let sub = args.first().copied().unwrap_or("");
            if sub.contains("vitest") {
                badge(
                    "\u{e8d9}",
                    "✓",
                    Color::Rgb {
                        r: 52,
                        g: 211,
                        b: 153,
                    },
                    format!("Vitest: {short}"),
                )
            } else if sub.contains("eslint") || sub.contains("lint") {
                badge(
                    "\u{e655}",
                    "⚡",
                    Color::Rgb {
                        r: 129,
                        g: 140,
                        b: 248,
                    },
                    format!("Lint: {short}"),
                )
            } else if sub.contains("test") {
                badge(
                    "\u{f0c3}",
                    "🧪",
                    Color::Rgb {
                        r: 56,
                        g: 189,
                        b: 248,
                    },
                    format!("Test: {short}"),
                )
            } else {
                badge(
                    "\u{e71e}",
                    "📦",
                    Color::Rgb {
                        r: 248,
                        g: 113,
                        b: 113,
                    },
                    format!("{bin}: {short}"),
                )
            }
        }
        "tsc" | "tsx" | "ts-node" => badge(
            "\u{e628}", //  nf-seti-typescript
            "TS",
            Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            },
            format!("TS: {short}"),
        ),
        "go" | "golangci-lint" | "dlv" => badge(
            "\u{e627}", //  nf-seti-go
            "Go",
            Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            },
            format!("Go: {short}"),
        ),
        "cargo" | "rustc" | "rustup" | "rustfmt" => badge(
            "\u{e7a8}", //  nf-dev-rust
            "🦀",
            Color::Rgb {
                r: 251,
                g: 146,
                b: 60,
            },
            format!("Cargo: {short}"),
        ),
        "python" | "python3" | "uv" | "pip" | "pip3" | "poetry" | "ruff" | "mypy" => badge(
            "\u{e73c}", //  nf-dev-python
            "🐍",
            Color::Rgb {
                r: 251,
                g: 191,
                b: 36,
            },
            format!("Python: {short}"),
        ),
        // Tier 3: Generic Terminal Fallback
        _ => {
            if let Some(b) = detect_script_extension(&tokens, &short) {
                b
            } else {
                badge(
                    "\u{e795}", //  nf-dev-terminal
                    ">_",
                    Color::Rgb {
                        r: 148,
                        g: 163,
                        b: 184,
                    },
                    format!("Run: {short}"),
                )
            }
        }
    }
}
fn classify_file_op(
    raw_args: &str,
    verb: &str,
    default_nerd: &'static str,
    default_fallback: &'static str,
    default_color: Color,
) -> StepBadge {
    let clean = strip_kv_prefix(raw_args);
    let path = clean.split_whitespace().next().unwrap_or(clean);
    let filename = path.rsplit('/').next().unwrap_or(path);
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    let (nerd, fallback, color) = match ext.as_deref() {
        Some("rs") => (
            "\u{e7a8}",
            "🦀",
            Color::Rgb {
                r: 251,
                g: 146,
                b: 60,
            },
        ),
        Some("go") => (
            "\u{e627}",
            "Go",
            Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            },
        ),
        Some("js" | "mjs" | "cjs") => (
            "\u{e74e}",
            "JS",
            Color::Rgb {
                r: 251,
                g: 191,
                b: 36,
            },
        ),
        Some("ts" | "tsx" | "jsx") => (
            "\u{e628}",
            "TS",
            Color::Rgb {
                r: 56,
                g: 189,
                b: 248,
            },
        ),
        Some("py") => (
            "\u{e73c}",
            "🐍",
            Color::Rgb {
                r: 251,
                g: 191,
                b: 36,
            },
        ),
        Some("toml" | "yaml" | "yml" | "json") => (
            "\u{e615}",
            "⚙",
            Color::Rgb {
                r: 148,
                g: 163,
                b: 184,
            },
        ),
        _ => (default_nerd, default_fallback, default_color),
    };
    StepBadge {
        nerd_icon: nerd,
        fallback_icon: fallback,
        color,
        label: if filename.is_empty() {
            verb.to_string()
        } else {
            format!("{verb} {filename}")
        },
    }
}
fn detect_script_extension(tokens: &[&str], short: &str) -> Option<StepBadge> {
    for tok in tokens {
        if tok.ends_with(".ts") || tok.ends_with(".tsx") {
            return Some(badge(
                "\u{e628}",
                "TS",
                Color::Rgb {
                    r: 56,
                    g: 189,
                    b: 248,
                },
                format!("TS: {short}"),
            ));
        }
        if tok.ends_with(".js") || tok.ends_with(".mjs") {
            return Some(badge(
                "\u{e718}",
                "⬢",
                Color::Rgb {
                    r: 104,
                    g: 160,
                    b: 99,
                },
                format!("Node: {short}"),
            ));
        }
        if tok.ends_with(".go") {
            return Some(badge(
                "\u{e627}",
                "Go",
                Color::Rgb {
                    r: 56,
                    g: 189,
                    b: 248,
                },
                format!("Go: {short}"),
            ));
        }
        if tok.ends_with(".py") {
            return Some(badge(
                "\u{e73c}",
                "🐍",
                Color::Rgb {
                    r: 251,
                    g: 191,
                    b: 36,
                },
                format!("Python: {short}"),
            ));
        }
        if tok.ends_with(".rs") {
            return Some(badge(
                "\u{e7a8}",
                "🦀",
                Color::Rgb {
                    r: 251,
                    g: 146,
                    b: 60,
                },
                format!("Rust: {short}"),
            ));
        }
    }
    None
}
/// Split chained commands (`cd dir && npm test`) and return the first non-trivial command.
fn first_meaningful_segment(cmd: &str) -> &str {
    for seg in cmd.split("&&").flat_map(|s| s.split(';')) {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        let first_word = s.split_whitespace().next().unwrap_or("");
        if matches!(first_word, "cd" | "export" | "set" | "unset" | "true") {
            continue;
        }
        return s;
    }
    cmd.trim()
}
/// Strip env var assignments (`FOO=1`) and wrapper runners (`sudo`, `npx`, `pnpm`, `npm run`).
fn unwrap_runner<'a>(tokens: &'a [&'a str]) -> (&'a str, &'a [&'a str]) {
    let mut idx = 0;
    while idx < tokens.len() {
        let t = tokens[idx];
        if t.contains('=') && !t.starts_with('-') {
            idx += 1;
            continue;
        }
        if matches!(t, "sudo" | "env" | "time" | "npx" | "pnpx" | "bunx" | "uvx") {
            idx += 1;
            continue;
        }
        if matches!(t, "npm" | "pnpm" | "yarn" | "bun") {
            if let Some(&sub) = tokens.get(idx + 1) {
                if sub == "run" || sub == "exec" {
                    if let Some(&tool) = tokens.get(idx + 2) {
                        let clean_tool = tool.rsplit('/').next().unwrap_or(tool);
                        return (clean_tool, &tokens[(idx + 3).min(tokens.len())..]);
                    }
                } else if matches!(
                    sub,
                    "vitest" | "eslint" | "jest" | "vite" | "prettier" | "biome" | "tsc" | "tsx"
                ) {
                    return (sub, &tokens[(idx + 2).min(tokens.len())..]);
                }
            }
        }
        break;
    }
    let raw_bin = tokens.get(idx).copied().unwrap_or("");
    let bin = raw_bin.rsplit('/').next().unwrap_or(raw_bin);
    let rest = if idx + 1 <= tokens.len() {
        &tokens[idx + 1..]
    } else {
        &[]
    };
    (bin, rest)
}
fn strip_kv_prefix(s: &str) -> &str {
    let s = s.trim();
    for prefix in ["command=", "path=", "query=", "pattern=", "url="] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return rest.trim();
        }
    }
    s
}
fn compact_brief(tool_name: &str, brief: &str) -> String {
    let b = brief.trim();
    if b.is_empty() {
        tool_name.to_string()
    } else {
        b.to_string()
    }
}
fn badge(
    nerd_icon: &'static str,
    fallback_icon: &'static str,
    color: Color,
    label: String,
) -> StepBadge {
    StepBadge {
        nerd_icon,
        fallback_icon,
        color,
        label,
    }
}
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_vitest_and_eslint_directly_or_via_runners() {
        let v1 = classify_shell_command("command=vitest run src/auth.test.ts");
        assert_eq!(v1.nerd_icon, "\u{e8d9}");
        assert!(v1.label.starts_with("Vitest:"));
        let v2 = classify_shell_command("pnpm vitest run");
        assert_eq!(v2.nerd_icon, "\u{e8d9}");
        let e1 = classify_shell_command("npx eslint src/middleware/");
        assert_eq!(e1.nerd_icon, "\u{e655}");
        assert!(e1.label.starts_with("ESLint:"));
        let e2 = classify_shell_command("cd web && npm run eslint");
        assert_eq!(e2.nerd_icon, "\u{e655}");
    }
    #[test]
    fn classifies_go_node_cargo_python() {
        assert_eq!(
            classify_shell_command("go test ./pkg/auth/...").nerd_icon,
            "\u{e627}"
        );
        assert_eq!(
            classify_shell_command("NODE_ENV=test node server.js").nerd_icon,
            "\u{e718}"
        );
        assert_eq!(
            classify_shell_command("cargo test -p kod-tui").nerd_icon,
            "\u{e7a8}"
        );
        assert_eq!(
            classify_shell_command("uv run pytest -q").nerd_icon,
            "\u{e73c}"
        );
    }
    #[test]
    fn classifies_file_operations_by_extension() {
        let go_edit = classify_tool(
            "patch_file",
            "patch_file path=pkg/auth/middleware.go",
            false,
        );
        assert_eq!(go_edit.nerd_icon, "\u{e627}");
        assert_eq!(go_edit.label, "Editing middleware.go");
    }
}
