use fancy_regex::Regex;

use crate::utils::config::{EpgRuleKind, EpgRules};

const MAX_RULES: usize = 64;
const MAX_RULE_ID: usize = 64;
const MAX_PATTERN: usize = 512;
const MAX_TITLE: usize = 200;
const MAX_ROUNDING_MINUTES: u32 = 1440;

/// Validate the EPG rules. These are used only when exporting an EPG, so a
/// failure here rejects the config change without affecting playout.
pub(crate) fn validate(rules: &EpgRules) -> Result<(), String> {
    if rules.rules.len() > MAX_RULES {
        return Err(format!("at most {MAX_RULES} EPG rules are supported"));
    }

    if rules.rounding.enable
        && (rules.rounding.minutes == 0 || rules.rounding.minutes > MAX_ROUNDING_MINUTES)
    {
        return Err(format!(
            "EPG rounding interval must be within 1..{MAX_ROUNDING_MINUTES} minutes"
        ));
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

        match rule.kind {
            EpgRuleKind::Group => {
                if rule.title.trim().is_empty() || rule.title.chars().count() > MAX_TITLE {
                    return Err(format!(
                        "{}: title must be within 1..{MAX_TITLE} characters",
                        context()
                    ));
                }
            }
            EpgRuleKind::Remove => {}
            EpgRuleKind::Add => {
                if rule.text.trim().is_empty() || rule.text.chars().count() > MAX_TITLE {
                    return Err(format!(
                        "{}: text must be within 1..{MAX_TITLE} characters",
                        context()
                    ));
                }
            }
        }

        Regex::new(&rule.matcher.pattern).map_err(|error| format!("{}: {error}", context()))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate;
    use crate::utils::config::{
        EpgRounding, EpgRule, EpgRuleKind, EpgRuleMatch, EpgRulePosition, EpgRules,
    };

    fn rule(id: &str, kind: EpgRuleKind, pattern: &str, title: &str, text: &str) -> EpgRule {
        EpgRule {
            id: id.to_string(),
            enabled: true,
            kind,
            matcher: EpgRuleMatch {
                field: Default::default(),
                pattern: pattern.to_string(),
            },
            title: title.to_string(),
            text: text.to_string(),
            position: EpgRulePosition::default(),
        }
    }

    #[test]
    fn a_group_rule_requires_a_title() {
        let rules = EpgRules {
            enable: true,
            rules: vec![rule("g", EpgRuleKind::Group, "news", "", "")],
            rounding: Default::default(),
        };

        assert!(validate(&rules).is_err());

        let rules = EpgRules {
            enable: true,
            rules: vec![rule("g", EpgRuleKind::Group, "news", "News", "")],
            rounding: Default::default(),
        };

        assert!(validate(&rules).is_ok());
    }

    #[test]
    fn a_remove_rule_needs_no_title_or_text() {
        let rules = EpgRules {
            enable: true,
            rules: vec![rule("t", EpgRuleKind::Remove, r"\[HD\]", "", "")],
            rounding: Default::default(),
        };

        assert!(validate(&rules).is_ok());
    }

    #[test]
    fn an_add_rule_requires_text() {
        let rules = EpgRules {
            enable: true,
            rules: vec![rule("a", EpgRuleKind::Add, "news", "", "")],
            rounding: Default::default(),
        };

        assert!(validate(&rules).is_err());

        let rules = EpgRules {
            enable: true,
            rules: vec![rule("a", EpgRuleKind::Add, "news", "", " - Live")],
            rounding: Default::default(),
        };

        assert!(validate(&rules).is_ok());
    }

    #[test]
    fn invalid_patterns_are_rejected_for_every_kind() {
        for kind in [EpgRuleKind::Group, EpgRuleKind::Remove, EpgRuleKind::Add] {
            let rules = EpgRules {
                enable: true,
                rules: vec![rule("x", kind, "([", "", "text")],
                rounding: Default::default(),
            };

            assert!(validate(&rules).is_err());
        }
    }

    #[test]
    fn old_group_rules_without_a_kind_field_stay_valid() {
        // Rules persisted before rule kinds existed deserialize with the
        // Group default.
        let rules: EpgRules = serde_json::from_str(
            r#"{"enable":true,"rules":[{"id":"g","enabled":true,"match":{"field":"basename","pattern":"news"},"title":"News"}]}"#,
        )
        .unwrap();

        assert_eq!(rules.rules[0].kind, EpgRuleKind::Group);
        assert!(validate(&rules).is_ok());
    }

    #[test]
    fn a_rounding_interval_must_be_within_bounds() {
        let rounding = |minutes: u32| EpgRules {
            enable: true,
            rules: Vec::new(),
            rounding: EpgRounding {
                enable: true,
                minutes,
            },
        };

        assert!(validate(&rounding(0)).is_err());
        assert!(validate(&rounding(1441)).is_err());
        assert!(validate(&rounding(5)).is_ok());

        let disabled_zero = EpgRules {
            enable: true,
            rules: Vec::new(),
            rounding: EpgRounding {
                enable: false,
                minutes: 0,
            },
        };

        assert!(validate(&disabled_zero).is_ok());
    }

    #[test]
    fn old_rules_without_rounding_deserialize_with_the_default() {
        let rules: EpgRules = serde_json::from_str(r#"{"enable":true,"rules":[]}"#).unwrap();

        assert!(!rules.rounding.enable);
        assert_eq!(rules.rounding.minutes, 0);
        assert!(validate(&rules).is_ok());
    }
}
