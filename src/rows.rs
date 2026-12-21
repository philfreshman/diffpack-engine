use similar::ChangeTag;

pub(crate) const PATCH_HEADER_LINES: usize = 2;
const REMOVED_PREFIX: &str = "- ";
const ADDED_PREFIX: &str = "+ ";
const CONTEXT_PREFIX: &str = "  ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    Removed,
    Added,
    Context,
}

impl RowKind {
    pub(crate) fn of_change(tag: ChangeTag) -> Self {
        match tag {
            ChangeTag::Delete => RowKind::Removed,
            ChangeTag::Insert => RowKind::Added,
            ChangeTag::Equal => RowKind::Context,
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            RowKind::Removed => REMOVED_PREFIX,
            RowKind::Added => ADDED_PREFIX,
            RowKind::Context => CONTEXT_PREFIX,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowShape {
    pub kind: RowKind,
    pub is_blank: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Row<'a> {
    pub kind: RowKind,
    pub text: &'a str,
}

impl<'a> Row<'a> {
    pub(crate) fn whole_file(kind: RowKind, content: &'a str) -> impl Iterator<Item = Row<'a>> {
        content.split('\n').map(move |text| Row { kind, text })
    }

    pub(crate) fn shape(self) -> RowShape {
        RowShape {
            kind: self.kind,
            is_blank: self.text.trim().is_empty(),
        }
    }

    pub(crate) fn render_into(self, rendered: &mut String) {
        rendered.push_str(self.kind.prefix());
        rendered.push_str(self.text);
    }

    fn parse(rendered: &'a str) -> Self {
        [RowKind::Removed, RowKind::Added, RowKind::Context]
            .into_iter()
            .find_map(|kind| {
                rendered
                    .strip_prefix(kind.prefix())
                    .map(|text| Row { kind, text })
            })
            .unwrap_or(Row {
                kind: RowKind::Context,
                text: rendered,
            })
    }
}

pub(crate) fn rendered_rows(patch_data: &str) -> impl Iterator<Item = Row<'_>> {
    patch_data
        .split('\n')
        .skip(PATCH_HEADER_LINES)
        .map(Row::parse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rendered_row_parses_back_to_itself() {
        for kind in [RowKind::Removed, RowKind::Added, RowKind::Context] {
            let row = Row { kind, text: "- x" };
            let mut rendered = String::new();
            row.render_into(&mut rendered);
            assert_eq!(Row::parse(&rendered), row);
        }
    }

    #[test]
    fn the_header_lines_are_not_rows() {
        let rows: Vec<Row> = rendered_rows("--- from/a\n+++ to/a\n+ one").collect();
        assert_eq!(
            rows,
            [Row {
                kind: RowKind::Added,
                text: "one"
            }]
        );
    }
}
