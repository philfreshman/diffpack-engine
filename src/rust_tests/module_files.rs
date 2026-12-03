use super::regions::RustSource;
use super::{mentions_tests, RUST_EXTENSION};
use crate::file_content;
use crate::types::FileMapEntry;
use std::collections::{HashMap, HashSet};

const MODULE_FILE_SUFFIX: &str = "/mod";
const MODULE_KEYWORD: &str = "mod";
const CARGO_MANIFEST: &str = "Cargo.toml";
const CARGO_TEST_DIRECTORIES: [&str; 2] = ["tests", "benches"];
const CRATE_ROOTS: [&str; 2] = ["lib", "main"];
const DIRECTORY_DECLARERS: [&str; 3] = ["mod", "lib", "main"];

struct ModuleFile<'a> {
    parent: &'a str,
    name: &'a str,
}

fn module_file(path: &str) -> Option<ModuleFile<'_>> {
    let module_path = path.strip_suffix(RUST_EXTENSION)?;
    let module_path = module_path
        .strip_suffix(MODULE_FILE_SUFFIX)
        .unwrap_or(module_path);
    let (parent, name) = module_path.rsplit_once('/').unwrap_or(("", module_path));

    if CRATE_ROOTS.contains(&name) {
        return None;
    }
    Some(ModuleFile { parent, name })
}

fn declaring_files(parent: &str) -> Vec<String> {
    let directory = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent}/")
    };
    let inside = DIRECTORY_DECLARERS
        .iter()
        .map(|declarer| format!("{directory}{declarer}{RUST_EXTENSION}"));
    let beside = (!parent.is_empty()).then(|| format!("{parent}{RUST_EXTENSION}"));

    inside.chain(beside).collect()
}

fn is_cargo_test_target(files: &HashMap<String, FileMapEntry>, path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    let directories = &segments[..segments.len().saturating_sub(1)];
    let is_crate_root =
        |depth: usize| file_content(files, &manifest_in(&directories[..depth])).is_some();

    (0..directories.len()).any(|depth| {
        CARGO_TEST_DIRECTORIES.contains(&directories[depth])
            && is_crate_root(depth)
            && !is_crate_root(depth + 1)
    })
}

fn manifest_in(directory: &[&str]) -> String {
    if directory.is_empty() {
        CARGO_MANIFEST.to_owned()
    } else {
        format!("{}/{CARGO_MANIFEST}", directory.join("/"))
    }
}

#[derive(Default)]
struct DeclaredModules {
    all: HashSet<String>,
    in_test_code: HashSet<String>,
}

impl DeclaredModules {
    fn of(content: &str) -> Self {
        if !content.contains(MODULE_KEYWORD) {
            return DeclaredModules::default();
        }

        let source = RustSource::parse(content);
        let regions = if mentions_tests(content) {
            source.test_regions()
        } else {
            Vec::new()
        };
        let mut declared = DeclaredModules::default();
        for declaration in source.module_declarations() {
            if regions
                .iter()
                .any(|region| region.contains(declaration.line))
            {
                declared.in_test_code.insert(declaration.name.to_owned());
            }
            declared.all.insert(declaration.name.to_owned());
        }
        declared
    }
}

pub(super) struct TestModules<'a> {
    files: &'a HashMap<String, FileMapEntry>,
    declarers: HashMap<String, DeclaredModules>,
    verdicts: HashMap<String, bool>,
}

impl<'a> TestModules<'a> {
    pub fn new(files: &'a HashMap<String, FileMapEntry>) -> Self {
        TestModules {
            files,
            declarers: HashMap::new(),
            verdicts: HashMap::new(),
        }
    }

    pub fn files(&self) -> &'a HashMap<String, FileMapEntry> {
        self.files
    }

    pub fn is_test_file(&mut self, path: &str) -> bool {
        if let Some(&known) = self.verdicts.get(path) {
            return known;
        }
        let verdict = is_cargo_test_target(self.files, path) || self.is_declared_as_test(path);
        self.verdicts.insert(path.to_owned(), verdict);
        verdict
    }

    fn is_declared_as_test(&mut self, path: &str) -> bool {
        let Some(module) = module_file(path) else {
            return false;
        };

        declaring_files(module.parent)
            .iter()
            .filter(|declarer| declarer.as_str() != path)
            .any(|declarer| self.declares_as_test(declarer, module.name))
    }

    fn declares_as_test(&mut self, declarer: &str, name: &str) -> bool {
        let declared = self.declared_modules(declarer);
        let (is_declared, in_test_code) = (
            declared.all.contains(name),
            declared.in_test_code.contains(name),
        );

        in_test_code || (is_declared && self.is_test_file(declarer))
    }

    fn declared_modules(&mut self, declarer: &str) -> &DeclaredModules {
        let files = self.files;
        self.declarers
            .entry(declarer.to_owned())
            .or_insert_with(|| {
                file_content(files, declarer)
                    .map(DeclaredModules::of)
                    .unwrap_or_default()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_package::package;
    use super::*;

    const TEST_MODULE: &str = "pub fn product() {}\n#[cfg(test)]\nmod tests;\n";

    #[test]
    fn a_module_declared_under_cfg_test_is_a_test_file() {
        let files = package(&[("src/lib.rs", TEST_MODULE), ("src/tests.rs", "")]);
        assert!(TestModules::new(&files).is_test_file("src/tests.rs"));
    }

    #[test]
    fn a_test_module_may_live_in_its_own_directory() {
        let files = package(&[("src/lib.rs", TEST_MODULE), ("src/tests/mod.rs", "")]);
        assert!(TestModules::new(&files).is_test_file("src/tests/mod.rs"));
    }

    #[test]
    fn a_module_file_beside_its_parent_is_declared_by_the_parent() {
        let files = package(&[
            ("src/lib.rs", "mod foo;\n"),
            ("src/foo.rs", "#[cfg(test)]\nmod tests;\n"),
            ("src/foo/tests.rs", ""),
        ]);
        assert!(TestModules::new(&files).is_test_file("src/foo/tests.rs"));
        assert!(!TestModules::new(&files).is_test_file("src/foo.rs"));
    }

    #[test]
    fn a_module_inside_a_test_module_is_a_test_file_too() {
        let files = package(&[
            ("src/lib.rs", TEST_MODULE),
            ("src/tests/mod.rs", "mod helpers;\n"),
            ("src/tests/helpers.rs", ""),
        ]);
        assert!(TestModules::new(&files).is_test_file("src/tests/helpers.rs"));
    }

    #[test]
    fn a_module_declared_inside_a_test_only_file_is_a_test_file() {
        let files = package(&[
            ("src/lib.rs", "mod support;\n"),
            ("src/support/mod.rs", "#![cfg(test)]\nmod fixtures;\n"),
            ("src/support/fixtures.rs", ""),
        ]);
        assert!(TestModules::new(&files).is_test_file("src/support/fixtures.rs"));
    }

    #[test]
    fn a_plain_module_is_not_a_test_file() {
        let files = package(&[
            ("src/lib.rs", "mod util;\n#[cfg(test)]\nmod tests;\n"),
            ("src/util.rs", ""),
        ]);
        assert!(!TestModules::new(&files).is_test_file("src/util.rs"));
    }

    #[test]
    fn a_module_no_file_declares_is_not_a_test_file() {
        let files = package(&[("src/lib.rs", "fn product() {}\n"), ("src/orphan.rs", "")]);
        assert!(!TestModules::new(&files).is_test_file("src/orphan.rs"));
    }

    #[test]
    fn a_binary_root_declares_the_modules_in_its_directory() {
        let files = package(&[("src/main.rs", TEST_MODULE), ("src/tests.rs", "")]);
        assert!(TestModules::new(&files).is_test_file("src/tests.rs"));
    }

    #[test]
    fn a_crate_root_is_never_a_test_module() {
        let files = package(&[
            ("src/lib.rs", "#[cfg(test)]\nmod main;\n"),
            ("src/main.rs", "#[cfg(test)]\nmod lib;\n"),
        ]);
        assert!(!TestModules::new(&files).is_test_file("src/lib.rs"));
        assert!(!TestModules::new(&files).is_test_file("src/main.rs"));
    }

    #[test]
    fn a_module_at_the_archive_root_is_declared_by_a_root_file() {
        let files = package(&[("lib.rs", TEST_MODULE), ("tests.rs", "")]);
        assert!(TestModules::new(&files).is_test_file("tests.rs"));
    }

    #[test]
    fn a_file_in_a_cargo_test_or_bench_directory_is_a_test_file() {
        let files = package(&[
            ("Cargo.toml", ""),
            ("tests/api.rs", ""),
            ("tests/common/mod.rs", ""),
            ("benches/speed.rs", ""),
            ("crates/inner/Cargo.toml", ""),
            ("crates/inner/tests/inner.rs", ""),
        ]);
        let mut modules = TestModules::new(&files);
        for path in [
            "tests/api.rs",
            "tests/common/mod.rs",
            "benches/speed.rs",
            "crates/inner/tests/inner.rs",
        ] {
            assert!(modules.is_test_file(path), "{path}");
        }
    }

    #[test]
    fn a_tests_directory_without_a_manifest_beside_it_is_not_a_cargo_target() {
        let files = package(&[("Cargo.toml", ""), ("src/tests/helpers.rs", "")]);
        assert!(!TestModules::new(&files).is_test_file("src/tests/helpers.rs"));
    }

    #[test]
    fn a_workspace_member_named_tests_is_its_own_crate_not_a_test_target() {
        let files = package(&[
            ("Cargo.toml", ""),
            ("tests/Cargo.toml", ""),
            ("tests/src/lib.rs", ""),
            ("tests/tests/run.rs", ""),
        ]);
        let mut modules = TestModules::new(&files);
        assert!(!modules.is_test_file("tests/src/lib.rs"));
        assert!(modules.is_test_file("tests/tests/run.rs"));
    }

    #[test]
    fn a_fixture_crate_inside_a_test_directory_is_test_code() {
        let files = package(&[
            ("Cargo.toml", ""),
            ("tests/fixtures/demo/Cargo.toml", ""),
            ("tests/fixtures/demo/src/lib.rs", ""),
        ]);
        assert!(TestModules::new(&files).is_test_file("tests/fixtures/demo/src/lib.rs"));
    }

    #[test]
    fn a_file_named_tests_is_not_a_cargo_target() {
        let files = package(&[("Cargo.toml", ""), ("tests", "")]);
        assert!(!TestModules::new(&files).is_test_file("tests"));
    }

    #[test]
    fn one_index_answers_many_files_of_a_comparison() {
        let files = package(&[
            ("src/lib.rs", "mod util;\n#[cfg(test)]\nmod tests;\n"),
            ("src/util.rs", ""),
            ("src/tests.rs", ""),
        ]);
        let mut modules = TestModules::new(&files);
        assert!(modules.is_test_file("src/tests.rs"));
        assert!(!modules.is_test_file("src/util.rs"));
        assert!(modules.is_test_file("src/tests.rs"));
    }

    #[test]
    fn only_a_rust_file_is_a_module() {
        let files = package(&[("src/lib.rs", TEST_MODULE)]);
        assert!(!TestModules::new(&files).is_test_file("src/tests.txt"));
    }
}
