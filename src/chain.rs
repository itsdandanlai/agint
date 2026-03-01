use crate::discovery::DiscoveredFile;
use colored::Colorize;

/// A link in the instruction chain.
pub struct ChainLink {
    pub file_path: String,
    pub tool: String,
    pub is_global: bool,
    pub relevance: String, // "direct", "inherited", "referenced"
    pub instruction_count: usize,
}

/// Resolve which instruction files apply to a given source file path.
///
/// The chain is ordered by priority (highest first):
///   1. Global user instructions (~/.claude/CLAUDE.md)
///   2. Root project instructions (CLAUDE.md, AGENTS.md)
///   3. Directory-scoped instructions (nested CLAUDE.md, AGENTS.md)
///   4. Tool-specific rules (.cursor/rules/*.mdc with matching globs)
///   5. Referenced docs (docs/*.md mentioned by any of the above)
pub fn resolve_chain(files: &[DiscoveredFile], target_file: &str) -> Vec<ChainLink> {
    let mut chain = Vec::new();

    // 1. Global files
    for file in files.iter().filter(|f| f.is_global) {
        chain.push(ChainLink {
            file_path: file.path.clone(),
            tool: file.tool.clone(),
            is_global: true,
            relevance: "inherited".to_string(),
            instruction_count: count_instructions(&file.content),
        });
    }

    // 2. Root instruction files
    let root_files = [
        "CLAUDE.md",
        "AGENTS.md",
        "AGENTS.override.md",
        ".cursorrules",
    ];
    for &name in &root_files {
        if let Some(file) = files.iter().find(|f| f.path == name && !f.is_global) {
            chain.push(ChainLink {
                file_path: file.path.clone(),
                tool: file.tool.clone(),
                is_global: false,
                relevance: "direct".to_string(),
                instruction_count: count_instructions(&file.content),
            });
        }
    }

    // 3. Directory-scoped instructions
    // If target is src/components/Sidebar.tsx, check for src/CLAUDE.md, src/components/CLAUDE.md
    let target_parts: Vec<&str> = target_file.split('/').collect();
    for i in 1..target_parts.len() {
        let dir = target_parts[..i].join("/");
        for &name in &["CLAUDE.md", "AGENTS.md"] {
            let scoped_path = format!("{}/{}", dir, name);
            if let Some(file) = files.iter().find(|f| f.path == scoped_path) {
                chain.push(ChainLink {
                    file_path: file.path.clone(),
                    tool: file.tool.clone(),
                    is_global: false,
                    relevance: "direct".to_string(),
                    instruction_count: count_instructions(&file.content),
                });
            }
        }
    }

    // 4. Tool-specific rules with glob matching
    for file in files.iter().filter(|f| f.tool == "cursor") {
        if cursor_rule_matches(&file.content, target_file) {
            chain.push(ChainLink {
                file_path: file.path.clone(),
                tool: file.tool.clone(),
                is_global: false,
                relevance: "direct".to_string(),
                instruction_count: count_instructions(&file.content),
            });
        }
    }

    // 5. Referenced docs
    // Find docs/*.md that are referenced by any file already in the chain
    let chain_paths: Vec<String> = chain.iter().map(|c| c.file_path.clone()).collect();
    for chain_file_path in &chain_paths {
        if let Some(file) = files.iter().find(|f| f.path == *chain_file_path) {
            for ref_file in files.iter() {
                if chain.iter().any(|c| c.file_path == ref_file.path) {
                    continue;
                }
                let short_name = ref_file.path.rsplit('/').next().unwrap_or(&ref_file.path);
                if file.content.contains(&ref_file.path) || file.content.contains(short_name) {
                    chain.push(ChainLink {
                        file_path: ref_file.path.clone(),
                        tool: ref_file.tool.clone(),
                        is_global: ref_file.is_global,
                        relevance: "referenced".to_string(),
                        instruction_count: count_instructions(&ref_file.content),
                    });
                }
            }
        }
    }

    chain
}

/// Check if a .mdc Cursor rule file applies to the target via its globs frontmatter.
fn cursor_rule_matches(content: &str, target_file: &str) -> bool {
    // Parse frontmatter for globs field
    if !content.starts_with("---") {
        return false;
    }

    let frontmatter_end = content[3..].find("---").map(|i| i + 3);
    if let Some(end) = frontmatter_end {
        let frontmatter = &content[3..end];

        // Look for alwaysApply: true
        if frontmatter.contains("alwaysApply: true") || frontmatter.contains("alwaysApply:true") {
            return true;
        }

        // Look for globs field
        for line in frontmatter.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("globs:") {
                let glob_str = trimmed
                    .trim_start_matches("globs:")
                    .trim()
                    .trim_matches('"');
                // Simple glob matching (handles *.tsx, src/**/*.ts patterns)
                return simple_glob_match(glob_str, target_file);
            }
        }
    }

    false
}

/// Very basic glob matching. Handles *.ext and **/*.ext patterns.
fn simple_glob_match(pattern: &str, path: &str) -> bool {
    for pat in pattern.split(',') {
        let pat = pat.trim();
        if pat == "*" {
            return true;
        }
        if let Some(suffix) = pat.strip_prefix("**/") {
            if path.ends_with(suffix)
                || simple_glob_match(suffix, path.rsplit('/').next().unwrap_or(path))
            {
                return true;
            }
        }
        if pat.starts_with("*.") {
            let ext = &pat[1..];
            if path.ends_with(ext) {
                return true;
            }
        }
        if pat.contains("**") {
            let parts: Vec<&str> = pat.split("**").collect();
            if parts.len() == 2 {
                let prefix = parts[0].trim_end_matches('/');
                let suffix = parts[1].trim_start_matches('/');
                if (prefix.is_empty() || path.starts_with(prefix))
                    && (suffix.is_empty() || path.ends_with(suffix))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn count_instructions(content: &str) -> usize {
    content
        .lines()
        .filter(|line| {
            let t = line.trim();
            t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("• ")
                || (t.len() > 2
                    && t.chars()
                        .next()
                        .map(|c| c.is_ascii_digit())
                        .unwrap_or(false)
                    && t.contains(". "))
        })
        .count()
}

/// Print the resolved chain to the terminal.
pub fn print_chain(chain: &[ChainLink], target_file: &str) {
    println!();
    println!(
        "  {} {}",
        "Instruction chain for:".dimmed(),
        target_file.white().bold()
    );
    println!();

    if chain.is_empty() {
        println!("  {}", "No instruction files apply to this path.".dimmed());
        return;
    }

    let mut total_instructions = 0;

    for (i, link) in chain.iter().enumerate() {
        let is_last = i == chain.len() - 1;
        let connector = if is_last { "└─" } else { "├─" };
        let pipe = if is_last { " " } else { "│" };

        let tool_color = match link.tool.as_str() {
            "claude" => "●".truecolor(212, 154, 106),
            "agents" => "●".truecolor(138, 200, 106),
            "cursor" => "●".truecolor(106, 138, 200),
            _ => "●".dimmed(),
        };

        let relevance_badge = match link.relevance.as_str() {
            "direct" => "direct".green(),
            "inherited" => "inherited".yellow(),
            "referenced" => "referenced".dimmed(),
            _ => link.relevance.dimmed(),
        };

        let global_badge = if link.is_global {
            " (global)".dimmed().to_string()
        } else {
            String::new()
        };

        println!(
            "  {} {} {} [{}]{}",
            connector.dimmed(),
            tool_color,
            link.file_path.white(),
            relevance_badge,
            global_badge,
        );
        println!(
            "  {}   {} instructions",
            pipe.dimmed(),
            link.instruction_count.to_string().dimmed()
        );

        total_instructions += link.instruction_count;
    }

    println!();
    println!(
        "  {} {} total instructions from {} files",
        "Σ".dimmed(),
        total_instructions.to_string().white().bold(),
        chain.len().to_string().dimmed(),
    );

    if total_instructions > 150 {
        println!(
            "  {} Over ~150 instruction budget by {}",
            "⚠".truecolor(212, 162, 78),
            (total_instructions - 150)
                .to_string()
                .truecolor(212, 162, 78),
        );
    }

    println!();
}
