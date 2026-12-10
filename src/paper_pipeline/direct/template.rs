//! The unified formalization target template
//! (`mathesis.formalization-target-template.v1`), defined once.
//!
//! The roles, the nine fields with their meanings, the reading fields and the
//! priorities live here as plain data. The mechanical checks
//! (`validate.rs`), the bank projection (`whole/publication/bank.rs`), the
//! ledger projection and the agents' prompts (`render_*`, substituted for the
//! `{{CANDIDATE_FORMAT}}`, `{{AUDIT_FORMAT}}` and `{{READING_FORMAT}}`
//! placeholders of `prompts/*.md`) all read these constants, so a change here
//! cannot leave one of them behind.

/// Schema of the published `template` object of a prepared row.
pub const SCHEMA: &str = "mathesis.formalization-target-template.v1";
pub const CANDIDATES_SCHEMA: &str = "mathesis.direct-batch-candidates.v1";
pub const AUDIT_SCHEMA: &str = "mathesis.direct-batch-audit.v1";
pub const READING_SCHEMA: &str = "mathesis.direct-batch-reading.v1";

/// Largest accepted size, in characters, of a template or reading field.
pub const MAX_FIELD: usize = 20_000;
/// Largest accepted size of a reading title.
pub const MAX_TITLE: usize = 2_000;
/// The size the producer is asked to stay within (tighter than the bound).
pub const ADVISED_FIELD: usize = 3_000;

/// The open role covers both forms. The original manuscript supplies the distinction.
pub const OPEN_FORMS: [&str; 2] = ["open-question", "conjecture"];
pub const OPEN_ROLE: &str = "open_question";
pub const ROLES: [&str; 4] = ["main_result", "key_lemma", "other_result", "open_question"];

/// A named template field and the one-line meaning given to the agents.
pub struct Field {
    pub name: &'static str,
    pub meaning: &'static str,
}

pub const PREREQUISITES: &str = "prerequisites";

pub const FIELDS: [Field; 9] = [
    Field {
        name: "definitions",
        meaning: "every notion the statement uses that is not standard Mathlib vocabulary, defined exactly as the source defines it. If none is needed, say why.",
    },
    Field {
        name: "domains",
        meaning: "types/ranges of every variable.",
    },
    Field {
        name: "quantifiers",
        meaning: "the exact quantifier order.",
    },
    Field {
        name: "assumptions",
        meaning: "every hypothesis. Never add a hypothesis the source does not make, and never assume a lemma's conclusion to weaken a theorem.",
    },
    Field {
        name: "conclusions",
        meaning: "exactly what is asserted (for `open_question`: the exact question, stated as a proposition whose truth is unknown).",
    },
    Field {
        name: "boundaries",
        meaning: "zero/empty/endpoint/equality cases and whether included.",
    },
    Field {
        name: "nonvacuity",
        meaning: "why the hypotheses are satisfiable, citing the source (an explicit instance), so the target is not vacuously true.",
    },
    Field {
        name: "why_useful",
        meaning: "what the result gives, from the source.",
    },
    Field {
        name: PREREQUISITES,
        meaning: "earlier results in the paper or literature the proof uses.",
    },
];

const fn names<const N: usize>(fields: &[Field; N]) -> [&'static str; N] {
    let mut out = [""; N];
    let mut i = 0;
    while i < N {
        out[i] = fields[i].name;
        i += 1;
    }
    out
}

/// The template field names, in published order.
pub const FIELD_NAMES: [&str; 9] = names(&FIELDS);

pub const READING_FIELDS: [Field; 5] = [
    Field {
        name: "title",
        meaning: "a short, descriptive plain-language name. Spell out mathematical operations in words. Put formulas in the statement.",
    },
    Field {
        name: "statement",
        meaning: "the precise statement in plain mathematical language, with every definition a reader needs, exactly matching the Lean target and the audited fields (no weaker/stronger paraphrase). LaTeX `$...$` allowed.",
    },
    Field {
        name: "motivation",
        meaning: "why the question is natural/useful, from the paper.",
    },
    Field {
        name: "credit",
        meaning: "who proved it (the paper's authors) and whose prior question, conjecture or results it answers or uses, exactly as the paper states. For an open question: who posed it. Never invent names, years or claims.",
    },
    Field {
        name: "contribution",
        meaning: "what the proof does, in 2-5 sentences (for an open question: what is known and what remains open).",
    },
];

/// Titles are used by plain-text links and leaderboard entries on Lean4Human.
pub(crate) fn formula_title(title: &str) -> bool {
    let mut characters = title.char_indices().peekable();
    let mut named_power = false;
    let mut preceding_subscript = false;
    while let Some((index, c)) = characters.next() {
        let next = characters.peek().map(|(_, ch)| *ch);
        let superscript =
            matches!(c, '¹' | '²' | '³' | '\u{2070}'..='\u{2071}' | '\u{2074}'..='\u{207f}');
        let subscript =
            matches!(c, 'ᵢ' | 'ᵣ' | 'ᵤ' | 'ᵥ' | '\u{2080}'..='\u{208e}' | '\u{2090}'..='\u{209c}');
        if superscript {
            let prefix = &title[..index];
            let symbol = prefix.trim_end_matches(|ch: char| ch.is_ascii_alphabetic() || ch == 'µ');
            let base = &prefix[symbol.len()..];
            if !base.is_empty() {
                named_power = matches!(
                    base,
                    "L" | "C"
                        | "H"
                        | "W"
                        | "m"
                        | "cm"
                        | "mm"
                        | "km"
                        | "dm"
                        | "nm"
                        | "µm"
                        | "s"
                        | "ms"
                        | "kg"
                        | "g"
                        | "mol"
                );
            }
        } else {
            named_power = false;
        }
        let formula = match c {
            '$' => !next.is_some_and(|ch| ch.is_ascii_digit()),
            '\\' => next.is_some_and(|ch| ch.is_ascii_alphabetic() || "()[]".contains(ch)),
            '_' | '^' => next.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '{'),
            '(' if preceding_subscript => title[index + 1..]
                .split_once(')')
                .is_some_and(|(argument, _)| argument.contains(['+', '-', '−', '*', '/'])),
            _ => "=<>×÷∫∑∏√∞≤≥≠≈≡∀∃₊₋₌".contains(c) || (superscript && !named_power),
        };
        if formula {
            return true;
        }
        preceding_subscript = subscript;
    }
    false
}

/// The reading field names, in order.
pub const READING_NAMES: [&str; 5] = names(&READING_FIELDS);

pub const PRIORITIES: [&str; 3] = ["start_here", "next", "deep"];

/// Aspects an auditor may name for an issue.
pub const AUDIT_ASPECTS: [&str; 10] = [
    "definitions",
    "domains",
    "quantifiers",
    "assumptions",
    "conclusion",
    "boundaries",
    "nonvacuity",
    "role",
    "fields",
    "source",
];

/// Target kind and published status of a role; `None` for an unknown role.
pub fn kind_status(role: &str) -> Option<(&'static str, &'static str)> {
    if role == OPEN_ROLE {
        Some(("open-question", "open"))
    } else if ROLES.contains(&role) {
        Some(("written-result", "awaiting_formalization"))
    } else {
        None
    }
}

fn alternatives(items: &[&str]) -> String {
    items.join(" | ")
}

/// Output format of `out/candidates.json`, with the field rules.
pub fn render_candidates() -> String {
    let fields = FIELD_NAMES
        .iter()
        .map(|f| format!("\"{f}\": \"...\""))
        .collect::<Vec<_>>()
        .join(", ");
    let rules = FIELDS
        .iter()
        .map(|f| format!("- `{}`: {}", f.name, f.meaning))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"```json
{{
  "schema": "{CANDIDATES_SCHEMA}",
  "work": "<work id from paper.json>",
  "story": "2-5 sentences: the concrete question, the answer, why it matters",
  "candidates": [
    {{
      "id": "c1",
      "title": "short descriptive title",
      "role": "{roles}",
      "source_form": "for open_question only: open-question | conjecture",
      "claims": ["s1"],
      "source": [{{"member": "input/manuscript/<file>", "quote": "exact substring"}}],
      "fields": {{{fields}}},
      "credit": "who proved it (paper authors) and which prior results it builds on, as the source says",
      "existing": [{{"target": "<id>", "relation": "distinct | same_or_subsumed | uncertain", "argument": "..."}}],
      "lean_file": "out/lean/c1.lean",
      "lean_notes": "how each definition/hypothesis/conclusion is encoded; every deliberate deviation from the source and why it is equivalent"
    }}
  ],
  "excluded": [{{"claims": ["s5"], "title": "...", "reason": "..."}}]
}}
```

Field rules (plain mathematical prose; LaTeX `$...$` allowed; each at most {ADVISED_FIELD} chars; every field is required and non-empty):
{rules}"#,
        roles = alternatives(&ROLES),
    )
}

/// Output format of `out/audit.json`.
pub fn render_audit() -> String {
    format!(
        r#"```json
{{
  "schema": "{AUDIT_SCHEMA}",
  "work": "<work id>",
  "candidates": [
    {{"id": "c1", "verdict": "matches | gap",
     "issues": [{{"aspect": "{aspects}",
                 "severity": "blocking | minor", "detail": "concrete, with the exact Lean fragment and source text"}}],
     "argument": "at least two sentences on why the Lean statement is or is not faithful"}}
  ],
  "exclusions": [{{"claims": ["s5"], "verdict": "ok | gap", "detail": "..."}}],
  "omissions": [{{"severity": "blocking | minor", "detail": "result or open question missing, with source anchor"}}]
}}
```"#,
        aspects = AUDIT_ASPECTS.join("|"),
    )
}

/// Output format of `out/reading.json`, with the reading field rules.
pub fn render_reading() -> String {
    let lang = READING_NAMES
        .iter()
        .map(|f| format!("\"{f}\": \"...\""))
        .collect::<Vec<_>>()
        .join(", ");
    let rules = READING_FIELDS
        .iter()
        .map(|f| format!("- `{}`: {}", f.name, f.meaning))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"```json
{{
  "schema": "{READING_SCHEMA}",
  "entries": {{
    "c1": {{
      "reading": {{
        "en": {{{lang}}},
        "zh": {{{lang}}}
      }},
      "priority": "{priorities}",
      "reason": {{"en": "...", "zh": "..."}},
      "dependencies": ["c2"]
    }}
  }}
}}
```

Reading fields (each at most {MAX_FIELD} characters, the title at most {MAX_TITLE}; every one is required in both languages):
{rules}"#,
        priorities = alternatives(&PRIORITIES),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_field_tables() {
        assert_eq!(FIELD_NAMES.len(), FIELDS.len());
        assert_eq!(FIELD_NAMES.last(), Some(&PREREQUISITES));
        assert_eq!(READING_NAMES[0], "title");
    }

    #[test]
    fn roles_map_to_kind_and_status() {
        assert_eq!(
            kind_status("open_question"),
            Some(("open-question", "open"))
        );
        assert_eq!(
            kind_status("key_lemma"),
            Some(("written-result", "awaiting_formalization"))
        );
        assert_eq!(kind_status("definition"), None);
        assert!(ROLES.iter().all(|r| kind_status(r).is_some()));
    }
}
