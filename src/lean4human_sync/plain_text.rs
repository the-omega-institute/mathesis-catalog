//! Lean4Human's plain-text rule for publication display fields, applied
//! before any publication request is sent.
//!
//! Since Lean4Human `691938b8` (2026-12-10) the receiver answers a publication
//! with HTTP 400 `formula_in_plain_text` when any text field other than the
//! statement, the assumptions, the Lean statement or a reference URL contains
//! a formula. The scan below is the receiver's executable grammar, copied
//! without its verification annotations from
//! `the-omega-institute/lean4human` `api/src/repository_policy.rs` at
//! `bc021a79cde0d584f7189105ebb4c04ba881e8a0`. Keep it identical to that file:
//! a local difference either sends a request the receiver refuses or holds one
//! it would accept. `formula_field` follows the receiver's `display_tree`.
use serde_json::Value;

/// The JSON pointer of the first display field of a publication document that
/// the receiver refuses as a formula in plain text.
pub(super) fn formula_field(document: &Value) -> Option<String> {
    let mut segments = Vec::new();
    walk(document, &mut segments)
}

pub(super) fn contains_formula(text: &str) -> bool {
    contains_display_formula(&text.chars().collect::<Vec<_>>())
}

fn walk<'a>(value: &'a Value, segments: &mut Vec<&'a str>) -> Option<String> {
    match value {
        Value::String(text) => {
            let (field, parent) = segments.split_last()?;
            let document = parent.is_empty();
            let translation = matches!(parent, ["translations", "en" | "zh"]);
            let reference =
                matches!(parent, ["references", index] if index.parse::<usize>().is_ok());
            let non_prose = ((document || translation)
                && matches!(*field, "statement" | "assumptions"))
                || (document && *field == "leanStatement")
                || (reference && *field == "url");
            (!non_prose && contains_formula(text)).then(|| {
                segments
                    .iter()
                    .map(|segment| format!("/{}", segment.replace('~', "~0").replace('/', "~1")))
                    .collect()
            })
        }
        Value::Object(fields) => fields.iter().find_map(|(name, child)| {
            segments.push(name);
            let found = walk(child, segments);
            segments.pop();
            found
        }),
        Value::Array(items) => {
            let indexes: Vec<String> = (0..items.len()).map(|index| index.to_string()).collect();
            items.iter().zip(&indexes).find_map(|(child, index)| {
                let mut item = segments.iter().map(|s| s.to_string()).collect::<Vec<_>>();
                item.push(index.clone());
                let mut borrowed: Vec<&str> = item.iter().map(String::as_str).collect();
                walk(child, &mut borrowed)
            })
        }
        _ => None,
    }
}

// The return expressions specify character classes and local grammar used by
// the quantified scan below. Their inputs are Unicode scalar values.
fn decimal(c: char) -> bool {
    matches!(c as u32, 48..=57)
}

fn variable(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | 'Α'..='Ω' | 'α'..='ω' | 'µ')
}

fn superscript(c: char) -> bool {
    matches!(c, '¹' | '²' | '³' | '⁰' | 'ⁱ' | '⁴'..='⁹' | 'ⁿ')
}

fn named_power_base(a: char, b: char, c: char, d: char) -> bool {
    (!variable(c) && matches!(d, 'L' | 'C' | 'H' | 'W' | 'm' | 's' | 'g'))
        || (!variable(b)
            && matches!(
                (c, d),
                ('c' | 'm' | 'k' | 'd' | 'n' | 'µ', 'm') | ('m', 's') | ('k', 'g')
            ))
        || (!variable(a) && matches!((b, c, d), ('m', 'o', 'l')))
}

fn explicit_marker(c: char, next: char, previous: char, before: char) -> bool {
    matches!(c, '\\' | '<' | '>' | '±' | '×' | '÷' | '¼' | '½' | '¾' | '⅐'..='⅟' | 'ℂ' | 'ℕ' | 'ℍ' | 'ℙ'..='ℝ' | 'ℤ' | 'ℵ'..='ℸ' | '⁺'..='⁾' | '₊'..='₎'
        | '⁄' | '⁡'..='⁤' | '←'..='⇿' | '∀'..='⋿' | '⟀'..='⟿' | '⤀'..='⫿'
        | '𝐀'..='𝟿' | '＝' | '＜' | '＞' | '＋' | '＾')
        || (c == '$'
            && !decimal(next)
            && !(previous == '\0'
                && matches!(next, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')))
        || ((c == '^'
            || (c == '_'
                && (next == '{' || (!variable(before) && variable(previous)) || previous == '}')))
            && (variable(next) || decimal(next) || next == '{'))
}

fn arithmetic_sign(c: char) -> bool {
    matches!(c, '+' | '*' | '/' | '-' | '·' | '=')
}

fn arithmetic_operands(
    c: char,
    spaced: bool,
    before: char,
    left: char,
    right: char,
    after: char,
) -> bool {
    let left_var =
        variable(left) && !matches!(before, 'A'..='Z' | 'a'..='z' | 'À'..='ʯ' | 'Α'..='ω');
    let right_var =
        variable(right) && !matches!(after, 'A'..='Z' | 'a'..='z' | 'À'..='ʯ' | 'Α'..='ω');
    let left_operand = left_var
        || matches!(left, '₀'..='₉' | 'ₐ'..='ₜ')
        || superscript(left)
        || decimal(left)
        || left == ')';
    let right_operand = right_var || decimal(right) || right == '(';
    // Book and page ranges, numeric dates and DOI segments use '-' and '/'.
    if c == '=' {
        // A printed reserved-character list, e.g. "& = #", has no operands.
        left == '\0'
            || right == '\0'
            || variable(left)
            || variable(right)
            || decimal(left)
            || decimal(right)
            || (left as u32) >= 128
            || (right as u32) >= 128
            || matches!(left, ')' | ']' | '}')
            || matches!(right, '(' | '[' | '{')
    } else {
        left_operand
            && right_operand
            && !(c == '/'
                && !spaced
                && matches!(left as u32, 65..=90)
                && matches!(right as u32, 65..=90))
            && (matches!(c, '+' | '*' | '·')
                || (c == '/' && spaced)
                || (left_var && !decimal(before))
                || (right_var && !decimal(after))
                || left == ')'
                || right == '(')
    }
}

fn before(text: &[char], i: usize, offset: usize) -> char {
    if i >= offset && i - offset < text.len() {
        text[i - offset]
    } else {
        '\0'
    }
}

fn after(text: &[char], i: usize, offset: usize) -> char {
    if i < text.len() && offset < text.len() - i {
        text[i + offset]
    } else {
        '\0'
    }
}

fn formula_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | '\u{00a0}' | '\u{2009}' | '\u{202f}' | '\u{3000}'
    )
}

fn formula_at(text: &[char], i: usize) -> bool {
    let c = text[i];
    let next = after(text, i, 1);
    if explicit_marker(c, next, before(text, i, 1), before(text, i, 2)) {
        return true;
    }
    let previous = before(text, i, 1);
    if superscript(c) {
        return !superscript(previous)
            && !named_power_base(
                before(text, i, 4),
                before(text, i, 3),
                before(text, i, 2),
                previous,
            );
    }
    if !arithmetic_sign(c) {
        return c == '('
            && variable(previous)
            && !variable(before(text, i, 2))
            && (variable(next) || decimal(next))
            && after(text, i, 2) == ')';
    }
    let mut left = i;
    while left > 0 && formula_space(text[left - 1]) {
        left -= 1;
    }
    let mut right = i + 1;
    while right < text.len() && formula_space(text[right]) {
        right += 1;
    }
    arithmetic_operands(
        c,
        left < i || right > i + 1,
        before(text, left, 2),
        before(text, left, 1),
        after(text, right, 0),
        after(text, right, 1),
    )
}

fn citation_char(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | ':' | '/' | '?' | '#' | '.' | '~'
        | '-' | '_' | '%' | '=' | '&' | '+' | '@' | '(' | ')')
}

fn web_scheme_end(a: char, b: char, c: char, d: char, e: char, colon: char, slash: char) -> bool {
    colon == ':'
        && slash == '/'
        && (matches!((b, c, d, e), ('h', 't', 't', 'p'))
            || matches!((a, b, c, d, e), ('h', 't', 't', 'p', 's')))
}

fn starts_citation_suffix(text: &[char], i: usize) -> bool {
    if text[i] != '/' || !matches!(after(text,i,1), 'a'..='z' | 'A'..='Z' | '0'..='9') {
        return false;
    }
    if web_scheme_end(
        before(text, i, 7),
        before(text, i, 6),
        before(text, i, 5),
        before(text, i, 4),
        before(text, i, 3),
        before(text, i, 2),
        before(text, i, 1),
    ) {
        return true;
    }
    // DOI registrants consist of 4 to 9 digits, e.g. 10.1007/...
    let mut count = 0;
    while count < 9 && count < i && decimal(text[i - count - 1]) {
        count += 1;
    }
    let stem = count >= 4
        && before(text, i - count, 3) == '1'
        && before(text, i - count, 2) == '0'
        && before(text, i - count, 1) == '.';
    stem
}

/// Plain display prose forbids any position matching the documented formula
/// grammar. Unquoted natural-language mathematical statements are ordinary prose.
fn contains_display_formula(text: &[char]) -> bool {
    let mut i = 0;
    let mut citation = false;
    while i < text.len() {
        citation = citation_char(text[i]) && (citation || starts_citation_suffix(text, i));
        if !citation && formula_at(text, i) {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Verdicts produced by the receiver's own function at the pinned revision.
    #[test]
    fn the_scan_gives_the_receiver_verdict_on_recorded_boundary_cases() {
        for text in [
            "The norm of T_m",
            "An estimate for ∑",
            "We prove that $n$ is prime",
            "x^2 is positive",
            "the bound n+1 is sharp",
            "a - b",
            "f(x) vanishes",
            "see https://doi.org/10.5281/zenodo.23903313 for x=1",
            "证明 $x$ 为素数",
            "k = 2",
            "k=2",
            "2 + 2",
            "the case n ≥ 3",
            "a/b",
            "O(n) time",
            "A → B",
            "ℝ-valued functions",
            r"\frac{1}{2}",
            "a_1 + a_2",
            "the 5 × 5 grid",
            "ⁿ",
            "m·s",
        ] {
            assert!(contains_formula(text), "{text}");
        }
        for text in [
            "A closed form for the totient period",
            "costs $5 per unit",
            "L² spaces on the circle",
            "area in cm² and volume in m³",
            "well-known result",
            "state-of-the-art method",
            "Theorem 3.2 of the paper",
            "section (a) of the proof",
            "see https://example.org/a_b/c+d?e=f",
            "10.1007/s00220-020-03839-5",
            "Ma and Zhang.",
            "原文证明了该等式",
            "$数学 是一个科目名",
            "3-dimensional manifolds",
            "α-stable laws",
            "p-adic numbers",
            "and/or",
            "H¹ cohomology",
            "x₁ and x₂",
            "snake_case name",
            "file_name",
            "C*-algebras",
            "rank-2 tensors",
        ] {
            assert!(!contains_formula(text), "{text}");
        }
    }

    #[test]
    fn only_statement_assumptions_lean_and_reference_urls_may_carry_formulas() {
        let document = json!({
            "title":"A plain title", "statement":"$x^2 = 1$", "assumptions":"x_1 > 0",
            "leanStatement":"theorem t : 1 + 1 = 2 := by rfl", "source":"The cited manuscript.",
            "translations":{"zh":{"title":"平实题名","statement":"$x^2 = 1$","source":"引文所列原稿。"}},
            "references":[{"citation":"A. Author. A paper (v1).","url":"https://example.org/a_b?c=d+e","locator":"Theorem 2"}],
            "tags":[{"category":"form","key":"proved-in-source","en":"Proved in the original source","zh":"原文已证"}],
            "targetRegistration":{"kind":"written-result","authors":["A. Author"],
                "locator":{"section":"Theorem 2"},"priorCredit":"Original source authors: A. Author.",
                "value":{"en":"It settles the question.","zh":"它回答了该问题。"}}
        });
        assert_eq!(formula_field(&document), None);
        for (pointer, formula) in [
            ("/title", "The norm of T_m"),
            ("/source", "version with k = 2"),
            ("/translations/zh/title", "$x$ 的闭式"),
            ("/references/0/citation", "A. Author. On x^2 (v1)."),
            ("/references/0/locator", "Theorem 2, case n+1"),
            ("/tags/0/en", "k = 2"),
            (
                "/targetRegistration/priorCredit",
                "Proved for $n = 3$ by A. Author.",
            ),
            (
                "/targetRegistration/value/en",
                "It shows that f(x) vanishes.",
            ),
            ("/targetRegistration/value/zh", "它证明 $f$ 恒为零。"),
            ("/targetRegistration/authors/0", "A_1 Author"),
            ("/targetRegistration/locator/section", "Theorem 2, case n+1"),
            // A statement outside the document and its translations is prose.
            ("/targetRegistration/statement", "$x$"),
        ] {
            let mut changed = document.clone();
            *changed.pointer_mut(pointer).unwrap_or(&mut Value::Null) = json!(formula);
            if changed.pointer(pointer).is_none() {
                changed["targetRegistration"]["statement"] = json!(formula);
            }
            assert_eq!(
                formula_field(&changed).as_deref(),
                Some(pointer),
                "{pointer}"
            );
        }
    }
}
