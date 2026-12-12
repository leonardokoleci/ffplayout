use fancy_regex::Regex;

use crate::utils::config::EpgRules;

const MAX_RULES: usize = 64;
const MAX_RULE_ID: usize = 64;
const MAX_PATTERN: usize = 512;
const MAX_TITLE: usize = 200;

/// Validate the EPG grouping rules. These are used only when exporting an
/// EPG, so a failure here rejects the config change without affecting playout.
pub(crate) fn validate(rules: &EpgRules) -> Result<(), String> {
    if rules.rules.len() > MAX_RULES {
        return Err(format!("at most {MAX_RULES} EPG rules are supported"));
    }

    let mut ids: Vec<&str> = Vec::new();

    for rule in &rules.rules {
        let context = || format!("EPG rule {:?}", rule.id);

        if rule.id.is_empty() || rule.id.len() > MAX_RULE_ID {
            return Err(format!(
                "{}: id must be within 1..{MAX_RULE_ID} characters",
                context()
            ));
        }

        if ids.contains(&rule.id.as_str()) {
            return Err(format!("duplicate EPG rule id: {}", rule.id));
        }
        ids.push(rule.id.as_str());

        if rule.matcher.pattern.is_empty() || rule.matcher.pattern.len() > MAX_PATTERN {
            return Err(format!(
                "{}: pattern must be within 1..{MAX_PATTERN} characters",
                context()
            ));
        }

        if rule.title.trim().is_empty() || rule.title.chars().count() > MAX_TITLE {
            return Err(format!(
                "{}: title must be within 1..{MAX_TITLE} characters",
                context()
            ));
        }

        Regex::new(&rule.matcher.pattern).map_err(|error| format!("{}: {error}", context()))?;
    }

    Ok(())
}
