use crate::output;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process;

const CONFIG_RELATIVE_PATH: &str = ".config/agint/config.toml";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ai: AiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub provider: String,
    pub model: String,
    pub anthropic: AnthropicConfig,
    pub openai: OpenAiConfig,
    pub ollama: OllamaConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnthropicConfig {
    pub api_key: Option<String>,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiConfig {
    pub api_key: Option<String>,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OllamaConfig {
    pub endpoint: Option<String>,
}

pub fn provider_model_defaults(provider: &str) -> &'static str {
    match provider.trim().to_lowercase().as_str() {
        "openai" => "gpt-5.2",
        "ollama" => "qwen2.5:32b",
        _ => "claude-sonnet-4-6",
    }
}

pub fn model_looks_like_provider(provider: &str, model: &str) -> bool {
    let provider = provider.trim().to_lowercase();
    let model = model.trim().to_lowercase();

    if model.is_empty() {
        return false;
    }

    match provider.as_str() {
        "anthropic" => model.starts_with("claude-") || model.contains("claude"),
        "openai" => {
            model.starts_with("gpt-")
                || model.starts_with("o1")
                || model.starts_with("o3")
                || model.starts_with("o4")
        }
        "ollama" => {
            !(model.starts_with("gpt-")
                || model.starts_with("o1")
                || model.starts_with("o3")
                || model.starts_with("o4")
                || model.contains("claude"))
        }
        _ => true,
    }
}

impl Config {
    pub fn set_provider_defaults(&mut self, provider: &str) {
        let normalized = provider.trim().to_lowercase();
        let model = provider_model_defaults(&normalized);

        self.ai.provider = normalized;
        self.ai.model = model.to_string();
    }

    pub fn normalize_models(mut self) -> Self {
        let provider = self.ai.provider.trim().to_lowercase();
        let default_model = provider_model_defaults(&provider);

        if !model_looks_like_provider(&provider, &self.ai.model) {
            self.ai.model = default_model.to_string();
        }

        self
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: "anthropic".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            anthropic: AnthropicConfig::default(),
            openai: OpenAiConfig::default(),
            ollama: OllamaConfig::default(),
        }
    }
}

impl Default for AnthropicConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            endpoint: Some("https://api.anthropic.com/v1/messages".to_string()),
        }
    }
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            endpoint: Some("https://api.openai.com/v1/chat/completions".to_string()),
        }
    }
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            endpoint: Some("http://localhost:11434/v1/chat/completions".to_string()),
        }
    }
}

pub fn config_path() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").map_err(|_| "Could not resolve HOME directory".to_string())?;
    Ok(PathBuf::from(home).join(CONFIG_RELATIVE_PATH))
}

pub fn load() -> Result<Config, String> {
    match load_existing()? {
        Some(cfg) => Ok(cfg),
        None => {
            let cfg = Config::default();
            let _ = save(&cfg);
            Ok(cfg)
        }
    }
}

pub fn load_existing() -> Result<Option<Config>, String> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(None);
    }

    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read config at {}: {}", path.display(), e))?;
    toml::from_str::<Config>(&raw)
        .map(|cfg| Some(cfg.normalize_models()))
        .map_err(|e| format!("Failed to parse config at {}: {}", path.display(), e))
}

pub fn save(config: &Config) -> Result<PathBuf, String> {
    let path = config_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create config directory {}: {}",
                parent.display(),
                e
            )
        })?;
    }

    let toml =
        toml::to_string_pretty(config).map_err(|e| format!("Failed to serialize config: {}", e))?;
    fs::write(&path, toml)
        .map_err(|e| format!("Failed to write config file {}: {}", path.display(), e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).ok();
    }

    Ok(path)
}

pub fn interactive_setup() {
    let config_path = match config_path() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("{}", output::error(&e));
            process::exit(1);
        }
    };

    let loaded_config = load_existing();

    if config_path.exists() {
        match &loaded_config {
            Ok(Some(cfg)) => print_current_config(cfg),
            Ok(None) => {}
            Err(e) => output::warning(&format!("Existing config could not be loaded: {}", e)),
        }
        println!();

        match prompt_input("Update? [y/n]") {
            Ok(answer) => {
                if !answer.trim().eq_ignore_ascii_case("y") {
                    output::hint("No changes made.");
                    return;
                }
            }
            Err(e) => {
                eprintln!("{}", output::error(&e));
                process::exit(1);
            }
        }
    }

    println!("Select provider:");
    println!("1) Anthropic (Claude)");
    println!("2) OpenAI (GPT)");
    println!("3) Ollama (local)");

    // Start from existing config so all other provider sections are preserved.
    let mut cfg = loaded_config.ok().flatten().unwrap_or_default();

    let provider_choice = loop {
        match prompt_input("Enter choice [1-3]:") {
            Ok(choice) => match choice.trim() {
                "1" | "2" | "3" => break choice,
                _ => {
                    output::warning("Please enter 1, 2, or 3.");
                }
            },
            Err(e) => {
                eprintln!("{}", output::error(&e));
                process::exit(1);
            }
        }
    };

    match provider_choice.trim() {
        "1" => {
            cfg.set_provider_defaults("anthropic");
            // Filter out the placeholder value written by Default::default().
            let existing_key = cfg
                .ai
                .anthropic
                .api_key
                .clone()
                .filter(|k| !k.trim().is_empty() && !k.trim().ends_with("..."));
            let prompt = match &existing_key {
                Some(k) => {
                    format!(
                        "API key [current: {}] (press Enter to keep):",
                        mask_api_key(k)
                    )
                }
                None => "API key:".to_string(),
            };
            match prompt_input(&prompt) {
                Ok(key) => {
                    let trimmed = key.trim().to_string();
                    if trimmed.is_empty() {
                        cfg.ai.anthropic.api_key = existing_key;
                    } else {
                        cfg.ai.anthropic.api_key = Some(trimmed);
                    }
                }
                Err(e) => {
                    eprintln!("{}", output::error(&e));
                    process::exit(1);
                }
            }
        }
        "2" => {
            cfg.set_provider_defaults("openai");
            let existing_key = cfg
                .ai
                .openai
                .api_key
                .clone()
                .filter(|k| !k.trim().is_empty());
            let prompt = match &existing_key {
                Some(k) => {
                    format!(
                        "API key [current: {}] (press Enter to keep):",
                        mask_api_key(k)
                    )
                }
                None => "API key:".to_string(),
            };
            match prompt_input(&prompt) {
                Ok(key) => {
                    let trimmed = key.trim().to_string();
                    if trimmed.is_empty() {
                        cfg.ai.openai.api_key = existing_key;
                    } else {
                        cfg.ai.openai.api_key = Some(trimmed);
                    }
                }
                Err(e) => {
                    eprintln!("{}", output::error(&e));
                    process::exit(1);
                }
            }
        }
        "3" => {
            cfg.set_provider_defaults("ollama");
            let existing_endpoint = cfg
                .ai
                .ollama
                .endpoint
                .clone()
                .filter(|e| !e.trim().is_empty());
            let prompt = match &existing_endpoint {
                Some(ep) => format!("Endpoint URL [current: {}] (press Enter to keep):", ep),
                None => "Endpoint URL [default: http://localhost:11434]:".to_string(),
            };
            let endpoint = match prompt_input(&prompt) {
                Ok(v) => v.trim().to_string(),
                Err(e) => {
                    eprintln!("{}", output::error(&e));
                    process::exit(1);
                }
            };
            if endpoint.is_empty() {
                cfg.ai.ollama.endpoint =
                    existing_endpoint.or_else(|| Some("http://localhost:11434".to_string()));
            } else {
                cfg.ai.ollama.endpoint = Some(endpoint);
            }
        }
        _ => unreachable!(),
    }

    if let Err(e) = save(&cfg) {
        eprintln!("{}", output::error(&e));
        process::exit(1);
    }

    println!("Config saved to ~/.config/agint/config.toml");
    println!("Run `agint check` to scan your project.");
}

pub fn print_current_config(cfg: &Config) {
    output::header("Current config");
    output::dim_line(&format!("Provider: {}", cfg.ai.provider));
    output::dim_line(&format!("Model: {}", cfg.ai.model));
    output::dim_line(&format!("API key: {}", display_api_key(cfg)));
}

pub fn display_api_key(cfg: &Config) -> String {
    let provider = cfg.ai.provider.trim().to_lowercase();
    let key = match provider.as_str() {
        "anthropic" => cfg
            .ai
            .anthropic
            .api_key
            .clone()
            .or_else(|| std::env::var("ANTHROPIC_API_KEY").ok()),
        "openai" => cfg
            .ai
            .openai
            .api_key
            .clone()
            .or_else(|| std::env::var("OPENAI_API_KEY").ok()),
        "ollama" => return "(not required for ollama)".to_string(),
        _ => return "(unknown provider)".to_string(),
    };

    match key {
        Some(k) => {
            let trimmed = k.trim();
            if trimmed.is_empty() || trimmed.ends_with("...") {
                "(not set)".to_string()
            } else {
                mask_api_key(trimmed)
            }
        }
        None => "(not set)".to_string(),
    }
}

pub fn mask_api_key(key: &str) -> String {
    if key.is_empty() {
        return "(not set)".to_string();
    }

    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 10 {
        return "****".to_string();
    }

    let first: String = chars.iter().take(6).collect();
    let last: String = chars
        .iter()
        .rev()
        .take(4)
        .collect::<Vec<&char>>()
        .into_iter()
        .rev()
        .copied()
        .collect();
    format!("{}...{}", first, last)
}

pub fn prompt_input(prompt: &str) -> Result<String, String> {
    print!("{} ", prompt);
    io::stdout()
        .flush()
        .map_err(|e| format!("Failed to flush stdout: {}", e))?;

    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .map_err(|e| format!("Failed to read input: {}", e))?;
    Ok(input)
}
