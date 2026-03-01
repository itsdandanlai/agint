use serde::Serialize;
use std::path::Path;

/// Known root-level instruction files, checked in order.
const ROOT_FILES: &[&str] = &[
    "CLAUDE.md",
    "AGENTS.md",
    "AGENTS.override.md",
    ".cursorrules",
];

/// Directories to glob-scan, with their file patterns.
const SCAN_DIRS: &[(&str, &str)] = &[
    (".cursor/rules", "*.mdc"),
    (".claude/commands", "*.md"),
    (".claude/rules", "*.md"),
    ("docs", "*.md"),
];

/// Global/user-level instruction file paths (relative to $HOME).
const GLOBAL_PATTERNS: &[&str] = &[
    ".claude/CLAUDE.md",
    ".claude/rules/*.md",
    ".claude/commands/*.md",
    ".cursor/rules/*.mdc",
    ".codex/AGENTS.md",
];

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredFile {
    /// Relative path from project root (or ~/... for global files)
    pub path: String,
    /// Absolute path on disk
    pub abs_path: String,
    /// Which tool reads this file: "claude", "agents", "cursor", "unknown"
    pub tool: String,
    /// File contents
    pub content: String,
    /// Whether this is a user-level (global) file
    pub is_global: bool,
}

/// Scan a project directory and user home for instruction files.
pub fn discover_files(root: &Path) -> Vec<DiscoveredFile> {
    let mut files = Vec::new();

    // ── Global/user-level files ──
    if let Ok(home) = std::env::var("HOME") {
        for pattern in GLOBAL_PATTERNS {
            let full_pattern = format!("{}/{}", home, pattern);
            if let Ok(entries) = glob::glob(&full_pattern) {
                for entry in entries.flatten() {
                    if entry.is_file() {
                        if let Ok(content) = std::fs::read_to_string(&entry) {
                            let rel = format!(
                                "~/{}",
                                entry
                                    .strip_prefix(&home)
                                    .unwrap_or(&entry)
                                    .to_string_lossy()
                            );

                            files.push(DiscoveredFile {
                                path: rel.clone(),
                                abs_path: entry.to_string_lossy().to_string(),
                                tool: tool_for_path(&rel),
                                content,
                                is_global: true,
                            });
                        }
                    }
                }
            }
        }
    }

    // ── Known root files ──
    for &name in ROOT_FILES {
        let path = root.join(name);
        if path.is_file() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                files.push(DiscoveredFile {
                    path: name.to_string(),
                    abs_path: path.to_string_lossy().to_string(),
                    tool: tool_for_path(name),
                    content,
                    is_global: false,
                });
            }
        }
    }

    // ── Root-level *.md (README, CONTRIBUTING, etc.) ──
    let root_glob = format!("{}/*.md", root.to_string_lossy());
    if let Ok(entries) = glob::glob(&root_glob) {
        for entry in entries.flatten() {
            if entry.is_file() {
                let name = entry
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();

                if files.iter().any(|f| f.path == name) {
                    continue;
                }

                if let Ok(content) = std::fs::read_to_string(&entry) {
                    files.push(DiscoveredFile {
                        path: name.clone(),
                        abs_path: entry.to_string_lossy().to_string(),
                        tool: tool_for_path(&name),
                        content,
                        is_global: false,
                    });
                }
            }
        }
    }

    // ── Known directories ──
    for &(dir, pattern) in SCAN_DIRS {
        let dir_path = root.join(dir);
        if !dir_path.is_dir() {
            continue;
        }

        let glob_pattern = format!("{}/{}", dir_path.to_string_lossy(), pattern);
        if let Ok(entries) = glob::glob(&glob_pattern) {
            for entry in entries.flatten() {
                if entry.is_file() {
                    if let Ok(content) = std::fs::read_to_string(&entry) {
                        let rel = entry
                            .strip_prefix(root)
                            .unwrap_or(&entry)
                            .to_string_lossy()
                            .to_string();

                        if files.iter().any(|f| f.path == rel) {
                            continue;
                        }

                        files.push(DiscoveredFile {
                            path: rel.clone(),
                            abs_path: entry.to_string_lossy().to_string(),
                            tool: tool_for_path(&rel),
                            content,
                            is_global: false,
                        });
                    }
                }
            }
        }
    }

    // ── Nested CLAUDE.md / AGENTS.md (1 level deep) ──
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let dir_name = entry.file_name().to_string_lossy().to_string();

                if dir_name == "node_modules"
                    || dir_name == "target"
                    || dir_name == ".git"
                    || (dir_name.starts_with('.') && dir_name != ".cursor" && dir_name != ".claude")
                {
                    continue;
                }

                for &name in &["CLAUDE.md", "AGENTS.md"] {
                    let path = entry.path().join(name);
                    if path.is_file() {
                        if let Ok(content) = std::fs::read_to_string(&path) {
                            let rel = format!("{}/{}", dir_name, name);
                            if !files.iter().any(|f| f.path == rel) {
                                files.push(DiscoveredFile {
                                    path: rel.clone(),
                                    abs_path: path.to_string_lossy().to_string(),
                                    tool: tool_for_path(&rel),
                                    content,
                                    is_global: false,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    files
}

fn tool_for_path(path: &str) -> String {
    let lower = path.to_lowercase();
    if lower.contains(".cursor") || lower.ends_with(".mdc") || lower == ".cursorrules" {
        "cursor".to_string()
    } else if lower.contains("claude") {
        "claude".to_string()
    } else if lower.contains("agents") {
        "agents".to_string()
    } else {
        "unknown".to_string()
    }
}
