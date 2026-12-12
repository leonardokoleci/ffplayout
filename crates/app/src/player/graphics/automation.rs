use std::{collections::BTreeMap, sync::LazyLock};

use anyhow::Result;
use log::{debug, warn};
use regex::{Captures, Regex};
use serde_json::{Value, json};

use crate::{
    player::utils::Media,
    utils::config::{GraphicsAutomation, GraphicsAutomationRule},
};

const MAX_RULES: usize = 32;
const MAX_RULE_ID: usize = 64;
const MAX_PATTERN: usize = 512;
const MAX_EVENTS: usize = 256;
const PLACEHOLDER: &str = r"\{\{([a-zA-Z_][a-zA-Z0-9_]*)\}\}";
/// Placeholders that work without capture groups in the rule pattern.
const BUILTIN_PLACEHOLDERS: [&str; 3] = ["filename", "path", "title"];

static PLACEHOLDER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(PLACEHOLDER).expect("placeholder pattern is valid"));

/// Built-in placeholder values; a rule capture group with the same name wins.
fn builtin_values(source: &str, title: Option<&str>) -> BTreeMap<String, String> {
    let filename = std::path::Path::new(source)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.to_string());
    BTreeMap::from([
        ("filename".to_string(), filename),
        ("path".to_string(), source.to_string()),
        ("title".to_string(), title.unwrap_or_default().to_string()),
    ])
}

pub(crate) struct Preview {
    pub rule: String,
    pub captures: BTreeMap<String, String>,
    pub events: Vec<Value>,
}

pub(crate) fn validate(config: &GraphicsAutomation) -> Result<(), String> {
    if config.rules.len() > MAX_RULES {
        return Err(format!(
            "at most {MAX_RULES} automation rules are supported"
        ));
    }

    let mut ids = Vec::new();

    for rule in &config.rules {
        validate_rule(rule)?;

        if ids.contains(&rule.id) {
            return Err(format!("duplicate automation rule id: {}", rule.id));
        }

        ids.push(rule.id.clone());
    }

    Ok(())
}

fn validate_automation_events(events: &[Value]) -> Result<()> {
    let normalized: Vec<Value> = events
        .iter()
        .cloned()
        .map(|mut event| {
            if event.get("action").and_then(Value::as_str) == Some("start") {
                event["action"] = json!("visibility");
                event["visible"] = json!(true);
            }

            // `at: "end"` fires when the clip finishes; the event structure is
            // validated with a placeholder time.
            if event.get("at").and_then(Value::as_str) == Some("end") {
                event["at"] = json!(0);
            }

            event
        })
        .collect();

    super::validate_events(&Value::Array(normalized))
}

fn validate_rule(rule: &GraphicsAutomationRule) -> Result<(), String> {
    let context = || format!("automation rule {}", rule.id);

    if rule.id.is_empty() || rule.id.len() > MAX_RULE_ID {
        return Err(format!(
            "{}: id must be within 1..{MAX_RULE_ID} characters",
            context()
        ));
    }

    if rule.pattern().is_empty() || rule.pattern().len() > MAX_PATTERN {
        return Err(format!(
            "{}: pattern must be within 1..{MAX_PATTERN} characters",
            context()
        ));
    }

    if rule.graphics.is_empty() || rule.graphics.len() > MAX_EVENTS {
        return Err(format!(
            "{}: graphics must contain 1..{MAX_EVENTS} events",
            context()
        ));
    }

    let regex = rule
        .regex()
        .map_err(|error| format!("{}: {error}", context()))?;
    let mut names: Vec<_> = regex.capture_names().flatten().collect();
    names.extend(BUILTIN_PLACEHOLDERS);

    for event in &rule.graphics {
        for placeholder in placeholders(event) {
            if !names.contains(&placeholder.as_str()) {
                return Err(format!(
                    "{}: placeholder {{{{{placeholder}}}}} has no capture group",
                    context()
                ));
            }
        }
    }

    let captures = validation_captures(&regex);
    let events = interpolate_all(&rule.graphics, &captures)
        .ok_or_else(|| format!("{}: invalid graphics placeholder", context()))?;

    validate_automation_events(&events).map_err(|error| format!("{}: {error:#}", context()))
}

pub(crate) fn preview(
    config: &GraphicsAutomation,
    source: &str,
    title: Option<&str>,
    ad: bool,
) -> Option<Preview> {
    if !config.enable {
        debug!("Graphics automation is disabled");
        return None;
    }

    for rule in &config.rules {
        if !rule.enabled {
            debug!("Graphics automation rule {} is disabled", rule.id);
            continue;
        }

        let regex = match rule.regex() {
            Ok(regex) => regex,
            Err(error) => {
                warn!(
                    "Graphics automation rule {} has invalid regex {:?}: {}",
                    rule.id,
                    rule.pattern(),
                    error
                );
                continue;
            }
        };
        let text = field_text(rule, source, title, ad);
        debug!(
            "Graphics automation rule {} testing {:?} text: {:?}",
            rule.id, rule.matcher.field, text
        );

        let Some(captures) = capture_values(&regex, &text, source, title) else {
            debug!(
                "Graphics automation rule {} did not match {:?}",
                rule.id,
                rule.pattern()
            );
            continue;
        };

        debug!(
            "Graphics automation rule {} matched {:?}, captures: {:?}",
            rule.id,
            rule.pattern(),
            captures
        );

        let Some(events) = interpolate_all(&rule.graphics, &captures) else {
            warn!(
                "Graphics automation rule {} could not interpolate events",
                rule.id
            );
            continue;
        };

        debug!(
            "Graphics automation rule {} generated {} event(s)",
            rule.id,
            events.len()
        );

        return Some(Preview {
            rule: rule.id.clone(),
            captures,
            events,
        });
    }

    None
}

pub(crate) fn manual_events(events: &Value) -> Vec<Value> {
    events
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![events.clone()])
}

pub(crate) fn resolve_preview(config: &GraphicsAutomation, media: &Media) -> Option<Preview> {
    let result = preview(config, &media.source, media.title.as_deref(), media.ad)?;

    if validate_automation_events(&result.events).is_err() {
        warn!(
            "Graphics automation rule {} produced invalid events for {}",
            result.rule, media.source
        );
        return None;
    }

    Some(result)
}

fn field_text(
    rule: &GraphicsAutomationRule,
    source: &str,
    title: Option<&str>,
    ad: bool,
) -> String {
    match rule.matcher.field {
        crate::utils::config::GraphicsAutomationField::Basename => std::path::Path::new(source)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| source.to_string()),
        crate::utils::config::GraphicsAutomationField::Path => source.to_string(),
        crate::utils::config::GraphicsAutomationField::Title => {
            title.unwrap_or_default().to_string()
        }
        crate::utils::config::GraphicsAutomationField::Ad => if ad { "ad" } else { "" }.to_string(),
    }
}

fn capture_values(
    regex: &fancy_regex::Regex,
    text: &str,
    source: &str,
    title: Option<&str>,
) -> Option<BTreeMap<String, String>> {
    let matched = regex.captures(text).ok().flatten()?;
    let mut captures = builtin_values(source, title);
    for name in regex.capture_names().flatten() {
        if let Some(value) = matched.name(name) {
            captures.insert(name.to_string(), value.as_str().to_string());
        }
    }

    Some(captures)
}

fn validation_captures(regex: &fancy_regex::Regex) -> BTreeMap<String, String> {
    let mut captures = BTreeMap::new();
    for name in regex.capture_names().flatten() {
        let value = if name.to_ascii_lowercase().contains("visible") {
            "true"
        } else {
            "1"
        };

        captures.insert(name.to_string(), value.to_string());
    }
    for name in BUILTIN_PLACEHOLDERS {
        captures
            .entry(name.to_string())
            .or_insert_with(|| "1".into());
    }

    captures
}

fn interpolate_all(values: &[Value], captures: &BTreeMap<String, String>) -> Option<Vec<Value>> {
    values
        .iter()
        .map(|value| interpolate(value, captures))
        .collect()
}

fn interpolate(value: &Value, captures: &BTreeMap<String, String>) -> Option<Value> {
    match value {
        Value::String(text) => {
            if let Some(name) = exact_placeholder(text) {
                return Some(parse_scalar(
                    captures.get(name).map(String::as_str).unwrap_or(""),
                ));
            }

            let replaced = PLACEHOLDER_RE.replace_all(text, |found: &Captures| {
                captures
                    .get(found[1].to_string().as_str())
                    .map(String::as_str)
                    .unwrap_or_default()
            });

            Some(Value::String(replaced.into_owned()))
        }
        Value::Array(items) => Some(Value::Array(
            items
                .iter()
                .map(|item| interpolate(item, captures))
                .collect::<Option<Vec<_>>>()?,
        )),
        Value::Object(items) => {
            let mut result = serde_json::Map::new();

            for (key, item) in items {
                result.insert(key.clone(), interpolate(item, captures)?);
            }

            Some(Value::Object(result))
        }
        other => Some(other.clone()),
    }
}

fn exact_placeholder(text: &str) -> Option<&str> {
    PLACEHOLDER_RE
        .captures(text)
        .filter(|found| found.get(0).is_some_and(|whole| whole.as_str() == text))
        .and_then(|found| found.get(1))
        .map(|name| name.as_str())
}

fn parse_scalar(raw: &str) -> Value {
    match raw {
        "true" | "show" | "on" | "yes" => Value::Bool(true),
        "false" | "hide" | "off" | "no" => Value::Bool(false),
        "null" => Value::Null,
        value => match value.parse::<i64>() {
            Ok(number) => json!(number),
            Err(_) => match value.parse::<f64>() {
                Ok(number) if number.is_finite() => json!(number),
                _ => Value::String(value.to_string()),
            },
        },
    }
}

fn placeholders(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => PLACEHOLDER_RE
            .captures_iter(text)
            .map(|found| found[1].to_string())
            .collect(),
        Value::Array(items) => items.iter().flat_map(placeholders).collect(),
        Value::Object(items) => items.values().flat_map(placeholders).collect(),
        _ => Vec::new(),
    }
}
