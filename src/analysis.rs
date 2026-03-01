use crate::config::Config;
use crate::discovery::DiscoveredFile;
use crate::parser::Finding;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Write;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

enum Provider {
    Anthropic { api_key: String, endpoint: String },
    OpenAI { api_key: String, endpoint: String },
    Ollama { endpoint: String },
}

const MAX_ANALYSIS_CHARS: usize = 100_000;
const TRUNCATED_FILE_CHARS: usize = 5_000;

fn strip_markdown_code_fences(text: &str) -> String {
    let mut lines: Vec<&str> = text.trim_start().lines().collect();

    if let Some(first) = lines.first() {
        let first_trimmed = first.trim();
        if first_trimmed.starts_with("```json") || first_trimmed == "```" {
            lines.remove(0);
        }
    }

    if let Some(last) = lines.last() {
        if last.trim() == "```" {
            lines.pop();
        }
    }

    lines.join("\n").trim().to_string()
}

fn with_spinner<T>(message: &str, f: impl FnOnce() -> T) -> T {
    let running = Arc::new(AtomicBool::new(true));
    let running_for_thread = Arc::clone(&running);
    let message_owned = message.to_string();

    let handle = std::thread::spawn(move || {
        let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let mut i = 0usize;
        while running_for_thread.load(Ordering::Relaxed) {
            eprint!("\r{} {}", message_owned, frames[i % frames.len()]);
            let _ = std::io::stderr().flush();
            i += 1;
            std::thread::sleep(Duration::from_millis(90));
        }
    });

    let result = f();

    running.store(false, Ordering::Relaxed);
    let _ = handle.join();
    eprint!("\r{}\r", " ".repeat(message.chars().count() + 4));
    let _ = std::io::stderr().flush();

    result
}

/// Analyze instruction files using configured AI provider.
/// Returns findings that require semantic understanding:
/// conflicts, contradictions, redundancy, unclear instructions.
pub fn analyze(files: &[DiscoveredFile], config: &Config) -> Result<Vec<Finding>, String> {
    let (provider_name, provider) = resolve_provider(config)?;
    let model = resolve_model(config, &provider_name);

    let mut prompt_files: Vec<(String, String, bool, String)> = files
        .iter()
        .map(|f| {
            (
                f.path.clone(),
                f.tool.clone(),
                f.is_global,
                f.content.clone(),
            )
        })
        .collect();

    let mut total_chars: usize = prompt_files
        .iter()
        .map(|(_, _, _, content)| content.chars().count())
        .sum();
    if total_chars > MAX_ANALYSIS_CHARS {
        eprintln!("Large instruction set — truncating files over 100k chars for analysis.");

        let mut by_size: Vec<usize> = (0..prompt_files.len()).collect();
        by_size.sort_by_key(|&idx| std::cmp::Reverse(prompt_files[idx].3.chars().count()));

        for idx in by_size {
            if total_chars <= MAX_ANALYSIS_CHARS {
                break;
            }

            let content = &mut prompt_files[idx].3;
            let original_chars = content.chars().count();
            if original_chars <= TRUNCATED_FILE_CHARS {
                continue;
            }

            let kept: String = content.chars().take(TRUNCATED_FILE_CHARS).collect();
            let omitted = original_chars - TRUNCATED_FILE_CHARS;
            let truncated = format!("{}\n\n[... truncated, {} chars omitted ...]", kept, omitted);
            let truncated_chars = truncated.chars().count();

            *content = truncated;
            total_chars = total_chars - original_chars + truncated_chars;
        }
    }

    // Build the prompt with all file contents
    let mut file_context = String::new();
    for (path, tool, is_global, content) in &prompt_files {
        file_context.push_str(&format!(
            "<file path=\"{}\" tool=\"{}\" global=\"{}\">\n{}\n</file>\n\n",
            path, tool, is_global, content
        ));
    }

    let prompt = format!(
        r#"Be thorough. Report all findings including minor inconsistencies, subtle redundancies, and potential confusion points.

You are analyzing AI agent instruction files from a software project. Each file is tagged with which tool reads it:
- tool="claude" → Claude Code
- tool="agents" → Codex / OpenAI agents
- tool="cursor" → Cursor
- tool="unknown" → docs, README (context only, not loaded by any tool)

Each tool only sees its own files. A global ~/.claude/CLAUDE.md and a project CLAUDE.md are both seen by Claude Code. A ~/.claude/CLAUDE.md and a ~/.codex/AGENTS.md are seen by different tools.

<instruction_files>
{file_context}
</instruction_files>

Find:

CONFLICTS — Two files that the same tool reads giving opposite instructions on the same topic. One file says "always write tests" while another says "skip tests for small changes", or one says "use interfaces" while another says "use type aliases".

REDUNDANCY — The same instruction repeated in multiple files that the same tool reads, wasting that tool's instruction budget.

UNCLEAR — Instructions that are ambiguous or that an agent could reasonably interpret two different ways. References to external files or policies without enough context for the agent to act on them.

Respond with a JSON array. No markdown fences, no explanation. Each object:
{{"kind": "conflict"|"redundancy"|"unclear", "severity": "error"|"warning"|"info", "title": "short title under 60 chars", "description": "1-2 sentences on why this matters for agent behavior", "locations": [{{"file": "path", "line": number, "text": "relevant text"}}], "suggestion": "human-readable description of the fix", "edits": [{{"file": "path/to/file.md", "old": "exact text to find in the file", "new": "replacement text"}}]}}

EDITS FORMAT:

"old" must be an EXACT substring of the current file contents (copy-paste precision, including newlines and whitespace)
"new" is the replacement. Use "" (empty string) to delete the old text entirely.
One finding can have multiple edits across different files.
If the fix requires human judgment (e.g. choosing between two options), set edits to [] and explain in "suggestion".
For redundancy fixes: the edit should delete the redundant text, not the original.
For conflict fixes: the edit should update the wrong file to match the correct one. If you can't determine which is correct, set edits to [] and explain in "suggestion".
For unclear fixes: the edit should replace the vague text with a more specific version.
Keep edits minimal — change only what's needed, don't rewrite entire files.

If no issues, respond with [].
"#
    );
    let text = with_spinner("Analyzing...", || {
        request_analysis_text(&provider, &model, &prompt)
    })?;
    let cleaned_text = strip_markdown_code_fences(&text);

    // Parse the JSON array of findings; retry the API call once on parse failure
    let raw_findings: Vec<RawFinding> = match serde_json::from_str(&cleaned_text) {
        Ok(findings) => findings,
        Err(_) => {
            eprintln!("  Response wasn't valid JSON, retrying...");
            let retry_text = with_spinner("Analyzing...", || {
                request_analysis_text(&provider, &model, &prompt)
            })?;
            let retry_cleaned = strip_markdown_code_fences(&retry_text);
            serde_json::from_str(&retry_cleaned).map_err(|e| {
                format!(
                    "Failed to parse findings JSON: {} — raw: {}",
                    e,
                    &retry_cleaned[..200.min(retry_cleaned.len())]
                )
            })?
        }
    };

    let findings = raw_findings
        .into_iter()
        .map(|raw| Finding {
            kind: raw.kind,
            severity: raw.severity,
            title: raw.title,
            description: raw.description,
            locations: raw
                .locations
                .into_iter()
                .map(|loc| crate::parser::Location {
                    file: loc.file,
                    line: loc.line,
                    text: loc.text,
                })
                .collect(),
            suggestion: raw.suggestion,
            edits: raw
                .edits
                .into_iter()
                .map(|e| crate::parser::Edit {
                    file: e.file,
                    old: e.old,
                    new: e.new,
                })
                .collect(),
        })
        .collect();

    Ok(filter_cross_tool_redundancy(findings, files))
}

fn filter_cross_tool_redundancy(findings: Vec<Finding>, files: &[DiscoveredFile]) -> Vec<Finding> {
    let file_tools: HashMap<&str, &str> = files
        .iter()
        .map(|f| (f.path.as_str(), f.tool.as_str()))
        .collect();

    findings
        .into_iter()
        .filter(|finding| {
            if finding.kind != "redundancy" {
                return true;
            }

            let mut tool_counts: HashMap<&str, usize> = HashMap::new();
            for loc in &finding.locations {
                if let Some(tool) = tool_for_location(&loc.file, &file_tools) {
                    *tool_counts.entry(tool).or_insert(0) += 1;
                }
            }

            tool_counts.values().any(|count| *count >= 2)
        })
        .collect()
}

fn tool_for_location<'a>(
    location_file: &str,
    file_tools: &'a HashMap<&str, &str>,
) -> Option<&'a str> {
    if let Some(tool) = file_tools.get(location_file) {
        return Some(*tool);
    }

    let normalized = location_file.trim_start_matches("./");
    if let Some(tool) = file_tools.get(normalized) {
        return Some(*tool);
    }

    let filename = normalized.rsplit('/').next().unwrap_or(normalized);
    let mut matched_tool: Option<&str> = None;
    for (path, tool) in file_tools {
        let candidate_filename = path.rsplit('/').next().unwrap_or(path);
        if candidate_filename == filename {
            if matched_tool.is_some() {
                return None; // ambiguous filename match
            }
            matched_tool = Some(*tool);
        }
    }

    if let Some(tool) = matched_tool {
        return Some(tool);
    }

    None
}

fn resolve_provider(config: &Config) -> Result<(String, Provider), String> {
    let provider_raw = config.ai.provider.trim();
    let provider = provider_raw.to_lowercase();
    match provider.as_str() {
        "anthropic" => {
            let api_key = resolve_api_key(
                config.ai.anthropic.api_key.as_deref(),
                "ANTHROPIC_API_KEY",
                "No API key configured. Run `agint config` to set up, or set ANTHROPIC_API_KEY.",
            )?;
            let endpoint = normalize_anthropic_endpoint(
                config
                    .ai
                    .anthropic
                    .endpoint
                    .as_deref()
                    .unwrap_or("https://api.anthropic.com/v1/messages"),
            );
            Ok((provider, Provider::Anthropic { api_key, endpoint }))
        }
        "openai" => {
            let api_key = resolve_api_key(
                config.ai.openai.api_key.as_deref(),
                "OPENAI_API_KEY",
                "No API key configured. Run `agint config` to set up, or set OPENAI_API_KEY.",
            )?;
            let endpoint = normalize_openai_compatible_endpoint(
                config
                    .ai
                    .openai
                    .endpoint
                    .as_deref()
                    .unwrap_or("https://api.openai.com/v1/chat/completions"),
            );
            Ok((provider, Provider::OpenAI { api_key, endpoint }))
        }
        "ollama" => {
            let endpoint = normalize_openai_compatible_endpoint(
                config
                    .ai
                    .ollama
                    .endpoint
                    .as_deref()
                    .unwrap_or("http://localhost:11434/v1/chat/completions"),
            );
            Ok((provider, Provider::Ollama { endpoint }))
        }
        _ => Err(format!(
            "Unknown provider '{}' in config. Supported: anthropic, openai, ollama",
            provider_raw
        )),
    }
}

fn resolve_model(config: &Config, provider: &str) -> String {
    let candidate = config.ai.model.clone();
    if crate::config::model_looks_like_provider(provider, &candidate) {
        candidate
    } else {
        crate::config::provider_model_defaults(provider).to_string()
    }
}

fn resolve_api_key(
    config_value: Option<&str>,
    env_var: &str,
    missing_message: &str,
) -> Result<String, String> {
    if let Some(value) = config_value {
        let trimmed = value.trim();
        if !trimmed.is_empty() && !trimmed.ends_with("...") {
            return Ok(trimmed.to_string());
        }
    }

    if let Ok(value) = std::env::var(env_var) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }

    Err(missing_message.to_string())
}

fn normalize_openai_compatible_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{}/chat/completions", trimmed)
    } else {
        format!("{}/v1/chat/completions", trimmed)
    }
}

fn normalize_anthropic_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1/messages") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{}/messages", trimmed)
    } else {
        format!("{}/v1/messages", trimmed)
    }
}

fn short_error_body(body: &str) -> String {
    let one_line = body.split_whitespace().collect::<Vec<&str>>().join(" ");
    if one_line.is_empty() {
        "request failed".to_string()
    } else if one_line.len() > 180 {
        format!("{}...", &one_line[..180])
    } else {
        one_line
    }
}


fn request_analysis_text(provider: &Provider, model: &str, prompt: &str) -> Result<String, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {}", e))?;

    match provider {
        Provider::Anthropic { api_key, endpoint } => {
            let body = serde_json::json!({
                "model": model,
                "max_tokens": 16384,
                "temperature": 0,
                "messages": [
                    {
                        "role": "user",
                        "content": prompt
                    }
                ]
            });

            let response = client
                .post(endpoint)
                .header("x-api-key", api_key)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .map_err(|e| {
                    if e.is_timeout() {
                        "AI provider took too long to respond (>5 min). Try again or switch providers with `agint config`.".to_string()
                    } else {
                        format!("API request failed: {}", e)
                    }
                })?;

            if !response.status().is_success() {
                let status = response.status();
                let body = response.text().unwrap_or_default();
                return Err(format!(
                    "API returned {}: {}",
                    status,
                    short_error_body(&body)
                ));
            }

            let api_response: AnthropicResponse = response
                .json()
                .map_err(|e| format!("Failed to parse API response: {}", e))?;

            let text = api_response
                .content
                .iter()
                .filter_map(|block| {
                    if block.content_type == "text" {
                        Some(block.text.as_str())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("");

            if text.trim().is_empty() {
                Err("API response did not include text content".to_string())
            } else {
                Ok(text)
            }
        }
        Provider::OpenAI { api_key, endpoint } => {
            request_openai_compatible(&client, endpoint, model, prompt, Some(api_key.as_str()))
        }
        Provider::Ollama { endpoint } => {
            request_openai_compatible(&client, endpoint, model, prompt, None)
        }
    }
}

fn request_openai_compatible(
    client: &reqwest::blocking::Client,
    endpoint: &str,
    model: &str,
    prompt: &str,
    api_key: Option<&str>,
) -> Result<String, String> {
    let body = if model.to_lowercase().starts_with("gpt-5") {
        serde_json::json!({
            "model": model,
            "max_completion_tokens": 16384,
            "reasoning_effort": "none",
            "messages": [
                {
                    "role": "user",
                    "content": prompt
                }
            ]
        })
    } else {
        serde_json::json!({
            "model": model,
            "max_tokens": 16384,
            "temperature": 0,
            "messages": [
                {
                    "role": "user",
                    "content": prompt
                }
            ]
        })
    };

    let mut request = client
        .post(endpoint)
        .header("content-type", "application/json");
    if let Some(key) = api_key {
        request = request.header("authorization", format!("Bearer {}", key));
    }

    let response = request
        .json(&body)
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                "AI provider took too long to respond (>5 min). Try again or switch providers with `agint config`.".to_string()
            } else {
                format!("API request failed: {}", e)
            }
        })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().unwrap_or_default();
        return Err(format!(
            "API returned {}: {}",
            status,
            short_error_body(&body)
        ));
    }

    let api_response: OpenAiResponse = response
        .json()
        .map_err(|e| format!("Failed to parse API response: {}", e))?;

    let text = api_response
        .choices
        .first()
        .map(|choice| choice.message.content.clone())
        .unwrap_or_default();

    if text.trim().is_empty() {
        Err("API response did not include text content".to_string())
    } else {
        Ok(text)
    }
}

// ── API response types ──

#[derive(Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicContentBlock>,
}

#[derive(Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    content_type: String,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct OpenAiResponse {
    #[serde(default)]
    choices: Vec<OpenAiChoice>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiMessage,
}

#[derive(Deserialize)]
struct OpenAiMessage {
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct RawFinding {
    kind: String,
    severity: String,
    title: String,
    description: String,
    locations: Vec<RawLocation>,
    suggestion: Option<String>,
    #[serde(default)]
    edits: Vec<RawEdit>,
}

#[derive(Deserialize)]
struct RawLocation {
    #[serde(alias = "path", default)]
    file: String,
    #[serde(default)]
    line: usize,
    #[serde(alias = "content", alias = "quote", default)]
    text: String,
}

#[derive(Deserialize)]
struct RawEdit {
    #[serde(alias = "path")]
    file: String,
    old: String,
    new: String,
}
