use crate::discovery::DiscoveredFile;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A finding from analysis — conflict, staleness, drift, or budget issue.
#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    /// "conflict", "stale", "drift", "budget", "redundancy"
    pub kind: String,
    /// "error", "warning", "info"
    pub severity: String,
    /// Short title
    pub title: String,
    /// Detailed explanation
    pub description: String,
    /// Source locations involved
    pub locations: Vec<Location>,
    /// Suggested fix (if any)
    pub suggestion: Option<String>,
    /// Structured find-and-replace edits the fix command can apply
    #[serde(skip)]
    pub edits: Vec<Edit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Location {
    pub file: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Edit {
    pub file: String,
    pub old: String,
    pub new: String,
}

/// A reference from one file to another.
#[derive(Debug, Clone)]
pub struct FileRef {
    pub source_file: String,
    pub source_line: usize,
    pub target: String,
    pub target_resolved: Option<String>,
}

// ── Reference parsing ──

fn normalize_reference_target(target: &str) -> String {
    let mut normalized = target
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .trim();

    if normalized.starts_with('<') && normalized.ends_with('>') && normalized.len() > 2 {
        normalized = &normalized[1..normalized.len() - 1];
    }

    normalized = normalized.split('#').next().unwrap_or(normalized);
    normalized = normalized.split('?').next().unwrap_or(normalized);

    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped;
    }

    normalized.to_string()
}

fn extract_backtick_references(line: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('`') {
        rest = &rest[open + 1..];
        if let Some(close) = rest.find('`') {
            let content = &rest[..close];
            rest = &rest[close + 1..];
            if content.len() >= 4 && !content.contains(' ') {
                let lower = content.to_lowercase();
                if lower.ends_with(".md") || lower.ends_with(".mdc") {
                    refs.push(content.to_string());
                }
            }
        } else {
            break;
        }
    }
    refs
}

fn extract_markdown_link_targets(line: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut cursor = 0;

    while let Some(link_open_rel) = line[cursor..].find("](") {
        let target_start = cursor + link_open_rel + 2;
        if let Some(link_close_rel) = line[target_start..].find(')') {
            let target_end = target_start + link_close_rel;
            let target = normalize_reference_target(&line[target_start..target_end]);
            if !target.is_empty() {
                targets.push(target);
            }
            cursor = target_end + 1;
        } else {
            break;
        }
    }

    targets
}

fn is_instruction_doc_reference(target: &str) -> bool {
    let lower = target.to_lowercase();
    (lower.ends_with(".md") && target.len() >= 4) || (lower.ends_with(".mdc") && target.len() >= 5)
}

fn resolve_absolute_target_path(target: &str) -> Option<PathBuf> {
    if target.starts_with('/') {
        return Some(PathBuf::from(target));
    }

    if let Some(rest) = target.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return Some(Path::new(&home).join(rest));
        }
    }

    None
}

fn contains_glob_pattern(target: &str) -> bool {
    target.contains('*')
        || target.contains('?')
        || target.contains('{')
        || target.contains('}')
        || target.contains('[')
        || target.contains(']')
}

fn source_relative_target(source_file: &str, target: &str) -> Option<String> {
    if source_file.starts_with("~/") || target.starts_with('/') || target.starts_with("~/") {
        return None;
    }

    let source_parent = Path::new(source_file).parent()?;
    let source_parent_str = source_parent.to_string_lossy();
    if source_parent_str.is_empty() || source_parent_str == "." {
        return None;
    }

    Some(format!(
        "{}/{}",
        source_parent_str.trim_end_matches('/'),
        target.trim_start_matches("./")
    ))
}

fn resolve_known_target(
    source_file: &str,
    target: &str,
    known_paths: &[&str],
    known_short_names: &HashMap<&str, Vec<&str>>,
) -> Option<String> {
    if known_paths.contains(&target) {
        return Some(target.to_string());
    }

    if let Some(found) = disambiguate_short_name(source_file, target, known_short_names) {
        return Some(found);
    }

    if let Some(source_relative) = source_relative_target(source_file, target) {
        if known_paths.contains(&source_relative.as_str()) {
            return Some(source_relative);
        }
    }

    None
}

fn source_subtree_prefixes(source_file: &str) -> Vec<String> {
    if source_file.starts_with("~/") {
        return Vec::new();
    }

    let mut prefixes = Vec::new();
    let mut current = Path::new(source_file).parent().map(|p| p.to_path_buf());
    while let Some(path) = current {
        let path_str = path.to_string_lossy();
        if !path_str.is_empty() && path_str != "." {
            prefixes.push(format!("{}/", path_str.trim_end_matches('/')));
        }
        current = path.parent().map(|p| p.to_path_buf());
    }
    prefixes
}

fn disambiguate_short_name(
    source_file: &str,
    short_name: &str,
    known_short_names: &HashMap<&str, Vec<&str>>,
) -> Option<String> {
    let candidates = known_short_names.get(short_name)?;
    if candidates.len() == 1 {
        return Some(candidates[0].to_string());
    }

    for prefix in source_subtree_prefixes(source_file) {
        let subtree_matches: Vec<&str> = candidates
            .iter()
            .copied()
            .filter(|candidate| candidate.starts_with(&prefix))
            .collect();
        if subtree_matches.len() == 1 {
            return Some(subtree_matches[0].to_string());
        }
    }

    None
}

fn referenced_path_exists(target: &str, source_file: &str, root: &Path) -> bool {
    if root.join(target).exists() {
        return true;
    }

    if let Some(source_relative) = source_relative_target(source_file, target) {
        if root.join(source_relative).exists() {
            return true;
        }
    }

    false
}

/// Parse all cross-file references from all discovered files.
pub fn parse_all_refs(files: &[DiscoveredFile]) -> Vec<FileRef> {
    let known_paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    // Short-name collisions are possible (e.g. two subdirectories both containing AGENTS.md).
    let mut known_short_names: HashMap<&str, Vec<&str>> = HashMap::new();
    for f in files {
        let short = f.path.rsplit('/').next().unwrap_or(&f.path);
        known_short_names
            .entry(short)
            .or_default()
            .push(f.path.as_str());
    }

    let mut refs = Vec::new();

    for file in files {
        for (line_num, line) in file.content.lines().enumerate() {
            for target in extract_markdown_link_targets(line) {
                if !is_instruction_doc_reference(&target) {
                    continue;
                }

                let resolved =
                    resolve_known_target(&file.path, &target, &known_paths, &known_short_names);

                refs.push(FileRef {
                    source_file: file.path.clone(),
                    source_line: line_num + 1,
                    target,
                    target_resolved: resolved,
                });
            }

            // Check for references to known files
            for &target_path in &known_paths {
                if target_path == file.path {
                    continue;
                }
                let short_name = target_path.rsplit('/').next().unwrap_or(target_path);

                if line.contains(target_path) || line.contains(short_name) {
                    refs.push(FileRef {
                        source_file: file.path.clone(),
                        source_line: line_num + 1,
                        target: short_name.to_string(),
                        target_resolved: Some(target_path.to_string()),
                    });
                }
            }

            // Pass 4: backtick-quoted .md/.mdc paths (e.g. `docs/arch.md`)
            for target in extract_backtick_references(line) {
                let normalized = normalize_reference_target(&target);
                let resolved =
                    resolve_known_target(&file.path, &normalized, &known_paths, &known_short_names);
                refs.push(FileRef {
                    source_file: file.path.clone(),
                    source_line: line_num + 1,
                    target: normalized,
                    target_resolved: resolved,
                });
            }

            // Check for .md / .mdc references that DON'T resolve to known files
            for word in line.split_whitespace() {
                if word.contains("](") {
                    continue; // handled by markdown link parsing above
                }

                let cleaned = word.trim_matches(|c: char| {
                    !c.is_alphanumeric() && c != '.' && c != '/' && c != '_' && c != '-' && c != '~'
                });
                let normalized = normalize_reference_target(cleaned);
                let resolved =
                    resolve_known_target(&file.path, &normalized, &known_paths, &known_short_names);

                if is_instruction_doc_reference(&normalized)
                    && resolved.is_none()
                    && normalized != file.path.rsplit('/').next().unwrap_or(&file.path)
                    && !contains_glob_pattern(&normalized)
                {
                    refs.push(FileRef {
                        source_file: file.path.clone(),
                        source_line: line_num + 1,
                        target: normalized,
                        target_resolved: None,
                    });
                }
            }
        }
    }

    dedup_refs(refs)
}

fn dedup_refs(refs: Vec<FileRef>) -> Vec<FileRef> {
    let mut deduped: Vec<FileRef> = Vec::new();
    let mut seen: HashMap<(String, usize, String), usize> = HashMap::new();

    for r in refs {
        let canonical_target = r
            .target_resolved
            .clone()
            .unwrap_or_else(|| r.target.clone());
        let key = (r.source_file.clone(), r.source_line, canonical_target);

        if let Some(idx) = seen.get(&key).copied() {
            if deduped[idx].target_resolved.is_none() && r.target_resolved.is_some() {
                deduped[idx] = r;
            }
        } else {
            seen.insert(key, deduped.len());
            deduped.push(r);
        }
    }

    deduped
}

/// Find references that point to files that don't exist.
pub fn find_stale_refs(files: &[DiscoveredFile], refs: &[FileRef], root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut seen = HashSet::new();

    for r in refs {
        if r.target_resolved.is_some() {
            continue; // Resolves to a known file, fine
        }

        let normalized_target = normalize_reference_target(&r.target);
        let key = format!("{}:{}", r.source_file, normalized_target);
        if seen.contains(&key) {
            continue;
        }
        seen.insert(key);

        if let Some(abs_path) = resolve_absolute_target_path(&normalized_target) {
            if abs_path.exists() {
                continue;
            }

            findings.push(Finding {
                kind: "stale".to_string(),
                severity: "warning".to_string(),
                title: format!("Reference to missing file: {}", normalized_target),
                description: format!(
                    "{} references \"{}\", but file not found at absolute path.",
                    r.source_file, normalized_target
                ),
                locations: vec![Location {
                    file: r.source_file.clone(),
                    line: r.source_line,
                    text: normalized_target.clone(),
                }],
                suggestion: None,
                edits: vec![],
            });
            continue;
        }

        if referenced_path_exists(&normalized_target, &r.source_file, root) {
            continue;
        }

        // Try to find a close match (for "did you mean?" suggestions)
        let suggestion = find_close_match(&normalized_target, &r.source_file, files, root);

        findings.push(Finding {
            kind: "stale".to_string(),
            severity: "warning".to_string(),
            title: format!("Reference to missing file: {}", normalized_target),
            description: format!(
                "{} references \"{}\" but no matching file was found in the project.",
                r.source_file, normalized_target
            ),
            locations: vec![Location {
                file: r.source_file.clone(),
                line: r.source_line,
                text: normalized_target,
            }],
            suggestion,
            edits: vec![],
        });
    }

    findings
}

/// Try to find a similar filename for "did you mean?" suggestions.
fn find_close_match(
    target: &str,
    source_file: &str,
    files: &[DiscoveredFile],
    root: &Path,
) -> Option<String> {
    let target_name = target.rsplit('/').next().unwrap_or(target).to_lowercase();
    let target_stem = target_name.trim_end_matches(".md").trim_end_matches(".mdc");

    // Check discovered files for similar names
    for f in files {
        let f_name = f.path.rsplit('/').next().unwrap_or(&f.path).to_lowercase();
        let f_stem = f_name.trim_end_matches(".md").trim_end_matches(".mdc");

        // Levenshtein-ish: check if stems share most characters
        if f_stem != target_stem && stems_similar(target_stem, f_stem) {
            return Some(format!("Did you mean {}?", f.path));
        }
    }

    // Check if the file exists on disk but wasn't discovered
    if referenced_path_exists(target, source_file, root) {
        return Some(format!(
            "{} exists but wasn't discovered as an instruction file.",
            target
        ));
    }

    None
}

fn stems_similar(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }

    if a.chars().count().min(b.chars().count()) < 5 {
        return false;
    }

    levenshtein_distance(a, b) <= 3
}

fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();

    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr: Vec<usize> = vec![0; b_chars.len() + 1];

    for (i, ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b_chars.iter().enumerate() {
            let substitution_cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (prev[j + 1] + 1)
                .min(curr[j] + 1)
                .min(prev[j] + substitution_cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[b_chars.len()]
}

// ── Instruction budget ──

/// Count effective instructions across all files.
/// An "instruction" is a line that tells the agent to do (or not do) something:
/// bullet points, numbered items, imperative sentences.
pub fn count_instructions(files: &[DiscoveredFile]) -> Option<Finding> {
    let budget = 150; // Rough ceiling before agents start dropping instructions
    let mut total = 0;
    let mut per_file: Vec<(String, usize)> = Vec::new();

    for file in files {
        if file.tool == "unknown" {
            continue;
        }

        let count = count_file_instructions(&file.content);
        total += count;
        if count > 0 {
            per_file.push((file.path.clone(), count));
        }
    }

    if total <= budget {
        return None;
    }

    per_file.sort_by(|a, b| b.1.cmp(&a.1));

    let top_files: Vec<String> = per_file
        .iter()
        .take(3)
        .map(|(path, count)| format!("{} ({})", path, count))
        .collect();

    Some(Finding {
        kind: "budget".to_string(),
        severity: "error".to_string(),
        title: format!("Instruction count over budget: {} / ~{}", total, budget),
        description: format!(
            "{} effective instructions across {} files. Agents may silently drop instructions beyond ~{}. Heaviest files: {}",
            total,
            per_file.len(),
            budget,
            top_files.join(", ")
        ),
        locations: per_file
            .iter()
            .take(3)
            .map(|(path, count)| Location {
                file: path.clone(),
                line: 0,
                text: format!("{} instructions", count),
            })
            .collect(),
        suggestion: Some(format!(
            "Consider consolidating or removing ~{} redundant instructions.",
            total - budget
        )),
        edits: vec![],
    })
}

fn count_file_instructions(content: &str) -> usize {
    let mut count = 0;
    for line in content.lines() {
        let trimmed = line.trim();

        // Bullet points and numbered items
        if trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("• ")
            || (trimmed.len() > 2
                && trimmed
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_digit())
                    .unwrap_or(false)
                && trimmed.contains(". "))
        {
            count += 1;
            continue;
        }

        // Imperative sentences (common in instruction files)
        let imperative_starts = [
            "always ",
            "never ",
            "prefer ",
            "use ",
            "avoid ",
            "do not ",
            "don't ",
            "ensure ",
            "make sure ",
            "run ",
            "add ",
            "remove ",
            "keep ",
            "set ",
            "include ",
            "exclude ",
            "check ",
            "verify ",
            "test ",
            "write ",
            "follow ",
            "maintain ",
            "create ",
            "delete ",
            "update ",
        ];

        let lower = trimmed.to_lowercase();
        if imperative_starts
            .iter()
            .any(|start| lower.starts_with(start))
        {
            count += 1;
        }
    }
    count
}

// ── Cross-tool drift ──

/// Check if instruction files from different tools have drifted apart.
pub fn check_drift(files: &[DiscoveredFile], _root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();

    // Compare modification times of paired files
    let pairs: &[(&str, &str)] = &[("CLAUDE.md", "AGENTS.md"), ("CLAUDE.md", ".cursorrules")];

    for &(a_name, b_name) in pairs {
        let a = files.iter().find(|f| f.path == a_name && !f.is_global);
        let b = files.iter().find(|f| f.path == b_name && !f.is_global);

        if let (Some(file_a), Some(file_b)) = (a, b) {
            let mod_a = std::fs::metadata(&file_a.abs_path)
                .and_then(|m| m.modified())
                .ok();
            let mod_b = std::fs::metadata(&file_b.abs_path)
                .and_then(|m| m.modified())
                .ok();

            if let (Some(time_a), Some(time_b)) = (mod_a, mod_b) {
                let diff = if time_a > time_b {
                    time_a.duration_since(time_b).unwrap_or_default()
                } else {
                    time_b.duration_since(time_a).unwrap_or_default()
                };

                let days = diff.as_secs() / 86400;
                if days >= 7 {
                    let newer = if time_a > time_b { a_name } else { b_name };
                    let older = if time_a > time_b { b_name } else { a_name };

                    findings.push(Finding {
                        kind: "drift".to_string(),
                        severity: "warning".to_string(),
                        title: format!("Cross-tool drift: {} and {}", a_name, b_name),
                        description: format!(
                            "{} was modified {} days after {}. They may have diverged.",
                            newer, days, older
                        ),
                        locations: vec![
                            Location {
                                file: newer.to_string(),
                                line: 0,
                                text: "more recently modified".to_string(),
                            },
                            Location {
                                file: older.to_string(),
                                line: 0,
                                text: format!("{} days behind", days),
                            },
                        ],
                        suggestion: Some(format!(
                            "Review {} for updates that should be mirrored in {}.",
                            newer, older
                        )),
                        edits: vec![],
                    });
                }
            }
        }
    }

    // Check global vs project drift
    let global_claude: Option<&DiscoveredFile> = files
        .iter()
        .find(|f| f.is_global && f.path.contains("CLAUDE.md"));
    let project_claude: Option<&DiscoveredFile> =
        files.iter().find(|f| !f.is_global && f.path == "CLAUDE.md");

    if let (Some(global), Some(project)) = (global_claude, project_claude) {
        // Check if project file references or contradicts global
        if !project.content.contains("~/.claude")
            && !project.content.to_lowercase().contains("global")
        {
            findings.push(Finding {
                kind: "drift".to_string(),
                severity: "info".to_string(),
                title: "Project CLAUDE.md doesn't reference global instructions".to_string(),
                description: format!(
                    "You have both {} and project CLAUDE.md. The project file doesn't mention the global file — agents may see conflicting instructions.",
                    global.path
                ),
                locations: vec![
                    Location {
                        file: global.path.clone(),
                        line: 0,
                        text: "global instructions".to_string(),
                    },
                    Location {
                        file: project.path.clone(),
                        line: 0,
                        text: "project instructions".to_string(),
                    },
                ],
                suggestion: None,
                edits: vec![],
            });
        }
    }

    findings
}
