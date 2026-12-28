use super::line_range::LineRange;
use super::script_lexer::{tokenize, Token, MEMBER_ACCESS, SUBSTITUTION_OPEN};

const VITEST_MARKER: &str = "import.meta.vitest";
const CONDITION_ON_VITEST: [&str; 7] = ["if", "(", "import", ".", "meta", ".", "vitest"];
const PRESENCE_CHECKS: [&[&str]; 4] = [
    &[],
    &["!", "=", "null"],
    &["!", "=", "undefined"],
    &["!", "=", "=", "undefined"],
];
const CONDITION_CLOSE: &str = ")";
const BLOCK_OPEN: &str = "{";
const BLOCK_CLOSE: &str = "}";

pub(super) fn vitest_blocks(source: &str) -> Vec<LineRange> {
    if !source.contains(VITEST_MARKER) {
        return Vec::new();
    }
    tokenize(source).map_or_else(Vec::new, |tokens| block_ranges(&tokens))
}

fn block_ranges(tokens: &[Token]) -> Vec<LineRange> {
    let mut ranges = Vec::new();
    let mut index = 0;

    while index < tokens.len() {
        let Some(open) = block_opener(tokens, index) else {
            index += 1;
            continue;
        };
        let close = matching_close(tokens, open);
        ranges.extend(unshared_lines(tokens, index, close));
        index = close + 1;
    }

    ranges
}

fn block_opener(tokens: &[Token], start: usize) -> Option<usize> {
    let condition = skip_texts(tokens, start, &CONDITION_ON_VITEST)?;
    if token_before(tokens, start).is_some_and(|token| token.text == MEMBER_ACCESS) {
        return None;
    }
    PRESENCE_CHECKS.iter().find_map(|check| {
        let close = skip_texts(tokens, condition, check)?;
        let open = skip_texts(tokens, close, &[CONDITION_CLOSE])?;
        skip_texts(tokens, open, &[BLOCK_OPEN]).map(|_| open)
    })
}

fn skip_texts(tokens: &[Token], start: usize, texts: &[&str]) -> Option<usize> {
    let end = start + texts.len();
    let found = tokens.get(start..end)?.iter().map(|token| token.text);
    found.eq(texts.iter().copied()).then_some(end)
}

fn token_before<'t, 'a>(tokens: &'t [Token<'a>], index: usize) -> Option<&'t Token<'a>> {
    index.checked_sub(1).and_then(|before| tokens.get(before))
}

fn matching_close(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token.text {
            BLOCK_OPEN | SUBSTITUTION_OPEN => depth += 1,
            BLOCK_CLOSE => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return index;
        }
    }
    tokens.len().saturating_sub(1)
}

fn unshared_lines(tokens: &[Token], first: usize, last: usize) -> Option<LineRange> {
    let start = tokens.get(first)?.first_line;
    let end = tokens.get(last)?.last_line;
    let shares_start = token_before(tokens, first).is_some_and(|token| token.last_line == start);
    let shares_end = tokens
        .get(last + 1)
        .is_some_and(|token| token.first_line == end);

    let start = start + usize::from(shares_start);
    let end = end.checked_sub(usize::from(shares_end))?;
    (start <= end).then_some(LineRange { start, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "if (import.meta.vitest) {\n  it('x')\n}\n";
    const NOTHING: [(usize, usize); 0] = [];

    fn blocks(source: &str) -> Vec<(usize, usize)> {
        vitest_blocks(source)
            .into_iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    fn blocks_after(line: &str) -> Vec<(usize, usize)> {
        blocks(&format!("{line}\n{BLOCK}"))
    }

    #[test]
    fn a_block_runs_from_its_if_to_its_closing_brace() {
        assert_eq!(blocks(&format!("a()\n{BLOCK}b()\n")), [(1, 3)]);
    }

    #[test]
    fn every_block_of_a_file_counts_at_any_depth() {
        let source =
            format!("{BLOCK}function f() {{\n  if (import.meta.vitest) {{\n    t()\n  }}\n}}\n");
        assert_eq!(blocks(&source), [(0, 2), (4, 6)]);
    }

    #[test]
    fn a_check_that_vitest_is_present_counts_like_the_bare_condition() {
        for check in ["", " != null", " != undefined", " !== undefined"] {
            let source = format!("if (import.meta.vitest{check}) {{\n  t()\n}}\n");
            assert_eq!(blocks(&source), [(0, 2)], "{source}");
        }
    }

    #[test]
    fn any_other_condition_is_product_code() {
        for condition in [
            "!import.meta.vitest",
            "import.meta.vitest !== null",
            "import.meta.vitest == null",
            "import.meta.vitest === undefined",
            "import.meta.vitest && ready",
            "import.meta.vitest || ready",
            "import.meta.vitest.ready",
            "import.meta.vitestish",
            "(import.meta.vitest)",
        ] {
            let source = format!("if ({condition}) {{\n  p()\n}}\n");
            assert_eq!(blocks(&source), NOTHING, "{source}");
        }
    }

    #[test]
    fn a_condition_without_braces_is_product_code() {
        assert_eq!(blocks("if (import.meta.vitest)\n  run()\np()\n"), NOTHING);
    }

    #[test]
    fn a_call_of_a_method_named_if_is_product_code() {
        assert_eq!(blocks("x.if(import.meta.vitest)\n{\n  p()\n}\n"), NOTHING);
    }

    #[test]
    fn test_calls_outside_a_block_are_product_code() {
        let source = "describe('a', () => {\n  it('b', () => {})\n  test('c', () => {})\n})\n";
        assert_eq!(blocks(source), NOTHING);
        assert_eq!(blocks_after(source.trim_end()), [(4, 6)]);
    }

    #[test]
    fn an_else_branch_is_product_code_and_so_is_the_line_it_starts_on() {
        assert_eq!(
            blocks("if (import.meta.vitest) {\n  t()\n} else {\n  p()\n}\n"),
            [(0, 1)]
        );
    }

    #[test]
    fn an_else_if_line_belongs_to_the_product_code_before_it() {
        assert_eq!(
            blocks("if (a) {\n  p()\n} else if (import.meta.vitest) {\n  t()\n}\n"),
            [(3, 4)]
        );
    }

    #[test]
    fn a_line_shared_with_product_code_is_product_code() {
        for source in [
            "var a=1;if(import.meta.vitest){t()}p()",
            "a();if (import.meta.vitest) { t() }\n",
            "if (import.meta.vitest) { t() } p()\n",
            "if (import.meta.vitest) { t() } `\n${p()}`\n",
            "`${a}\n`;if (import.meta.vitest) { t() }\n",
        ] {
            assert_eq!(blocks(source), NOTHING, "{source}");
        }
    }

    #[test]
    fn a_block_on_a_line_of_its_own_is_marked() {
        assert_eq!(
            blocks("a()\nif (import.meta.vitest) { t() } // done\nb()\n"),
            [(1, 1)]
        );
    }

    #[test]
    fn a_comment_above_a_block_is_not_part_of_it() {
        assert_eq!(blocks_after("// tests"), [(1, 3)]);
    }

    #[test]
    fn windows_line_endings_count_as_one_line_each() {
        let source = format!("const a = 'x\\\ny'\n`\n`\n/*\n*/\n{BLOCK}p()\n");
        assert_eq!(blocks(&source), [(6, 8)]);
        assert_eq!(blocks(&source.replace('\n', "\r\n")), [(6, 8)]);
    }

    #[test]
    fn a_block_written_in_a_string_a_template_or_a_comment_is_product_code() {
        for source in [
            "const s = \"if (import.meta.vitest) {\"\np()\n",
            "const s = `\nif (import.meta.vitest) {\n}`\np()\n",
            "// if (import.meta.vitest) {\np()\n",
            "/*\nif (import.meta.vitest) {\n}\n*/\np()\n",
            "const r = /if (import.meta.vitest) {/\np()\n",
        ] {
            assert_eq!(blocks(source), NOTHING, "{source}");
        }
    }

    #[test]
    fn braces_in_literals_and_comments_do_not_end_a_block() {
        for line in [
            "'}'",
            "\"\\\"}\"",
            "`}`",
            "`\\`}`",
            "// }",
            "/* } */",
            "x.match(/[/}]}/)",
            "x.match(/\\/}/)",
            "f(`${g(`}${1}`)}}`)",
            "f(`${{ a: '}' }}}`)",
        ] {
            let source = format!("if (import.meta.vitest) {{\n  {line}\n  t()\n}}\np()\n");
            assert_eq!(blocks(&source), [(0, 3)], "{line}");
        }
    }

    #[test]
    fn a_slash_after_a_value_divides() {
        for line in [
            "a = b / 2; c = '/'",
            "a = (b + c) / 2; d = '/'",
            "a = b[0] / 2; c = '/'",
            "a = 4 / 2; c = '/'",
            "a = 1. / 2; c = '/'",
            "a = '4' / 2; c = '/'",
            "a = `4` / 2; c = '/'",
            "a++ / 2; c = '/'",
            "a-- / 2; c = '/'",
            "a = b! / 2; c = '/'",
            "a = b()! / 2; c = '/'",
            "a = b.return / 2; c = '/'",
            "a = b.if(c) / 2; d = '/'",
        ] {
            assert_eq!(blocks_after(line), [(1, 3)], "{line}");
        }
    }

    #[test]
    fn a_slash_where_a_value_is_due_starts_a_regular_expression() {
        for line in [
            "/'/.test(a)",
            "a = /'/",
            "a(/'/)",
            "a = [/'/]",
            "a = b + /'/",
            "a = !/'/.test(b)",
            "a = !!/'/.test(b)",
            "a()\n!/'/.test(b)",
            "export default /'/",
            "a = () => { return /'/ }",
            "a = typeof /'/",
            "if (a) /'/.test(b)",
            "while (a(b)) /'/.test(b)",
            "a.replace(/>'/g, b)",
            "a.replace(/'/g, b)",
        ] {
            let first = line.matches('\n').count() + 1;
            assert_eq!(blocks_after(line), [(first, first + 2)], "{line}");
        }
    }

    #[test]
    fn a_hashbang_line_and_a_byte_order_mark_are_skipped() {
        assert_eq!(blocks_after("#!/usr/bin/env node's"), [(1, 3)]);
        assert_eq!(blocks(&format!("\u{feff}{BLOCK}")), [(0, 2)]);
    }

    #[test]
    fn a_file_with_unmatched_brackets_or_an_open_literal_has_no_blocks() {
        for line in [
            "f({",
            "}",
            "f(]",
            "'open",
            "\"open",
            "`open",
            "`${open`",
            "/* open",
            "a = /open",
            "a = /[/]",
        ] {
            assert_eq!(blocks(&format!("{BLOCK}{line}\n")), NOTHING, "{line}");
        }
    }

    #[test]
    fn a_file_where_a_slash_could_mean_either_has_no_blocks() {
        for line in ["a = {} / 2", "if (a) { b() } /c/.test(d)", "a = {}! / 2"] {
            assert_eq!(blocks_after(line), NOTHING, "{line}");
        }
    }

    #[test]
    fn a_file_with_jsx_tags_has_no_blocks() {
        for line in [
            "a = <p>don't</p>",
            "a = <p>if (import.meta.vitest) {'{'}</p>",
            "a = <>b</>",
            "a = <br/>",
            "a = <br />",
            "a = <track default />",
            "a = <a b=\"c\" />",
            "a = <a b={c} />",
            "a = <Select<Option> />",
        ] {
            assert_eq!(blocks_after(line), NOTHING, "{line}");
        }
    }

    #[test]
    fn a_file_with_lone_carriage_returns_has_no_blocks() {
        assert_eq!(blocks_after("a()\rb()"), NOTHING);
    }

    #[test]
    fn a_long_run_of_negations_does_not_overflow_the_stack() {
        let line = format!("a = {}/'/.test(b)", "!".repeat(1_000_000));
        assert_eq!(blocks_after(&line), [(1, 3)]);
    }

    #[test]
    fn characters_beyond_ascii_are_read_whole() {
        assert_eq!(blocks_after("größe = '😀' + ü / 2 // テスト"), [(1, 3)]);
    }
}
