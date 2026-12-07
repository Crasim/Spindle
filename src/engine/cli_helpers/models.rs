use super::Cli;
use crate::{state::State, tools::Call};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{env, fs::File, io::Read, path::PathBuf};

pub(crate) const GUIDANCE: &str = "Honor the user's model choice. Discover CLI model IDs and tier guidance with call_model. Choose a tier for the assignment, then set cli_model. Give a stronger helper the failed check and what was tried. Supply missing files, tools, or permissions before escalating.";

struct Tier {
    codex: &'static str,
    claude: &'static str,
    task: &'static str,
}

const TIERS: &[Tier] = &[
    Tier {
        codex: "luna",
        claude: "haiku",
        task: "Bounded edits, documentation and simple tests",
    },
    Tier {
        codex: "terra",
        claude: "sonnet",
        task: "Everyday features, regression tests and reproducible bugs",
    },
    Tier {
        codex: "sol",
        claude: "opus",
        task: "Complex changes across components and difficult debugging",
    },
    Tier {
        codex: "astra",
        claude: "fable",
        task: "The hardest long-running investigations and design problems, including repeated verified failures",
    },
];

fn codex_family(id: &str, family: &str) -> bool {
    id == family || id.starts_with("gpt-") && id.split('-').any(|part| part == family)
}

pub(crate) fn guidance() -> String {
    let tiers = TIERS
        .iter()
        .map(|tier| format!("{} / {}: {}", tier.codex, tier.claude, tier.task))
        .collect::<Vec<_>>()
        .join(". ");
    format!("{GUIDANCE} Codex / Claude tiers: {tiers}.")
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[derive(Deserialize)]
struct CodexModel {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    visibility: String,
    priority: Option<i64>,
}

fn parse_catalog(reader: impl Read) -> Option<Vec<(String, String)>> {
    #[derive(Deserialize)]
    struct Catalog {
        models: Vec<CodexModel>,
    }
    let mut models = serde_json::from_reader::<_, Catalog>(reader).ok()?.models;
    models.retain(|m| m.visibility == "list" && valid_id(&m.slug));
    models.sort_by_key(|m| m.priority.unwrap_or(i64::MAX));
    let mut seen = std::collections::HashSet::new();
    Some(
        models
            .into_iter()
            .filter(|m| seen.insert(m.slug.clone()))
            .map(|m| {
                let description = m
                    .description
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                (m.slug, description.chars().take(180).collect())
            })
            .collect(),
    )
}

fn choices(cli: Cli) -> Vec<(String, String)> {
    if cli == Cli::Claude {
        return TIERS
            .iter()
            .map(|t| (t.claude.to_owned(), t.task.to_owned()))
            .collect();
    }
    let dir = env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| {
        env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|p| PathBuf::from(p).join(".codex"))
    });
    const LIMIT: u64 = 8 * 1024 * 1024;
    dir.and_then(|p| File::open(p.join("models_cache.json")).ok())
        .filter(|f| f.metadata().is_ok_and(|m| m.len() <= LIMIT))
        .and_then(|f| parse_catalog(f.take(LIMIT)))
        .unwrap_or_default()
}

pub(crate) fn describe(cli: Cli) -> String {
    let options = choices(cli);
    let mut text = format!("\n\n{} model choices (cli_model):", cli.label());
    for (id, note) in &options {
        text.push_str(&format!("\n- {id}: {note}"));
        if cli == Cli::Codex
            && let Some(tier) = TIERS.iter().find(|t| codex_family(id, t.codex))
        {
            text.push_str(&format!(" ({} tier: {})", tier.claude, tier.task));
        }
    }
    if options.is_empty() {
        text.push_str("\nNo local model catalog available. Use default or an exact model ID supplied by the user.");
    }
    text.push_str("\n- default: let the installed CLI choose.");
    text
}

fn select(cli: Cli, options: &[(String, String)], requested: Option<&str>) -> Result<String> {
    let Some(id) = requested else {
        let general = options.iter().find(|(id, _)| match cli {
            Cli::Codex => codex_family(id, "terra"),
            Cli::Claude => id == "sonnet",
        });
        return Ok(general
            .or_else(|| options.first())
            .map_or("default", |(id, _)| id.as_str())
            .to_owned());
    };
    ensure!(
        valid_id(id),
        "Invalid CLI model ID. Use a model from helper discovery."
    );
    if let Some(tier) = TIERS
        .iter()
        .find(|t| id.eq_ignore_ascii_case(t.codex) || id.eq_ignore_ascii_case(t.claude))
    {
        return match cli {
            Cli::Claude => Ok(tier.claude.to_owned()),
            Cli::Codex => options.iter().find(|(name, _)| codex_family(name, tier.codex)).map(|(name, _)| name.clone())
                .with_context(|| format!("No visible Codex {} model in the local catalog. Use a discovered ID or provide the exact model ID.", tier.codex)),
        };
    }
    ensure!(
        id == "default"
            || options.iter().any(|(name, _)| name == id)
            || (cli == Cli::Claude && id.starts_with("claude-"))
            || (cli == Cli::Codex && options.is_empty()),
        "Unknown {} model '{id}'. Discover the available models before retrying.",
        cli.label()
    );
    Ok(id.to_owned())
}

pub(crate) fn bind(state: &State, chat: u64, call: &mut Call) -> Result<()> {
    let Call::CallModel {
        model,
        cli_model,
        assignment,
        workers,
        helper,
        ..
    } = call
    else {
        return Ok(());
    };
    let Some(cli) =
        Cli::from_id(model).filter(|_| !assignment.trim().is_empty() && workers.is_empty())
    else {
        ensure!(
            cli_model.is_none(),
            "cli_model applies to one external CLI assignment."
        );
        return Ok(());
    };
    if cli_model.is_none()
        && let Some(helper) = helper
    {
        let (thread, _) = state
            .thread_data(chat)
            .context("Conversation unavailable")?;
        let prior = super::super::helper_session::lookup(thread, helper, None)?;
        *cli_model = Some(prior.cli_model.as_deref().unwrap_or("default").to_owned());
    } else {
        *cli_model = Some(select(cli, &choices(cli), cli_model.as_deref())?);
    }
    Ok(())
}

pub(super) fn reported(cli: Cli, record: &serde_json::Value) -> Option<&str> {
    let value = match (cli, record["type"].as_str()?) {
        (Cli::Claude, "assistant") => &record["message"]["model"],
        (Cli::Codex, "turn.completed") => record.get("model").unwrap_or(&record["turn"]["model"]),
        _ => return None,
    };
    value.as_str().filter(|id| valid_id(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_options_follow_host_priority_and_visibility() {
        let rows = br#"{"models":[{"slug":"hidden","visibility":"hide","priority":0},{"slug":"general","visibility":"list","priority":1},{"slug":"general","visibility":"list","priority":8},{"slug":"quick","visibility":"list","priority":5},{"slug":"--flag","visibility":"list","priority":0}]}"#;
        let options = parse_catalog(&rows[..]).unwrap();
        assert_eq!(options.len(), 2);
        assert_eq!(select(Cli::Codex, &options, None).unwrap(), "general");
        assert_eq!(
            select(Cli::Codex, &options, Some("quick")).unwrap(),
            "quick"
        );
        assert!(select(Cli::Codex, &options, Some("hidden")).is_err());
        assert_eq!(select(Cli::Codex, &[], None).unwrap(), "default");
    }

    #[test]
    fn tier_names_resolve_to_the_same_rank_on_either_cli() {
        let options: Vec<_> = [
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.1-terra",
            "gpt-6-luna",
            "gpt-6-astra",
        ]
        .into_iter()
        .map(|id| (id.to_owned(), String::new()))
        .collect();
        for (codex, claude, expected) in [
            ("Luna", "haiku", "gpt-6-luna"),
            ("Terra", "sonnet", "gpt-6.1-terra"),
            ("Sol", "opus", "gpt-6.2-sol"),
            ("Astra", "fable", "gpt-6.2-astra"),
        ] {
            for alias in [codex, claude] {
                assert_eq!(
                    select(Cli::Claude, &choices(Cli::Claude), Some(alias)).unwrap(),
                    claude
                );
                assert_eq!(select(Cli::Codex, &options, Some(alias)).unwrap(), expected);
            }
        }
        assert_eq!(select(Cli::Codex, &options, None).unwrap(), "gpt-6.1-terra");
        assert!(select(Cli::Codex, &options[..1], Some("Fable")).is_err());
        assert_eq!(
            select(Cli::Codex, &options, Some("gpt-6-astra")).unwrap(),
            "gpt-6-astra"
        );
    }

    #[test]
    fn claude_tiers_and_cli_default_are_explicit() {
        let options = choices(Cli::Claude);
        assert_eq!(select(Cli::Claude, &options, None).unwrap(), "sonnet");
        for id in [
            "haiku",
            "sonnet",
            "opus",
            "fable",
            "claude-opus-4-6",
            "default",
        ] {
            assert_eq!(select(Cli::Claude, &options, Some(id)).unwrap(), id);
        }
        for id in ["", "--model", "opus --flag", "gpt-unknown"] {
            assert!(select(Cli::Claude, &options, Some(id)).is_err());
        }
    }
}
