use crate::parser::{Edit, Finding};
use colored::Colorize;
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::Path;

pub fn interactive_fix(root: &Path, findings: &[Finding], apply_all: bool) {
    println!();

    let mut applied_edits: usize = 0;
    let mut applied_files: HashSet<String> = HashSet::new();
    let mut skipped: usize = 0;
    let mut quit = false;

    for (i, finding) in findings.iter().enumerate() {
        if quit {
            break;
        }

        let has_edits = !finding.edits.is_empty();

        // ── Finding header ──
        let severity_icon = match finding.severity.as_str() {
            "error" => "✕".red().bold(),
            "warning" => "⚠".yellow(),
            "info" => "ℹ".blue(),
            _ => "•".dimmed(),
        };
        let kind_label = match finding.kind.as_str() {
            "conflict" => "conflict".red(),
            "stale" => "stale".yellow(),
            "drift" => "drift".yellow(),
            "budget" => "budget".red(),
            "redundancy" => "redundancy".blue(),
            "unclear" => "unclear".blue(),
            _ => finding.kind.as_str().dimmed(),
        };

        println!(
            "  [{}/{}] {} {:<10} {}",
            i + 1,
            findings.len(),
            severity_icon,
            kind_label,
            finding.title.white().bold(),
        );

        for loc in &finding.locations {
            if loc.line > 0 {
                println!(
                    "    {}:{}  {}",
                    loc.file.dimmed(),
                    loc.line.to_string().dimmed(),
                    format!("\"{}\"", loc.text).dimmed()
                );
            } else {
                println!("    {}  {}", loc.file.dimmed(), loc.text.dimmed());
            }
        }

        // ── No edits: manual fix notice ──
        if !has_edits {
            if let Some(ref suggestion) = finding.suggestion {
                println!(
                    "    {} {}",
                    "ℹ Manual fix needed:".blue(),
                    suggestion.dimmed()
                );
            }
            println!();
            continue;
        }

        // ── Diff preview ──
        for edit in &finding.edits {
            println!(
                "    {} {} {}",
                "──".dimmed(),
                edit.file.white().bold(),
                "──".dimmed()
            );
            for line in edit.old.lines() {
                println!("    {}", format!("- {}", line).red());
            }
            if edit.new.is_empty() {
                println!("    {}", "(deleted)".dimmed());
            } else {
                for line in edit.new.lines() {
                    println!("    {}", format!("+ {}", line).green());
                }
            }
        }

        if let Some(ref suggestion) = finding.suggestion {
            println!("    {} {}", "→".green(), suggestion.green());
        }

        // ── Apply decision ──
        let apply = if apply_all {
            println!("    {}", "Applying (--all)".green());
            true
        } else {
            print!("    {} ", "Apply? [y/n/q]".dimmed());
            io::stdout().flush().unwrap_or(());

            let stdin = io::stdin();
            let response = stdin
                .lock()
                .lines()
                .next()
                .and_then(|l| l.ok())
                .unwrap_or_default();

            match response.trim().to_lowercase().as_str() {
                "y" | "yes" => true,
                "q" | "quit" => {
                    println!("    {}", "Quit.".dimmed());
                    quit = true;
                    false
                }
                _ => {
                    skipped += 1;
                    println!("    {}", "Skipped.".dimmed());
                    false
                }
            }
        };

        if apply {
            for edit in &finding.edits {
                match apply_edit(root, edit) {
                    Ok(()) => {
                        applied_edits += 1;
                        applied_files.insert(edit.file.clone());
                    }
                    Err(msg) => eprintln!("    {}", msg.yellow()),
                }
            }
        }

        println!();
    }

    println!(
        "  Applied {} edits across {} files. {} findings skipped.",
        applied_edits.to_string().green(),
        applied_files.len().to_string().green(),
        skipped.to_string().dimmed(),
    );
    println!();
}

fn resolve_path(root: &Path, file: &str) -> std::path::PathBuf {
    if let Some(rest) = file.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return std::path::PathBuf::from(home).join(rest);
    }
    if std::path::Path::new(file).is_absolute() {
        return std::path::PathBuf::from(file);
    }
    root.join(file)
}

fn apply_edit(root: &Path, edit: &Edit) -> Result<(), String> {
    let path = resolve_path(root, &edit.file);

    let contents = std::fs::read_to_string(&path)
        .map_err(|e| format!("Could not read {}: {}", edit.file, e))?;

    let count = contents.matches(edit.old.as_str()).count();
    if count == 0 {
        return Err(format!(
            "Could not find exact text in {}, skipping",
            edit.file
        ));
    }
    if count > 1 {
        return Err(format!(
            "Text appears multiple times in {}, skipping",
            edit.file
        ));
    }

    let updated = contents.replacen(&edit.old, &edit.new, 1);
    std::fs::write(&path, updated)
        .map_err(|e| format!("Could not write {}: {}", edit.file, e))?;

    Ok(())
}
