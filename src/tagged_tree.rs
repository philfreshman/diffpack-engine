use crate::types::DiffFileEntry;
use serde::ser::{Serialize, SerializeStruct, Serializer};
use std::collections::HashSet;

const ENTRY_NAME: &str = "DiffFileEntry";
const FIELD_COUNT: usize = 8;

pub(crate) struct TaggedTree<'a> {
    node: &'a DiffFileEntry,
    test_only: &'a HashSet<String>,
}

impl<'a> TaggedTree<'a> {
    pub fn new(node: &'a DiffFileEntry, test_only: &'a HashSet<String>) -> Self {
        TaggedTree { node, test_only }
    }

    fn children(&self) -> Option<Vec<TaggedTree<'a>>> {
        self.node.children.as_ref().map(|children| {
            children
                .iter()
                .map(|child| TaggedTree::new(child, self.test_only))
                .collect()
        })
    }
}

fn serialize_present<S: SerializeStruct, T: Serialize>(
    entry: &mut S,
    name: &'static str,
    value: Option<&T>,
) -> Result<(), S::Error> {
    match value {
        Some(value) => entry.serialize_field(name, value),
        None => entry.skip_field(name),
    }
}

impl Serialize for TaggedTree<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let DiffFileEntry {
            path,
            old_path,
            file_type,
            status,
            added,
            removed,
            children: _,
        } = self.node;
        let mut entry = serializer.serialize_struct(ENTRY_NAME, FIELD_COUNT)?;

        entry.serialize_field("path", path)?;
        serialize_present(&mut entry, "oldPath", old_path.as_ref())?;
        entry.serialize_field("type", file_type)?;
        entry.serialize_field("status", status)?;
        serialize_present(&mut entry, "added", added.as_ref())?;
        serialize_present(&mut entry, "removed", removed.as_ref())?;
        serialize_present(&mut entry, "children", self.children().as_ref())?;
        let is_test_only = self.test_only.contains(path);
        serialize_present(&mut entry, "testOnly", is_test_only.then_some(&true))?;

        entry.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{DiffStatus, FileType};
    use serde_json::json;

    fn file(path: &str, status: DiffStatus) -> DiffFileEntry {
        DiffFileEntry {
            path: path.to_string(),
            old_path: None,
            file_type: FileType::File,
            status,
            added: Some(1),
            removed: Some(2),
            children: None,
        }
    }

    fn tree() -> DiffFileEntry {
        DiffFileEntry {
            path: "/".to_string(),
            old_path: None,
            file_type: FileType::Directory,
            status: DiffStatus::Modified,
            added: Some(2),
            removed: None,
            children: Some(vec![
                DiffFileEntry {
                    old_path: Some("src/old.rs".to_string()),
                    ..file("src/new.rs", DiffStatus::Renamed)
                },
                file("src/tests.rs", DiffStatus::Modified),
            ]),
        }
    }

    #[test]
    fn untagged_it_serialises_exactly_as_the_tree_does() {
        let tree = tree();
        let none = HashSet::new();
        assert_eq!(
            serde_json::to_value(TaggedTree::new(&tree, &none)).unwrap(),
            serde_json::to_value(&tree).unwrap()
        );
    }

    #[test]
    fn a_test_only_file_carries_the_flag_and_nothing_else_does() {
        let tree = tree();
        let test_only = HashSet::from(["src/tests.rs".to_string()]);
        let json = serde_json::to_value(TaggedTree::new(&tree, &test_only)).unwrap();

        assert_eq!(json["children"][1]["testOnly"], json!(true));
        assert!(json["children"][0].get("testOnly").is_none());
        assert!(json.get("testOnly").is_none());
    }
}
