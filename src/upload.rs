use crate::failure::{CodedFailure, FailureCode};
use crate::package::extract_archive_bytes;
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

pub fn unpack_upload(
    side: UploadSide,
    bytes: &[u8],
) -> Result<HashMap<String, FileMapEntry>, CodedFailure> {
    let files = extract_archive_bytes(bytes).map_err(|reason| unreadable(side, &reason))?;
    if holds_no_files(&files) {
        return Err(unreadable(side, NO_FILES));
    }
    Ok(files)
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
