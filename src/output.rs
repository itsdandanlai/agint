use crate::discovery::DiscoveredFile;
use crate::parser::Finding;
use colored::Colorize;

pub fn header(text: &str) {
    println!();
    println!("  {}", text.white().bold());
}

pub fn success(text: &str) {
    println!("  {} {}", "✓".green(), text.green());
    println!();
}

pub fn warning(text: &str) {
    println!("  {} {}", "⚠".yellow(), text.yellow());
}

pub fn error(text: &str) -> String {
    format!("  {} {}", "✕".red(), text.red())
}

pub fn hint(text: &str) {
    println!("  {}", text.dimmed());
}

pub fn dim_line(text: &str) {
    println!("  {}", text.dimmed());
}

pub fn dim(text: &str) -> colored::ColoredString {
    text.dimmed()
}

pub fn tool_dot(tool: &str) -> colored::ColoredString {
    match tool {
        "claude" => "●".truecolor(212, 154, 106),
        "agents" => "●".truecolor(138, 200, 106),
        "cursor" => "●".truecolor(106, 138, 200),
        _ => "●".dimmed(),
    }
}

/// Print a summary of discovered files.
pub fn file_summary(files: &[DiscoveredFile]) {
    let global_count = files.iter().filter(|f| f.is_global).count();
    let project_count = files.iter().filter(|f| !f.is_global).count();

    let mut tools: Vec<&str> = files.iter().map(|f| f.tool.as_str()).collect();
    tools.sort();
    tools.dedup();

    println!(
        "  Found {} files ({} project, {} global) across {} tools",
        files.len().to_string().white().bold(),
        project_count.to_string().dimmed(),
        global_count.to_string().dimmed(),
        tools.len().to_string().dimmed(),
    );

    // List files compactly
    for file in files {
        let badge = if file.is_global { " (global)" } else { "" };
        println!(
            "    {} {}{}",
            tool_dot(&file.tool),
            file.path.dimmed(),
            badge.dimmed()
        );
    }
}

/// Print the full findings report.
pub fn findings_report(findings: &[Finding]) {
    let errors = findings.iter().filter(|f| f.severity == "error").count();
    let warnings = findings.iter().filter(|f| f.severity == "warning").count();
    let infos = findings.iter().filter(|f| f.severity == "info").count();

    // Summary line
    println!(
        "  {} {} {}",
        if errors > 0 {
            format!("{} errors", errors).red().bold().to_string()
        } else {
            "0 errors".dimmed().to_string()
        },
        if warnings > 0 {
            format!("{} warnings", warnings).yellow().to_string()
        } else {
            "0 warnings".dimmed().to_string()
        },
        if infos > 0 {
            format!("{} info", infos).dimmed().to_string()
        } else {
            "0 info".dimmed().to_string()
        },
    );
    println!();

    // Print each finding
    for (i, finding) in findings.iter().enumerate() {
        print_finding(finding, i + 1);
    }
}

fn print_finding(finding: &Finding, _index: usize) {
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
        _ => finding.kind.dimmed(),
    };

    // Title line
    println!(
        "  {} {:<10} {}",
        severity_icon,
        kind_label,
        finding.title.white().bold()
    );

    // Locations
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

    // Description
    let wrapped = textwrap::wrap(&finding.description, 72);
    for line in &wrapped {
        println!("    {}", line.dimmed());
    }

    // Suggestion
    if let Some(ref suggestion) = finding.suggestion {
        println!("    {} {}", "→".green(), suggestion.green());
    }

    println!();
}
