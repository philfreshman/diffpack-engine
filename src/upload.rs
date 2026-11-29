use crate::failure::{CodedFailure, FailureCode};
use crate::package::{extract_archive_bytes_keeping_root, strip_common_root};
use crate::types::{FileMapEntry, FileType};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadSide {
    From,
    To,
}

impl UploadSide {
    pub fn cache_key(self) -> &'static str {
        match self {
            UploadSide::From => "upload:from",
            UploadSide::To => "upload:to",
        }
    }

    fn name(self) -> &'static str {
        match self {
            UploadSide::From => "from",
            UploadSide::To => "to",
        }
    }
}

const NO_FILES: &str = "it holds no files";

const MACOS_METADATA_FOLDER: &str = "__MACOSX";

const APPLE_DOUBLE_PREFIX: &str = "._";

pub fn unpack_upload(
    side: UploadSide,
    bytes: &[u8],
) -> Result<HashMap<String, FileMapEntry>, CodedFailure> {
    let files =
        extract_archive_bytes_keeping_root(bytes).map_err(|reason| unreadable(side, &reason))?;
    let files = strip_common_root(without_macos_metadata(files));
    if holds_no_files(&files) {
        return Err(unreadable(side, NO_FILES));
    }
    Ok(files)
}

fn without_macos_metadata(
    mut files: HashMap<String, FileMapEntry>,
) -> HashMap<String, FileMapEntry> {
    files.retain(|path, _| !is_macos_metadata(path));
    files
}

fn is_macos_metadata(path: &str) -> bool {
    is_in_macos_metadata_folder(path) || is_apple_double_file(path)
}

fn is_in_macos_metadata_folder(path: &str) -> bool {
    path.split('/').next() == Some(MACOS_METADATA_FOLDER)
}

fn is_apple_double_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.starts_with(APPLE_DOUBLE_PREFIX))
}

fn holds_no_files(files: &HashMap<String, FileMapEntry>) -> bool {
    !files
        .values()
        .any(|entry| matches!(entry.file_type, FileType::File))
}

fn unreadable(side: UploadSide, reason: &str) -> CodedFailure {
    CodedFailure::new(
        FailureCode::UnreadableArchive,
        format!("Couldn't read the \"{}\" archive: {reason}", side.name()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::{Cursor, Write};

    fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (path, content) in entries {
            writer.start_file(*path, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn tar_gz_of(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, path, content.as_bytes())
                .unwrap();
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&builder.into_inner().unwrap()).unwrap();
        encoder.finish().unwrap()
    }

    fn content_of<'a>(files: &'a HashMap<String, FileMapEntry>, path: &str) -> &'a str {
        &files.get(path).expect("the file was unpacked").content
    }

    #[test]
    fn a_tarball_unpacks_without_its_single_top_folder() {
        let archive = tar_gz_of(&[("package/index.js", "one\n")]);

        let files = unpack_upload(UploadSide::From, &archive).expect("a valid tarball");

        assert_eq!(content_of(&files, "index.js"), "one\n");
    }

    #[test]
    fn a_zip_unpacks_without_its_single_top_folder() {
        let archive = zip_of(&[("project-main/src/lib.rs", "two\n")]);

        let files = unpack_upload(UploadSide::To, &archive).expect("a valid zip");

        assert_eq!(content_of(&files, "src/lib.rs"), "two\n");
    }

    fn sorted_paths(files: &HashMap<String, FileMapEntry>) -> Vec<&str> {
        let mut paths: Vec<&str> = files.keys().map(String::as_str).collect();
        paths.sort_unstable();
        paths
    }

    #[test]
    fn a_zip_made_by_macos_finder_unpacks_without_its_metadata_folder() {
        let archive = zip_of(&[
            ("project/src/lib.rs", "one\n"),
            ("__MACOSX/project/src/._lib.rs", "Mac OS X metadata"),
        ]);

        let files = unpack_upload(UploadSide::From, &archive).expect("a valid zip");

        assert_eq!(sorted_paths(&files), vec!["src", "src/lib.rs"]);
    }

    #[test]
    fn apple_double_files_beside_the_files_they_describe_are_left_out() {
        let archive = tar_gz_of(&[
            ("._project", "Mac OS X metadata"),
            ("project/notes.txt", "one\n"),
            ("project/._notes.txt", "Mac OS X metadata"),
        ]);

        let files = unpack_upload(UploadSide::To, &archive).expect("a valid tarball");

        assert_eq!(sorted_paths(&files), vec!["notes.txt"]);
    }

    #[test]
    fn a_zip_of_macos_metadata_only_is_unreadable() {
        let archive = zip_of(&[("__MACOSX/._notes.txt", "Mac OS X metadata")]);

        let failure =
            unpack_upload(UploadSide::From, &archive).expect_err("only metadata is no files");

        assert_eq!(failure.code, "unreadable_archive");
    }

    #[test]
    fn bytes_that_are_no_archive_are_unreadable_and_name_their_side() {
        let failure = unpack_upload(UploadSide::To, b"\x1f\x8bnot really gzip")
            .expect_err("these bytes are not an archive");

        assert_eq!(failure.code, "unreadable_archive");
        assert!(
            failure
                .message
                .starts_with("Couldn't read the \"to\" archive: "),
            "the message names the side: {}",
            failure.message
        );
    }

    #[test]
    fn an_empty_file_is_unreadable_rather_than_an_empty_package() {
        let failure =
            unpack_upload(UploadSide::From, &[]).expect_err("an empty file holds nothing");

        assert_eq!(failure.code, "unreadable_archive");
        assert_eq!(
            failure.message,
            "Couldn't read the \"from\" archive: it holds no files"
        );
    }

    #[test]
    fn an_archive_of_folders_only_is_unreadable() {
        let archive = zip_of(&[]);

        let failure =
            unpack_upload(UploadSide::From, &archive).expect_err("an empty zip holds nothing");

        assert_eq!(failure.code, "unreadable_archive");
    }

    #[test]
    fn the_two_sides_are_cached_apart_and_never_as_a_registry_version() {
        assert_ne!(UploadSide::From.cache_key(), UploadSide::To.cache_key());
        assert_eq!(UploadSide::From.cache_key().matches(':').count(), 1);
    }
}
