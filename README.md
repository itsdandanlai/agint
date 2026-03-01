# agint

Lint your AI agent instruction files.

Scans CLAUDE.md, AGENTS.md, .cursorrules, and other AI agent instruction files for conflicts, stale references, drift, and redundancy. Uses static analysis for structural issues and AI (Claude, GPT, or local models) for semantic analysis like contradictions and ambiguity.

## Install

```bash
cargo install agint
```

## Quick start

```bash
agint config     # pick a provider
agint check      # scan and report
```

## What it checks

| Check | How |
|---|---|
| **Conflicts** — contradictory instructions across files | AI |
| **Redundancy** — duplicated instructions within the same tool's files | AI |
| **Unclear** — ambiguous or unactionable instructions | AI |
| **Stale refs** — referenced files that don't exist | Static |
| **Budget** — instruction count vs recommended limit (~150) | Static |
| **Drift** — modification time gaps between paired instruction files | Static |

## Commands

```bash
agint check              # full scan (static + AI)
agint check --no-ai      # static checks only
agint check --json       # JSON output for CI
agint fix                # interactive apply/skip
agint files              # list discovered files
agint chain <file>       # show instruction chain for a source file
agint config             # set up AI provider
```

## Supported files

**Project-level:** `CLAUDE.md`, `AGENTS.md`, `.cursorrules`, `.cursor/rules/*.mdc`, `.claude/commands/*.md`, `.claude/rules/*.md`, `docs/**/*.md`

**User-level (global):** `~/.claude/CLAUDE.md`, `~/.cursor/rules/*.mdc`, `~/.codex/AGENTS.md`

## Providers

- **Anthropic** (recommended) — `claude-sonnet-4-6`
- **OpenAI** — `gpt-5.2`
- **Ollama** — requires 32b+ parameter models; 14b and below produce unreliable structured output

API keys are stored in `~/.config/agint/config.toml` (permissions 600). Alternatively, set `ANTHROPIC_API_KEY` or `OPENAI_API_KEY` as environment variables.

## CI

```yaml
- run: cargo install agint
- run: agint check --no-ai --json
```

## License

MIT
