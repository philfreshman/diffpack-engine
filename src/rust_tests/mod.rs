mod lexer;
mod module_files;
mod regions;

use crate::file_content;
use crate::patch::{build_patch, Patch};
use crate::types::{DiffFileEntry, DiffStatus, FileMapEntry, FileType};
use module_files::TestModules;
use regions::{LineRange, RustSource};
use std::collections::{HashMap, HashSet};

pub(super) const RUST_EXTENSION: &str = ".rs";
const TEST_MARKERS: [&str; 3] = ["test", "bench", "quickcheck"];
const PATCH_HEADER_LINES: usize = 2;
const REMOVED_PREFIX: &str = "- ";
const ADDED_PREFIX: &str = "+ ";
const PREFIX_LENGTH: usize = 2;
const INNER_ATTRIBUTE: &str = "#![";

struct TestLines(Vec<LineRange>);

impl TestLines {
    fn of(modules: &mut TestModules, path: &str) -> Self {
        if !path.ends_with(RUST_EXTENSION) {
            return TestLines::none();
        }
        let Some(content) = file_content(modules.files(), path) else {
            return TestLines::none();
        };

        if modules.is_test_file(path) {
            return TestLines::everything();
        }
        if !mentions_tests(content) {
            return TestLines::none();
        }
        TestLines(RustSource::parse(content).test_regions())
    }

    fn none() -> Self {
        TestLines(Vec::new())
    }

    fn everything() -> Self {
        TestLines(vec![LineRange {
            start: 0,
            end: usize::MAX,
        }])
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn contains(&self, line: usize) -> bool {
        self.0.iter().any(|range| range.contains(line))
    }
}

pub(super) fn mentions_tests(content: &str) -> bool {
    TEST_MARKERS.iter().any(|marker| content.contains(marker))
}

struct ChangedRow {
    index: u32,
    is_test: bool,
    is_blank: bool,
}

fn changed_rows(patch: &Patch, from_tests: &TestLines, to_tests: &TestLines) -> Vec<ChangedRow> {
    if !patch.is_diff {
        return Vec::new();
    }

    let mut rows = Vec::new();
    let mut old_line = 0;
    let mut new_line = 0;

    for (index, line) in patch.data.split('\n').skip(PATCH_HEADER_LINES).enumerate() {
        let is_test = if line.starts_with(REMOVED_PREFIX) {
            old_line += 1;
            from_tests.contains(old_line - 1)
        } else if line.starts_with(ADDED_PREFIX) {
            new_line += 1;
            to_tests.contains(new_line - 1)
        } else {
            old_line += 1;
            new_line += 1;
            continue;
        };
        rows.push(ChangedRow {
            index: index as u32,
            is_test,
            is_blank: line
                .get(PREFIX_LENGTH..)
                .unwrap_or_default()
                .trim()
                .is_empty(),
        });
    }

    absorb_blank_rows_into_tests(&mut rows);
    rows
}

fn absorb_blank_rows_into_tests(rows: &mut [ChangedRow]) {
    for run in rows.chunk_by_mut(|row, next| next.index == row.index + 1) {
        if run.iter().any(|row| row.is_test) {
            for row in run.iter_mut().filter(|row| row.is_blank) {
                row.is_test = true;
            }
        }
    }
}

pub(crate) struct ComparisonTests<'a> {
    from: TestModules<'a>,
    to: TestModules<'a>,
}

impl<'a> ComparisonTests<'a> {
    pub fn new(
        from_files: &'a HashMap<String, FileMapEntry>,
        to_files: &'a HashMap<String, FileMapEntry>,
    ) -> Self {
        ComparisonTests {
            from: TestModules::new(from_files),
            to: TestModules::new(to_files),
        }
    }

    fn test_lines(&mut self, from_path: &str, to_path: &str) -> (TestLines, TestLines) {
        (
            TestLines::of(&mut self.from, from_path),
            TestLines::of(&mut self.to, to_path),
        )
    }

    pub fn changed_test_rows(&mut self, from_path: &str, to_path: &str, patch: &Patch) -> Vec<u32> {
        let (from_tests, to_tests) = self.test_lines(from_path, to_path);
        if from_tests.is_empty() && to_tests.is_empty() {
            return Vec::new();
        }

        changed_rows(patch, &from_tests, &to_tests)
            .into_iter()
            .filter(|row| row.is_test)
            .map(|row| row.index)
            .collect()
    }

    pub fn is_whole_test_file(&mut self, path: &str) -> bool {
        if !path.ends_with(RUST_EXTENSION) {
            return false;
        }
        if self.to.is_test_file(path) {
            return true;
        }
        file_content(self.to.files(), path).is_some_and(|content| {
            content.contains(INNER_ATTRIBUTE)
                && mentions_tests(content)
                && RustSource::parse(content).is_test_only()
        })
    }

    pub fn is_test_only(
        &mut self,
        from_path: &str,
        to_path: &str,
        ignore_whitespace: bool,
    ) -> bool {
        let (from_tests, to_tests) = self.test_lines(from_path, to_path);
        if from_tests.is_empty() && to_tests.is_empty() {
            return false;
        }

        let patch = build_patch(
            to_path,
            file_content(self.from.files(), from_path),
            file_content(self.to.files(), to_path),
            ignore_whitespace,
        );
        let rows = changed_rows(&patch, &from_tests, &to_tests);
        if rows.is_empty() {
            return self.is_whole_test_file(to_path);
        }
        rows.iter().any(|row| row.is_test) && rows.iter().all(|row| row.is_test || row.is_blank)
    }
}

fn is_test_code(
    node: &DiffFileEntry,
    tests: &mut ComparisonTests,
    ignore_whitespace: bool,
) -> bool {
    if node.status == DiffStatus::Unchanged {
        return tests.is_whole_test_file(&node.path);
    }
    let from_path = node.old_path.as_deref().unwrap_or(&node.path);
    tests.is_test_only(from_path, &node.path, ignore_whitespace)
}

pub(crate) fn test_only_paths(
    tree: &DiffFileEntry,
    from_files: &HashMap<String, FileMapEntry>,
    to_files: &HashMap<String, FileMapEntry>,
    ignore_whitespace: bool,
) -> HashSet<String> {
    let mut tests = ComparisonTests::new(from_files, to_files);
    let mut paths = HashSet::new();
    collect_test_only(tree, &mut tests, ignore_whitespace, &mut paths);
    paths
}

fn collect_test_only(
    node: &DiffFileEntry,
    tests: &mut ComparisonTests,
    ignore_whitespace: bool,
    paths: &mut HashSet<String>,
) {
    match node.file_type {
        FileType::Directory => {
            for child in node.children.iter().flatten() {
                collect_test_only(child, tests, ignore_whitespace, paths);
            }
        }
        FileType::File => {
            if is_test_code(node, tests, ignore_whitespace) {
                paths.insert(node.path.clone());
            }
        }
    }
}

#[cfg(test)]
mod test_package {
    use crate::types::{FileMapEntry, FileType};
    use std::collections::HashMap;

    pub fn package(files: &[(&str, &str)]) -> HashMap<String, FileMapEntry> {
        files
            .iter()
            .map(|(path, content)| {
                (
                    path.to_string(),
                    FileMapEntry {
                        file_type: FileType::File,
                        content: content.to_string(),
                    },
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::test_package::package;
    use super::*;
    use crate::patch::build_patch;

    const RUST: &str = "src/lib.rs";

    fn rows_between_at(
        path: &str,
        from: &[&str],
        to: &[&str],
        ignore_whitespace: bool,
    ) -> Vec<u32> {
        let (from, to) = (from.join("\n"), to.join("\n"));
        let from_files = package(&[(path, &from)]);
        let to_files = package(&[(path, &to)]);
        let patch = build_patch(path, Some(&from), Some(&to), ignore_whitespace);
        ComparisonTests::new(&from_files, &to_files).changed_test_rows(path, path, &patch)
    }

    fn rows_between(from: &[&str], to: &[&str]) -> Vec<u32> {
        rows_between_at(RUST, from, to, false)
    }

    #[test]
    fn marks_a_test_removed_from_the_old_version() {
        let rows = rows_between(
            &["fn product() {}", "#[test]", "fn gone() {", "}"],
            &["fn product() {}", "fn new_product() {}"],
        );
        assert_eq!(rows, [1, 2, 3]);
    }

    #[test]
    fn marks_a_test_added_to_the_new_version() {
        let rows = rows_between(
            &["fn old_product() {}", "fn product() {}"],
            &["#[test]", "fn arrived() {", "}", "fn product() {}"],
        );
        assert_eq!(rows, [1, 2, 3]);
    }

    #[test]
    fn leaves_out_unchanged_lines_and_product_code() {
        let rows = rows_between(
            &[
                "fn product() -> u32 { 1 }",
                "#[cfg(test)]",
                "mod tests {",
                "    const EXPECTED: u32 = 1;",
                "}",
            ],
            &[
                "fn product() -> u32 { 2 }",
                "#[cfg(test)]",
                "mod tests {",
                "    const EXPECTED: u32 = 2;",
                "}",
            ],
        );
        assert_eq!(rows, [4, 5]);
    }

    #[test]
    fn judges_each_version_on_its_own() {
        let rows = rows_between(
            &["#[cfg(test)]", "mod extra {", "    fn old() {}", "}"],
            &[
                "#[cfg(feature = \"extra\")]",
                "mod extra {",
                "    fn new() {}",
                "}",
            ],
        );
        assert_eq!(rows, [0, 3]);
    }

    #[test]
    fn keeps_counting_rows_through_a_reformat_when_whitespace_is_ignored() {
        let rows = rows_between_at(
            RUST,
            &["fn product() {}", "#[test]", "fn  checks() {", "}"],
            &[
                "fn product() {}",
                "#[test]",
                "fn checks() {",
                "    assert!(true);",
                "}",
            ],
            true,
        );
        assert_eq!(rows, [3]);
    }

    #[test]
    fn looks_only_at_rust_files() {
        let rows = rows_between_at(
            "src/lib.py",
            &["x = 1"],
            &["#[test]", "fn arrived() {", "}"],
            false,
        );
        assert_eq!(rows, Vec::<u32>::new());
    }

    #[test]
    fn an_unchanged_file_has_no_changed_rows() {
        let source = ["#[test]", "fn same() {", "}"];
        assert_eq!(rows_between(&source, &source), Vec::<u32>::new());
    }

    #[test]
    fn every_changed_line_of_a_test_module_file_is_a_test_line() {
        let lib = "pub fn product() {}\n#[cfg(test)]\nmod tests;\n";
        let from_files = package(&[("src/lib.rs", lib), ("src/tests.rs", "fn helper() {}\n")]);
        let to_files = package(&[
            ("src/lib.rs", lib),
            ("src/tests.rs", "fn helper() {}\nfn more() {}\n"),
        ]);
        let patch = build_patch(
            "src/tests.rs",
            Some("fn helper() {}\n"),
            Some("fn helper() {}\nfn more() {}\n"),
            false,
        );

        let rows = ComparisonTests::new(&from_files, &to_files).changed_test_rows(
            "src/tests.rs",
            "src/tests.rs",
            &patch,
        );

        assert_eq!(rows, [1]);
    }

    #[test]
    fn a_module_that_became_a_test_module_marks_only_its_added_lines() {
        let from_files = package(&[
            ("src/lib.rs", "mod extra;\n"),
            ("src/extra.rs", "fn old() {}\n"),
        ]);
        let to_files = package(&[
            ("src/lib.rs", "#[cfg(test)]\nmod extra;\n"),
            ("src/extra.rs", "fn new() {}\n"),
        ]);
        let patch = build_patch(
            "src/extra.rs",
            Some("fn old() {}\n"),
            Some("fn new() {}\n"),
            false,
        );

        let rows = ComparisonTests::new(&from_files, &to_files).changed_test_rows(
            "src/extra.rs",
            "src/extra.rs",
            &patch,
        );

        assert_eq!(rows, [1]);
    }

    #[test]
    fn an_added_test_file_is_test_from_its_first_line() {
        let to = "#![cfg(test)]\nfn helper() {}";
        let from_files = package(&[]);
        let to_files = package(&[(RUST, to)]);
        let patch = build_patch(RUST, None, Some(to), false);

        let rows =
            ComparisonTests::new(&from_files, &to_files).changed_test_rows(RUST, RUST, &patch);

        assert_eq!(rows, [0, 1]);
    }

    fn test_only_between(from: &[(&str, &str)], to: &[(&str, &str)]) -> Vec<String> {
        let (from, to) = (package(from), package(to));
        let tree = crate::core::build_diff_tree(&from, &to, 0.75, false);
        let mut paths: Vec<String> = test_only_paths(&tree, &from, &to, false)
            .into_iter()
            .collect();
        paths.sort();
        paths
    }

    const LIB_WITH_TESTS: &str =
        "pub fn answer() -> u32 { 42 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
    const LIB_WITH_MORE_TESTS: &str = "pub fn answer() -> u32 { 42 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n\n    #[test]\n    fn two() {}\n}\n";

    #[test]
    fn a_file_whose_changes_are_all_test_code_is_test_only() {
        assert_eq!(
            test_only_between(&[(RUST, LIB_WITH_TESTS)], &[(RUST, LIB_WITH_MORE_TESTS)]),
            [RUST]
        );
    }

    #[test]
    fn a_product_change_beside_the_tests_makes_it_not_test_only() {
        let to = LIB_WITH_MORE_TESTS.replace("42", "43");
        assert_eq!(
            test_only_between(&[(RUST, LIB_WITH_TESTS)], &[(RUST, &to)]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_blank_line_does_not_count_against_test_only() {
        let from = "#[test]\nfn one() {}\n";
        let to = "#[test]\nfn one() {}\n\n#[test]\nfn two() {}\n";
        assert_eq!(test_only_between(&[(RUST, from)], &[(RUST, to)]), [RUST]);
    }

    #[test]
    fn an_integration_test_file_is_test_only_whether_changed_or_not() {
        let manifest = ("Cargo.toml", "[package]\n");
        assert_eq!(
            test_only_between(
                &[
                    manifest,
                    ("tests/api.rs", "fn a() {}\n"),
                    ("tests/same.rs", "fn s() {}\n")
                ],
                &[
                    manifest,
                    ("tests/api.rs", "fn b() {}\n"),
                    ("tests/same.rs", "fn s() {}\n"),
                    ("benches/new.rs", "fn n() {}\n"),
                ],
            ),
            ["benches/new.rs", "tests/api.rs", "tests/same.rs"]
        );
    }

    #[test]
    fn an_unchanged_file_is_test_only_when_all_of_it_is_test_code() {
        let only_tests = "#![cfg(test)]\nfn helper() {}\n";
        let product = "pub fn product() {}\n#[test]\nfn checks() {}\n";
        let files = [("src/helpers.rs", only_tests), ("src/product.rs", product)];
        assert_eq!(test_only_between(&files, &files), ["src/helpers.rs"]);
    }

    #[test]
    fn only_rust_files_are_judged() {
        let manifest = ("Cargo.toml", "[package]\n");
        assert_eq!(
            test_only_between(&[manifest], &[manifest, ("tests/run.py", "#[test]\n")]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_blank_line_beside_new_test_code_is_test_code_too() {
        let rows = rows_between(
            &["pub fn a() {}", ""],
            &[
                "pub fn a() {}",
                "",
                "#[cfg(test)]",
                "mod tests {",
                "    #[test]",
                "    fn t() {}",
                "}",
                "",
            ],
        );
        assert_eq!(rows, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_blank_line_beside_product_code_stays_product_code() {
        let rows = rows_between(
            &["pub fn a() {}", "#[test]", "fn t() {}"],
            &["pub fn a() {}", "", "pub fn b() {}", "#[test]", "fn t() {}"],
        );
        assert_eq!(rows, Vec::<u32>::new());
    }

    #[test]
    fn a_test_file_renamed_without_a_change_stays_test_only() {
        let manifest = ("Cargo.toml", "[package]\n");
        let body = "fn helper() {}\n";
        assert_eq!(
            test_only_between(
                &[manifest, ("tests/old.rs", body)],
                &[manifest, ("tests/new.rs", body)],
            ),
            ["tests/new.rs"]
        );
    }
}
