mod analysis;
mod chain;
mod config;
mod discovery;
mod fix;
mod output;
mod parser;

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process;

#[derive(Parser)]
#[command(
    name = "agint",
    about = "Linter for AI agent instruction files",
    version,
    after_help = "Examples:\n  agint check\n  agint check --json\n  agint chain src/components/Sidebar.tsx\n  agint fix\n  agint fix --all\n  agint config"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,

    /// Project root directory (defaults to current directory)
    #[arg(short, long, global = true)]
    root: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan instruction files and report conflicts, staleness, drift, and budget issues
    Check {
        /// Output as JSON instead of formatted text
        #[arg(long)]
        json: bool,

        /// Skip AI analysis (only run static checks)
        #[arg(long)]
        no_ai: bool,
    },

    /// Show the resolved instruction chain for a given file path
    Chain {
        /// File path to resolve the chain for (e.g. src/components/Sidebar.tsx)
        file: String,
    },

    /// Interactively apply suggested fixes
    Fix {
        /// Apply all fixes without prompting
        #[arg(long)]
        all: bool,
    },

    /// List all discovered instruction files
    Files,

    /// Configure AI provider and API credentials
    Config,
}

fn main() {
    let cli = Cli::parse();

    if matches!(&cli.command, Commands::Config) {
        config::interactive_setup();
        return;
    }

    let loaded_config = config::load();

    let cfg = match loaded_config {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("{}", output::error(&e));
            process::exit(1);
        }
    };

    let root = cli
        .root
        .unwrap_or_else(|| std::env::current_dir().expect("Failed to get current directory"));

    if !root.is_dir() {
        eprintln!(
            "{}",
            output::error(&format!("Not a directory: {}", root.display()))
        );
        process::exit(1);
    }

    // Discover files
    let files = discovery::discover_files(&root);
    if files.is_empty() {
        output::warning("No instruction files found. Are you in a project directory?");
        process::exit(0);
    }

    match cli.command {
        Commands::Check { json, no_ai } => {
            cmd_check(&root, &files, &cfg, json, no_ai);
        }
        Commands::Chain { file } => {
            cmd_chain(&root, &files, &file);
        }
        Commands::Fix { all } => {
            cmd_fix(&root, &files, &cfg, all);
        }
        Commands::Files => {
            cmd_files(&files);
        }
        Commands::Config => {}
    }
}

fn cmd_check(
    root: &Path,
    files: &[discovery::DiscoveredFile],
    config: &config::Config,
    json: bool,
    no_ai: bool,
) {
    output::header("Scanning instruction files...");
    output::file_summary(files);
    println!();

    // Static analysis first (no API call needed)
    let mut findings = Vec::new();

    // 1. Parse all references
    let all_refs = parser::parse_all_refs(files);

    // 2. Check for stale references (files mentioned but not found)
    let stale = parser::find_stale_refs(files, &all_refs, root);
    findings.extend(stale);

    // 3. Count instruction budget
    let budget = parser::count_instructions(files);
    if let Some(finding) = budget {
        findings.push(finding);
    }

    // 4. Check cross-tool drift
    let drift = parser::check_drift(files, root);
    findings.extend(drift);
    let static_findings_count = findings.len();

    // 5. AI-powered analysis (conflicts, redundancy, unclear instructions)
    let mut ai_ran_successfully = false;
    let mut ai_failed = false;
    if !no_ai {
        match analysis::analyze(files, config) {
            Ok(ai_findings) => {
                findings.extend(ai_findings);
                ai_ran_successfully = true;
            }
            Err(e) => {
                ai_failed = true;
                output::warning(&format!("AI analysis skipped: {}", e));
                output::hint("Run `agint config` to configure a provider, or use --no-ai for static checks only.");
                println!();
            }
        }
    }

    if json {
        let json_out = serde_json::to_string_pretty(&findings).unwrap_or_default();
        println!("{}", json_out);
    } else if findings.is_empty() {
        if ai_ran_successfully {
            output::success("No issues found. Your instruction files look clean.");
        } else if ai_failed && static_findings_count == 0 {
            output::warning(
                "No static issues found. AI analysis was skipped — run `agint config` for full analysis.",
            );
            println!();
        } else if no_ai {
            output::warning("No static issues found. AI analysis was skipped (--no-ai).");
            println!();
        } else {
            output::warning("No static issues found. AI analysis did not run.");
            println!();
        }
    } else {
        output::findings_report(&findings);
    }
}

fn cmd_chain(_root: &PathBuf, files: &[discovery::DiscoveredFile], target_file: &str) {
    let resolved = chain::resolve_chain(files, target_file);
    chain::print_chain(&resolved, target_file);
}

fn cmd_fix(
    root: &Path,
    files: &[discovery::DiscoveredFile],
    config: &config::Config,
    apply_all: bool,
) {
    // Run check first to get findings
    let all_refs = parser::parse_all_refs(files);
    let mut findings = parser::find_stale_refs(files, &all_refs, root);
    if let Some(budget) = parser::count_instructions(files) {
        findings.push(budget);
    }
    findings.extend(parser::check_drift(files, root));

    match analysis::analyze(files, config) {
        Ok(ai_findings) => findings.extend(ai_findings),
        Err(e) => {
            output::warning(&format!("AI analysis skipped: {}", e));
        }
    }

    if findings.is_empty() {
        output::success("Nothing to fix.");
        return;
    }

    fix::interactive_fix(root, &findings, apply_all);
}

fn cmd_files(files: &[discovery::DiscoveredFile]) {
    output::header("Discovered instruction files");
    println!();
    for f in files {
        let tool_label = match f.tool.as_str() {
            "claude" => "Claude Code",
            "agents" => "AGENTS.md",
            "cursor" => "Cursor",
            _ => "Unknown",
        };
        println!(
            "  {} {} {}",
            output::tool_dot(&f.tool),
            output::dim(tool_label),
            f.path
        );
    }
    println!();
    output::dim_line(&format!("{} files across {} tools", files.len(), {
        let mut tools: Vec<&str> = files.iter().map(|f| f.tool.as_str()).collect();
        tools.sort();
        tools.dedup();
        tools.len()
    }));
}
