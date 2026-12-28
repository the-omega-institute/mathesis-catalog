//! Bounded private operator diagnostics; exact source binding still uses `bind`.
use super::*;

const DETAILS_LIMIT: usize = 16;
const MEMBER_CHAR_LIMIT: usize = 128;

pub(super) fn bind_entries(plan: &Plan, entries: &[Entry]) -> Result<Vec<Vec<BoundClause>>> {
    // Apply the existing inventory limits to the complete packet before any
    // source scan. Even a diagnostic must not inspect an unbounded inventory.
    ensure(
        entries.len() <= ENTRIES_LIMIT,
        "whole-paper proposal identity/inventory differs",
    )?;
    let mut clauses = 0usize;
    for entry in entries {
        clauses = clauses.saturating_add(entry.clauses.len());
        ensure(
            !entry.clauses.is_empty() && clauses <= 1024,
            "missing source clauses or clause bound exceeded",
        )?;
    }

    let mut bindings = Vec::with_capacity(entries.len());
    let mut invalid = 0usize;
    let mut details = Vec::new();
    for (entry_index, entry) in entries.iter().enumerate() {
        let mut bounds = Vec::with_capacity(entry.clauses.len());
        for (clause_index, clause) in entry.clauses.iter().enumerate() {
            match bind(plan, &clause.source) {
                Ok(bound) => bounds.push(bound),
                Err(error) => {
                    invalid += 1;
                    if details.len() < DETAILS_LIMIT {
                        let member: String = clause
                            .source
                            .member
                            .chars()
                            .take(MEMBER_CHAR_LIMIT)
                            .collect();
                        // Only known fixed reasons enter diagnostics. No raw
                        // quote, unbounded identifier or arbitrary error text.
                        let reason = match &error {
                            Error::Invalid(reason)
                                if matches!(
                                    reason.as_str(),
                                    "empty/oversized exact source clause"
                                        | "clause names an undeclared source member"
                                        | "stale or invented exact source clause/occurrence"
                                ) =>
                            {
                                reason.as_str()
                            }
                            _ => "exact source clause binding failed",
                        };
                        details.push(json!({
                            "entry_index":entry_index,
                            "entry_id":id(&entry.id).then_some(&entry.id),
                            "clause_index":clause_index,
                            "clause_id":id(&clause.id).then_some(&clause.id),
                            "member":member,
                            "member_truncated":member.len()<clause.source.member.len(),
                            "occurrence":clause.source.occurrence,
                            "quote_sha256":sha(clause.source.quote.as_bytes()),
                            "reason":reason,
                        }));
                    }
                }
            }
        }
        bindings.push(bounds);
    }
    if invalid > 0 {
        return Err(Error::Invalid(format!(
            "exact source anchor validation failed: {}",
            json!({"schema":"mathesis.source-anchor-diagnostics.v1",
                "invalid":invalid,"shown":details.len(),"omitted":invalid-details.len(),
                "details":details})
        )));
    }
    Ok(bindings)
}

// A navigation hint can point at the wrong mathematical statement. Only
// return offsets, never substitute any bytes or accept a non-exact quote.
fn location(text: &str, quote: &str) -> Option<Value> {
    // A repeated TeX heading may need more context on one side only.
    let edge = |from_start: bool| {
        [24, 32, 48].into_iter().find_map(|n| {
            let part = if from_start {
                quote.get(..quote.char_indices().nth(n)?.0)?
            } else {
                quote.get(quote.char_indices().rev().nth(n - 1)?.0..)?
            };
            let offset = text.find(part)?;
            (text.rfind(part)? == offset).then_some((part, offset))
        })
    };
    let (prefix, start) = edge(true)?;
    let (suffix, last) = edge(false)?;
    let end = last + suffix.len();
    if quote.len() < prefix.len() + suffix.len()
        || last < start + prefix.len()
        || end - start > 2 * quote.len()
        || quote.len() > 2 * (end - start)
    {
        return None;
    }
    let passage = &text[start..end];
    if passage == quote {
        return None; // An incorrect occurrence needs its own review.
    }
    let common = quote
        .bytes()
        .zip(passage.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let whitespace_only = quote
        .chars()
        .filter(|c| !c.is_whitespace())
        .eq(passage.chars().filter(|c| !c.is_whitespace()));
    Some(json!({
        "source_bytes": [start,end],
        "source_line": 1 + text[..start].bytes().filter(|c| *c == b'\n').count(),
        "common_prefix_bytes": common,
        "whitespace_only": whitespace_only
    }))
}

impl Plan {
    /// Called only for a new, evidence-checked local correction. The original
    /// rejection and proposal retain their exact bytes, including every error.
    pub(crate) fn with_anchor_locations(&self) -> Option<Plan> {
        let revision = self.revision.as_ref()?;
        let message = revision.mechanical_rejection.as_ref()?["error"]["message"].as_str()?;
        let diagnostics: Value =
            serde_json::from_str(message.strip_prefix("exact source anchor validation failed: ")?)
                .ok()?;
        if diagnostics["schema"] != "mathesis.source-anchor-diagnostics.v1" {
            return None;
        }
        let original: Decomposition =
            parse(&revision.parent, revision.proposal_original_utf8.as_bytes()).ok()?;
        let locations: Vec<_> = diagnostics["details"]
            .as_array()?
            .iter()
            .take(DETAILS_LIMIT)
            .filter_map(|row| {
                let i = usize::try_from(row["entry_index"].as_u64()?).ok()?;
                let j = usize::try_from(row["clause_index"].as_u64()?).ok()?;
                let anchor = &original.entries.get(i)?.clauses.get(j)?.source;
                let source = self
                    .sources
                    .iter()
                    .find(|s| s.member.path == anchor.member)?;
                let span = location(&source.text, &anchor.quote)?;
                Some(json!({"entry_index":i,"clause_index":j,"nearby":span}))
            })
            .collect();
        if locations.is_empty() {
            return None;
        }
        let mut plan = self.clone();
        let r = plan.revision.as_mut()?;
        r.instructions.push_str("\nCheck these possible locations in the same original member. Entry and clause indices are zero-based, source byte ranges are zero-based and end-exclusive, and lines start at one. Only the two ends matched uniquely. Re-read the complete statement and its context before choosing quotes. Preserve the exact LaTeX, spaces and newlines. Split long quotes into shorter exact clauses when useful and update every citation. Never infer support from a location. Check every candidate's brief.conclusions.support independently. Only an explicitly stated conclusion qualifies. If it is merely derived, preserve the derivation and mark the entry source_incomplete with a concrete gap instead of relabeling it explicit.\n");
        r.instructions
            .push_str(&serde_json::to_string(&locations).ok()?);
        r.instructions_sha256 = sha(r.instructions.as_bytes());
        plan.key = plan_key(&plan);
        Some(plan)
    }
}

#[test]
fn offsets_only_for_unambiguous_changed_passages() {
    let left = "αβγδεζηθικλμνξοπρστυφχψω";
    let right = "the final uniquely identifiable condition";
    let passage = format!("{left} x = y {right}");
    let text = format!("first line\n{passage}\nlast line");
    let quote = passage.replace(" = ", " =\n");
    let span = location(&text, &quote).unwrap();
    assert_eq!(span["source_line"], 2);
    assert_eq!(span["source_bytes"], json!([11, 11 + passage.len()]));
    assert_eq!(span["whitespace_only"], true);
    let changed = passage.replace("x = y", "x ≠ y");
    assert_eq!(location(&text, &changed).unwrap()["whitespace_only"], false);
    for ambiguous in [
        format!("{text}{left}"),
        format!("{text}{right}"),
        format!("{right}{left}"),
    ] {
        assert!(location(&ambiguous, &quote).is_none());
    }
    assert!(location(&text, &passage).is_none());
    assert!(location(&text, "short").is_none());
    let repeated = format!("{left} more context here x = y {right}\n{left} another case");
    let wrong = format!("{left} more context here x < y {right}");
    assert!(location(&repeated, &wrong).is_some());
}
