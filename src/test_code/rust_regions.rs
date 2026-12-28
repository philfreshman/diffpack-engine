use super::rust_lexer::{tokenize, Token, TokenKind, RAW_IDENTIFIER_MARK};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LineRange {
    pub start: usize,
    pub end: usize,
}

impl LineRange {
    pub fn contains(&self, line: usize) -> bool {
        (self.start..=self.end).contains(&line)
    }
}

pub(super) const TEST_ATTRIBUTE_NAMES: [&str; 7] = [
    "test",
    "bench",
    "rstest",
    "test_case",
    "quickcheck",
    "proptest",
    "wasm_bindgen_test",
];

const CONFIG_ATTRIBUTE: &str = "cfg";
const CONDITIONAL_ATTRIBUTE: &str = "cfg_attr";
const TEST_PREDICATE: &str = "test";
const EVERY_PREDICATE: &str = "all";

const ITEMS_WITH_BODY: [&str; 9] = [
    "fn",
    "mod",
    "impl",
    "struct",
    "enum",
    "union",
    "trait",
    "extern",
    "macro_rules",
];
const ITEMS_ENDING_IN_SEMICOLON: [&str; 5] = ["use", "let", "const", "static", "type"];
const ITEM_QUALIFIERS: [&str; 5] = ["unsafe", "async", "default", "auto", "extern"];
const VISIBILITY: &str = "pub";
const MODULE_KEYWORD: &str = "mod";
const MAX_ATTRIBUTE_NESTING: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    WithBody,
    Statement,
    Element,
}

pub(super) struct RustSource<'a> {
    tokens: Vec<Token<'a>>,
    last_line: usize,
}

impl<'a> RustSource<'a> {
    pub fn parse(source: &'a str) -> Self {
        RustSource {
            tokens: tokenize(source),
            last_line: source.matches('\n').count(),
        }
    }

    pub fn is_test_only(&self) -> bool {
        opens_with_test_only_attribute(&self.tokens, 0)
    }

    pub fn test_regions(&self) -> Vec<LineRange> {
        if self.is_test_only() {
            return vec![LineRange {
                start: 0,
                end: self.last_line,
            }];
        }
        item_regions(&self.tokens)
    }

    pub fn module_declarations(&self) -> Vec<ModuleDeclaration<'a>> {
        let mut declarations = Vec::new();
        let mut depth = 0usize;

        for (index, token) in self.tokens.iter().enumerate() {
            match token.text {
                "{" => depth += 1,
                "}" => depth = depth.saturating_sub(1),
                _ if depth == 0 => declarations.extend(declaration_at(&self.tokens, index)),
                _ => {}
            }
        }

        declarations
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ModuleDeclaration<'a> {
    pub name: &'a str,
    pub line: usize,
}

fn declaration_at<'a>(tokens: &[Token<'a>], index: usize) -> Option<ModuleDeclaration<'a>> {
    let keyword = tokens.get(index)?;
    let declared = tokens.get(index + 1)?;
    let is_declaration = keyword.text == MODULE_KEYWORD
        && declared.kind == TokenKind::Word
        && text_at(tokens, index + 2) == ";";

    is_declaration.then(|| ModuleDeclaration {
        name: declared.text.trim_start_matches(RAW_IDENTIFIER_MARK),
        line: keyword.line,
    })
}

fn text_at<'a>(tokens: &[Token<'a>], index: usize) -> &'a str {
    tokens.get(index).map_or("", |token| token.text)
}

fn kind_at(tokens: &[Token], index: usize) -> Option<TokenKind> {
    tokens.get(index).map(|token| token.kind)
}

fn line_of(tokens: &[Token], index: usize) -> usize {
    tokens.get(index).map_or(0, |token| token.line)
}

fn closer_of(opener: &str) -> Option<&'static str> {
    match opener {
        "(" => Some(")"),
        "[" => Some("]"),
        "{" => Some("}"),
        _ => None,
    }
}

fn is_opener(text: &str) -> bool {
    closer_of(text).is_some()
}

fn is_closer(text: &str) -> bool {
    matches!(text, ")" | "]" | "}")
}

fn last_index(tokens: &[Token]) -> usize {
    tokens.len().saturating_sub(1)
}

fn opens_with_test_only_attribute(tokens: &[Token], from: usize) -> bool {
    let mut attribute = attribute_at(tokens, from);

    while let Some(found) = attribute.filter(|found| found.inner) {
        if found.is_test_only {
            return true;
        }
        attribute = attribute_at(tokens, found.next);
    }

    false
}

#[derive(Debug, Clone, Copy)]
struct AttributeRun {
    start: usize,
    is_test: bool,
}

fn item_regions(tokens: &[Token]) -> Vec<LineRange> {
    let mut regions = Vec::new();
    let mut run: Option<AttributeRun> = None;
    let mut index = 0;

    while let Some(token) = tokens.get(index) {
        let attribute = attribute_at(tokens, index);
        let next = attribute.map_or(index + 1, |found| found.next);

        if token.kind == TokenKind::Doc || attribute.is_some_and(|found| !found.inner) {
            let is_test = attribute.is_some_and(|found| found.is_test_only);
            run = Some(extend_run(run, token.first_line(), is_test));
            index = next;
            continue;
        }

        if let Some(test_run) = run.filter(|run| run.is_test) {
            regions.push(LineRange {
                start: test_run.start,
                end: item_end_line(tokens, index),
            });
        }
        if is_test_only_block(tokens, index) {
            regions.push(block_region(tokens, index));
        }
        run = None;
        index = next;
    }

    regions
}

fn extend_run(run: Option<AttributeRun>, line: usize, is_test: bool) -> AttributeRun {
    AttributeRun {
        start: run.map_or(line, |run| run.start),
        is_test: run.is_some_and(|run| run.is_test) || is_test,
    }
}

fn is_test_only_block(tokens: &[Token], index: usize) -> bool {
    text_at(tokens, index) == "{" && opens_with_test_only_attribute(tokens, index + 1)
}

fn block_region(tokens: &[Token], open: usize) -> LineRange {
    LineRange {
        start: line_of(tokens, open),
        end: line_of(tokens, matching_close(tokens, open)),
    }
}

#[derive(Debug, Clone, Copy)]
struct Attribute {
    inner: bool,
    is_test_only: bool,
    next: usize,
}

fn attribute_at(tokens: &[Token], index: usize) -> Option<Attribute> {
    if text_at(tokens, index) != "#" {
        return None;
    }

    let inner = text_at(tokens, index + 1) == "!";
    let open = if inner { index + 2 } else { index + 1 };
    if text_at(tokens, open) != "[" {
        return None;
    }

    let close = matching_close(tokens, open);
    let body = tokens.get(open + 1..close).unwrap_or_default();

    Some(Attribute {
        inner,
        is_test_only: is_test_only(body, 0),
        next: close + 1,
    })
}

fn is_test_only(body: &[Token], nesting: usize) -> bool {
    if nesting > MAX_ATTRIBUTE_NESTING {
        return false;
    }
    let (path, next) = attribute_path(body);
    let Some(name) = path.last() else {
        return false;
    };

    if path.len() == 1 && *name == CONFIG_ATTRIBUTE {
        return argument_starts(body, next)
            .into_iter()
            .any(|start| predicate_requires_test(body, start, nesting + 1));
    }
    if path.len() == 1 && *name == CONDITIONAL_ATTRIBUTE {
        return conditional_attribute_is_test(body, next, nesting + 1);
    }

    TEST_ATTRIBUTE_NAMES.contains(name)
}

fn attribute_path<'a>(body: &[Token<'a>]) -> (Vec<&'a str>, usize) {
    let mut path = Vec::new();
    let mut index = if is_path_separator(body, 0) { 2 } else { 0 };

    while kind_at(body, index) == Some(TokenKind::Word) {
        path.push(text_at(body, index));
        if !is_path_separator(body, index + 1) {
            return (path, index + 1);
        }
        index += 3;
    }

    (path, index)
}

fn is_path_separator(tokens: &[Token], index: usize) -> bool {
    text_at(tokens, index) == ":" && text_at(tokens, index + 1) == ":"
}

fn conditional_attribute_is_test(body: &[Token], open: usize, nesting: usize) -> bool {
    let close = matching_close(body, open);

    argument_starts(body, open)
        .into_iter()
        .skip(1)
        .any(|start| {
            let end = argument_end(body, start, close);
            is_test_only(body.get(start..end).unwrap_or_default(), nesting)
        })
}

fn predicate_requires_test(tokens: &[Token], name: usize, nesting: usize) -> bool {
    if nesting > MAX_ATTRIBUTE_NESTING || kind_at(tokens, name) != Some(TokenKind::Word) {
        return false;
    }
    let predicate = text_at(tokens, name);
    let next = text_at(tokens, name + 1);

    if next == "(" {
        return predicate == EVERY_PREDICATE
            && argument_starts(tokens, name + 1)
                .into_iter()
                .any(|start| predicate_requires_test(tokens, start, nesting + 1));
    }

    predicate == TEST_PREDICATE && next != "="
}

fn argument_starts(tokens: &[Token], open: usize) -> Vec<usize> {
    if text_at(tokens, open) != "(" {
        return Vec::new();
    }

    let close = matching_close(tokens, open);
    let mut starts = Vec::new();
    let mut index = open + 1;

    while index < close {
        starts.push(index);
        index = argument_end(tokens, index, close) + 1;
    }

    starts
}

fn argument_end(tokens: &[Token], index: usize, close: usize) -> usize {
    let mut at = index;

    while at < close && text_at(tokens, at) != "," {
        at = if is_opener(text_at(tokens, at)) {
            matching_close(tokens, at) + 1
        } else {
            at + 1
        };
    }

    at
}

fn matching_close(tokens: &[Token], open: usize) -> usize {
    let opener = text_at(tokens, open);
    let closer = closer_of(opener);
    let mut depth = 0isize;

    for (index, token) in tokens.iter().enumerate().skip(open) {
        let text = token.text;
        if text == opener {
            depth += 1;
        } else if Some(text) == closer {
            depth -= 1;
            if depth == 0 {
                return index;
            }
        }
    }

    last_index(tokens).max(open)
}

fn item_kind(tokens: &[Token], start: usize) -> ItemKind {
    let mut kind = ItemKind::Element;
    let mut index = after_visibility(tokens, start);

    loop {
        if !is_item_head_word(tokens, index) || is_field_name(tokens, index) {
            return kind;
        }

        let text = text_at(tokens, index);
        if ITEMS_WITH_BODY.contains(&text) {
            return ItemKind::WithBody;
        }
        if ITEMS_ENDING_IN_SEMICOLON.contains(&text) {
            kind = ItemKind::Statement;
        } else if !ITEM_QUALIFIERS.contains(&text)
            && kind_at(tokens, index) == Some(TokenKind::Word)
        {
            return kind;
        }
        index += 1;
    }
}

fn after_visibility(tokens: &[Token], start: usize) -> usize {
    if text_at(tokens, start) != VISIBILITY {
        return start;
    }

    if text_at(tokens, start + 1) == "(" {
        matching_close(tokens, start + 1) + 1
    } else {
        start + 1
    }
}

fn is_item_head_word(tokens: &[Token], index: usize) -> bool {
    matches!(
        kind_at(tokens, index),
        Some(TokenKind::Word | TokenKind::Literal)
    )
}

fn is_field_name(tokens: &[Token], index: usize) -> bool {
    text_at(tokens, index + 1) == ":" && text_at(tokens, index + 2) != ":"
}

fn item_end_line(tokens: &[Token], start: usize) -> usize {
    let kind = item_kind(tokens, start);
    let mut depth = 0usize;

    for (index, token) in tokens.iter().enumerate().skip(start) {
        let text = token.text;

        if depth == 0 && index > start && is_attribute_start(tokens, index) {
            return line_of(tokens, index - 1);
        }
        if depth == 0 && is_item_end(kind, text) {
            return line_of(tokens, item_end_index(tokens, index, kind));
        }
        if is_opener(text) {
            depth += 1;
        } else if is_closer(text) && depth == 0 {
            return line_of(tokens, index.saturating_sub(1).max(start));
        } else if is_closer(text) {
            depth -= 1;
            if depth == 0 && closes_element(kind, text) {
                return token.line;
            }
        }
    }

    line_of(tokens, last_index(tokens))
}

fn is_item_end(kind: ItemKind, text: &str) -> bool {
    matches!(
        (kind, text),
        (_, ";") | (ItemKind::WithBody, "{") | (ItemKind::Element, ",")
    )
}

fn is_attribute_start(tokens: &[Token], index: usize) -> bool {
    let open = if text_at(tokens, index + 1) == "!" {
        index + 2
    } else {
        index + 1
    };
    text_at(tokens, index) == "#" && text_at(tokens, open) == "["
}

fn item_end_index(tokens: &[Token], index: usize, kind: ItemKind) -> usize {
    if kind == ItemKind::WithBody && text_at(tokens, index) == "{" {
        matching_close(tokens, index)
    } else {
        index
    }
}

fn closes_element(kind: ItemKind, text: &str) -> bool {
    kind == ItemKind::Element && text == "}"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regions_of(lines: &[&str]) -> Vec<(usize, usize)> {
        RustSource::parse(&lines.join("\n"))
            .test_regions()
            .into_iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    #[test]
    fn finds_a_test_function_from_its_attribute_to_its_closing_brace() {
        let source = [
            "fn product() {}",
            "#[test]",
            "fn checks() {",
            "    assert!(true);",
            "}",
            "fn more_product() {}",
        ];
        assert_eq!(regions_of(&source), [(1, 4)]);
    }

    #[test]
    fn treats_every_test_attribute_as_one() {
        for attribute in [
            "#[test]",
            "#[tokio::test]",
            "#[tokio::test(flavor = \"multi_thread\", worker_threads = 2)]",
            "#[async_std::test]",
            "#[sqlx::test]",
            "#[test_log::test]",
            "#[bench]",
            "#[rstest]",
            "#[test_case(1, 2 ; \"one and two\")]",
            "#[quickcheck]",
            "#[wasm_bindgen_test]",
            "#[::tokio::test]",
            "#[cfg_attr(not(target_arch = \"wasm32\"), test)]",
            "#[cfg_attr(target_arch = \"wasm32\", wasm_bindgen_test)]",
        ] {
            let source = [attribute, "async fn checks() {", "}"];
            assert_eq!(regions_of(&source), [(0, 2)], "{attribute}");
        }
    }

    #[test]
    fn starts_at_the_doc_comments_and_attributes_stacked_above_the_function() {
        let source = [
            "/// Panics on purpose.",
            "#[test]",
            "#[should_panic(expected = \"boom\")]",
            "fn panics() {",
            "    panic!(\"boom\");",
            "}",
        ];
        assert_eq!(regions_of(&source), [(0, 5)]);
    }

    #[test]
    fn leaves_an_ordinary_function_out() {
        let source = [
            "/// Not a test.",
            "#[inline]",
            "fn testing() {}",
            "#[derive(Debug)]",
            "struct Test;",
        ];
        assert_eq!(regions_of(&source), []);
    }

    #[test]
    fn does_not_stop_at_a_semicolon_inside_an_array_type() {
        let source = ["#[test]", "fn bytes() -> [u8; 4] {", "    [0; 4]", "}"];
        assert_eq!(regions_of(&source), [(0, 3)]);
    }

    #[test]
    fn finds_the_tests_inside_a_proptest_block() {
        let source = [
            "proptest! {",
            "    #[test]",
            "    fn holds(x in 0..10u32) {",
            "        prop_assert!(x < 10);",
            "    }",
            "}",
        ];
        assert_eq!(regions_of(&source), [(1, 4)]);
    }

    #[test]
    fn takes_in_the_whole_test_module_helpers_included() {
        let source = [
            "pub fn product() {}",
            "",
            "#[cfg(test)]",
            "mod tests {",
            "    use super::*;",
            "",
            "    fn helper() -> u32 {",
            "        if true { 1 } else { 2 }",
            "    }",
            "",
            "    #[test]",
            "    fn works() {",
            "        assert_eq!(helper(), 1);",
            "    }",
            "}",
            "",
            "pub fn more_product() {}",
        ];
        assert_eq!(regions_of(&source), [(2, 14), (10, 13)]);
    }

    #[test]
    fn ends_an_item_without_a_body_at_its_semicolon() {
        let source = [
            "#[cfg(test)]",
            "use std::collections::HashMap;",
            "#[cfg(test)]",
            "mod tests;",
            "fn product() {}",
        ];
        assert_eq!(regions_of(&source), [(0, 1), (2, 3)]);
    }

    #[test]
    fn counts_only_a_cfg_that_requires_test() {
        for (attribute, counts) in [
            ("#[cfg(all(test, unix))]", true),
            ("#[cfg(all(unix, all(test, feature = \"slow\")))]", true),
            ("#[cfg(not(test))]", false),
            ("#[cfg(any(test, feature = \"testing\"))]", false),
            ("#[cfg(feature = \"test\")]", false),
            ("#[cfg(unix)]", false),
            ("#[cfg_attr(test, derive(Debug))]", false),
            ("#[cfg_attr(test, allow(dead_code), derive(Debug))]", false),
        ] {
            let source = [attribute, "mod module {", "}"];
            let expected: &[(usize, usize)] = if counts { &[(0, 2)] } else { &[] };
            assert_eq!(regions_of(&source), expected, "{attribute}");
        }
    }

    #[test]
    fn an_inner_cfg_test_makes_the_whole_file_a_test() {
        let source = ["#![cfg(test)]", "", "fn helper() {}", "fn other() {}"];
        assert_eq!(regions_of(&source), [(0, 3)]);
        assert!(RustSource::parse(&source.join("\n")).is_test_only());
    }

    #[test]
    fn an_inner_cfg_test_after_other_inner_attributes_still_counts() {
        let source = ["#![allow(dead_code)]", "#![cfg(test)]", "fn helper() {}"];
        assert_eq!(regions_of(&source), [(0, 2)]);
    }

    #[test]
    fn an_inner_cfg_test_inside_a_module_marks_only_that_module() {
        let source = [
            "fn product() {}",
            "mod tests {",
            "    #![cfg(test)]",
            "    fn helper() {}",
            "}",
            "fn more_product() {}",
        ];
        assert_eq!(regions_of(&source), [(1, 4)]);
        assert!(!RustSource::parse(&source.join("\n")).is_test_only());
    }

    #[test]
    fn other_inner_attributes_do_not_start_a_test() {
        assert_eq!(regions_of(&["#![allow(dead_code)]", "fn product() {}"]), []);
    }

    type PartCase = (
        &'static str,
        &'static [&'static str],
        &'static [(usize, usize)],
    );

    #[test]
    fn ends_the_region_with_the_part_of_the_item_it_marks() {
        let cases: [PartCase; 9] = [
            (
                "a struct field",
                &[
                    "struct S {",
                    "    #[cfg(test)]",
                    "    mock: bool,",
                    "    real: u32,",
                    "}",
                ],
                &[(1, 2)],
            ),
            (
                "a pub(crate) struct field",
                &[
                    "struct S {",
                    "    #[cfg(test)]",
                    "    pub(crate) mock: bool,",
                    "    real: u32,",
                    "}",
                ],
                &[(1, 2)],
            ),
            (
                "an enum variant",
                &[
                    "enum E {",
                    "    #[cfg(test)]",
                    "    Mock,",
                    "    Real { x: u32 },",
                    "}",
                ],
                &[(1, 2)],
            ),
            (
                "a struct-like enum variant",
                &[
                    "enum E {",
                    "    #[cfg(test)]",
                    "    Mock {",
                    "        calls: u32,",
                    "    },",
                    "    Real,",
                    "}",
                ],
                &[(1, 4)],
            ),
            (
                "a match arm",
                &[
                    "match x {",
                    "    #[cfg(test)]",
                    "    0 => 1,",
                    "    _ => {",
                    "        product()",
                    "    }",
                    "}",
                ],
                &[(1, 2)],
            ),
            (
                "a match arm with a block",
                &[
                    "match x {",
                    "    #[cfg(test)]",
                    "    0 => {",
                    "        mocked()",
                    "    }",
                    "    _ => product(),",
                    "}",
                ],
                &[(1, 4)],
            ),
            (
                "a parameter",
                &[
                    "fn product(#[cfg(test)] a: u32, b: u32) {",
                    "    body();",
                    "}",
                ],
                &[(0, 0)],
            ),
            (
                "the last parameter",
                &[
                    "fn product(",
                    "    #[cfg(test)] a: u32",
                    ") {",
                    "    body();",
                    "}",
                ],
                &[(1, 1)],
            ),
            (
                "a statement",
                &[
                    "fn product() {",
                    "    #[cfg(test)]",
                    "    let x = if a {",
                    "        1",
                    "    } else {",
                    "        2",
                    "    };",
                    "    body();",
                    "}",
                ],
                &[(1, 6)],
            ),
        ];

        for (part, source, expected) in cases {
            assert_eq!(regions_of(source), expected, "{part}");
        }
    }

    #[test]
    fn reads_a_brace_inside_parentheses_as_part_of_a_constant() {
        let source = [
            "#[cfg(test)]",
            "const X: Foo = make(Bar { a: 1 },",
            "    2);",
            "fn product() {}",
        ];
        assert_eq!(regions_of(&source), [(0, 2)]);
    }

    #[test]
    fn takes_in_a_const_fn_up_to_its_closing_brace() {
        let source = [
            "#[cfg(test)]",
            "const fn fixture() -> u32 {",
            "    1",
            "}",
            "fn product() {}",
        ];
        assert_eq!(regions_of(&source), [(0, 3)]);
    }

    #[test]
    fn ends_a_field_holding_a_function_pointer_or_named_union_at_its_comma() {
        for field in [
            "    hook: fn(u32) -> u32,",
            "    hook: Option<fn()>,",
            "    union: u32,",
        ] {
            let source = [
                "struct S {",
                "    #[cfg(test)]",
                field,
                "    real: u32,",
                "}",
            ];
            assert_eq!(regions_of(&source), [(1, 2)], "{field}");
        }
    }

    #[test]
    fn takes_in_a_function_whatever_its_qualifiers() {
        for head in [
            "extern \"C\" fn hook() {",
            "pub(crate) unsafe fn hook() {",
            "pub async fn hook() {",
        ] {
            let source = ["#[cfg(test)]", head, "    body();", "}", "fn product() {}"];
            assert_eq!(regions_of(&source), [(0, 3)], "{head}");
        }
    }

    #[test]
    fn does_not_read_a_raw_identifier_as_a_keyword() {
        let source = [
            "struct S {",
            "    #[cfg(test)]",
            "    r#type: u8,",
            "    real: u32,",
            "}",
        ];
        assert_eq!(regions_of(&source), [(1, 2)]);
    }

    #[test]
    fn ignores_a_brace_that_is_not_code() {
        for body in [
            "    let s = \"}\";",
            "    let s = \"\\\"}\";",
            "    let s = r#\"}\"#;",
            "    let s = r#\"say \"}\" here\"#;",
            "    let s = b\"}\";",
            "    let c = '}';",
            "    let c = '\\'';",
            "    let c = b'}';",
            "    // }",
            "    /* } /* nested } */ } */",
        ] {
            let source = ["#[test]", "fn checks() {", body, "}", "fn product() {}"];
            assert_eq!(regions_of(&source), [(0, 3)], "{body}");
        }
    }

    #[test]
    fn counts_the_lines_of_a_string_that_spans_several() {
        let source = [
            "#[test]",
            "fn checks() {",
            "    let s = \"first",
            "    } second\";",
            "}",
        ];
        assert_eq!(regions_of(&source), [(0, 4)]);
    }

    #[test]
    fn reads_lifetimes_and_labels_as_names_not_chars() {
        let source = [
            "#[test]",
            "fn checks<'a>(x: &'a str) {",
            "    'outer: loop { break 'outer; }",
            "}",
            "fn product() {}",
        ];
        assert_eq!(regions_of(&source), [(0, 3)]);
    }

    #[test]
    fn reads_a_raw_identifier_as_a_name() {
        assert_eq!(regions_of(&["#[test]", "fn r#match() {", "}"]), [(0, 2)]);
    }

    #[test]
    fn finds_nothing_in_an_empty_file() {
        assert_eq!(regions_of(&[]), []);
    }

    #[test]
    fn survives_unbalanced_source() {
        for source in [
            "#[test",
            "#[cfg(test)] mod x {",
            "#![cfg(",
            "}}} #[test] fn",
        ] {
            RustSource::parse(source).test_regions();
        }
    }

    #[test]
    fn deeply_nested_predicates_are_not_test_and_do_not_overflow_the_stack() {
        const DEPTH: usize = 10_000;
        let predicate = format!("{}test{}", "all(".repeat(DEPTH), ")".repeat(DEPTH));
        let attribute = format!("#[cfg({predicate})]");
        assert_eq!(regions_of(&[&attribute, "mod x {}"]), []);

        let conditional = format!(
            "#[{}test{}]",
            "cfg_attr(unix, ".repeat(DEPTH),
            ")".repeat(DEPTH)
        );
        assert_eq!(regions_of(&[&conditional, "mod x {}"]), []);
    }

    #[test]
    fn a_shallow_nested_predicate_still_counts() {
        let source = ["#[cfg(all(unix, all(windows, all(test))))]", "mod x {", "}"];
        assert_eq!(regions_of(&source), [(0, 2)]);
    }

    #[test]
    fn an_item_that_never_ends_stops_at_the_next_attribute() {
        let source = ["#[cfg(test)]", "x", "#[cfg(test)]", "y", "fn product() {}"];
        assert_eq!(regions_of(&source), [(0, 1), (2, 4)]);
    }

    #[test]
    fn starts_at_a_plain_comment_directly_above_the_test() {
        let source = [
            "fn product() {}",
            "// Regression for #42.",
            "#[test]",
            "fn checks() {",
            "}",
        ];
        assert_eq!(regions_of(&source), [(1, 4)]);
    }

    #[test]
    fn leaves_out_a_comment_separated_from_the_test_by_a_blank_line() {
        let source = ["// Section banner", "", "#[test]", "fn checks() {", "}"];
        assert_eq!(regions_of(&source), [(2, 4)]);
    }

    #[test]
    fn leaves_out_a_comment_above_ordinary_code() {
        let source = ["// Just a note.", "#[inline]", "fn product() {}"];
        assert_eq!(regions_of(&source), []);
    }

    fn declarations_of(source: &str) -> Vec<(&str, usize)> {
        RustSource::parse(source)
            .module_declarations()
            .into_iter()
            .map(|declaration| (declaration.name, declaration.line))
            .collect()
    }

    #[test]
    fn finds_the_top_level_module_declarations_and_their_lines() {
        assert_eq!(
            declarations_of(
                "mod util;\n#[cfg(test)]\nmod tests;\nfn f() { mod inner; }\nmod r#loop;"
            ),
            [("util", 0), ("tests", 2), ("loop", 4)]
        );
    }

    #[test]
    fn an_inline_module_is_not_a_declaration_of_a_file() {
        assert_eq!(declarations_of("mod tests {\n}\n"), []);
    }
}
