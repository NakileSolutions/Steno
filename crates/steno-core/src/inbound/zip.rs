//! Zip archives from outside (`.steno` files and archives of them, xlsx, ods, docx, odt): number of
//! entries and bytes decompressed bounded, whatever sizes the archive declares.

use super::{Refusal, bytes};
use anyhow::Result;
use std::io::{Cursor, Read};

/// Bounds of an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Entries the archive may have.
    pub(crate) max_entries: usize,
    /// Bytes decompressed from all the entries read, in all.
    pub(crate) max_total_unzipped: u64,
    /// Bytes decompressed from any one entry.
    pub(crate) max_entry: u64,
}

/// What [`open`] does with bytes that are not a zip archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotZip {
    /// They are refused ([`Refusal::NotZip`]): the input must be an archive.
    Refuse,
    /// `Ok(None)`: the input may be in another format, checked by its own reader.
    Pass,
}

/// An archive opened by [`open`], with what may still be decompressed from it.
#[derive(Debug)]
pub(crate) struct Archive<'a> {
    zip: ::zip::ZipArchive<Cursor<&'a [u8]>>,
    limits: Limits,
    /// Bytes that may still be decompressed, out of `limits.max_total_unzipped`.
    left: u64,
}

/// Opens `bytes` as a zip archive (even renamed, or preceded by other bytes) of at most
/// `limits.max_entries` entries. Nothing is decompressed yet.
///
/// # Errors
///
/// Refuses ([`Refusal::TooManyEntries`]) an archive with more entries, and ([`Refusal::NotZip`])
/// bytes that are not an archive when `not_zip` is [`NotZip::Refuse`].
pub(crate) fn open(bytes: &[u8], limits: Limits, not_zip: NotZip) -> Result<Option<Archive<'_>>> {
    let Ok(zip) = ::zip::ZipArchive::new(Cursor::new(bytes)) else {
        return match not_zip {
            NotZip::Refuse => Err(Refusal::NotZip.into()),
            NotZip::Pass => Ok(None),
        };
    };
    if zip.len() > limits.max_entries {
        return Err(Refusal::TooManyEntries { count: zip.len() }.into());
    }
    Ok(Some(Archive { zip, limits, left: limits.max_total_unzipped }))
}

/// A reader that counts the bytes it gives.
struct Counted<R> {
    inner: R,
    read: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        Ok(n)
    }
}

impl Archive<'_> {
    /// Content of the entry `name`, decompressed up to `limit` bytes (and `limits.max_entry`)
    /// within what is left of `limits.max_total_unzipped`; `None` when the archive has no such
    /// entry. The size the entry declares is checked first; it may lie, so the reading is bounded
    /// too. Only this entry is decompressed.
    ///
    /// # Errors
    ///
    /// Refuses ([`Refusal::TooLarge`], with the bound that applied) an entry larger than that
    /// bound; fails when the entry cannot be read or decompressed.
    pub(crate) fn entry(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>> {
        match self.zip.index_for_name(name) {
            Some(index) => self.entry_at(index, limit).map(Some),
            None => Ok(None),
        }
    }

    /// Entries of the archive, those that are not read included.
    pub(crate) fn len(&self) -> usize {
        self.zip.len()
    }

    /// Name of the entry at `index` as the archive writes it (a path, `/` between folders); `None`
    /// for an index past the last entry or a name that cannot be decoded. Nothing is decompressed.
    pub(crate) fn name(&self, index: usize) -> Option<String> {
        self.zip.name_for_index(index).and_then(Result::ok).map(|n| n.into_owned())
    }

    /// Bytes decompressed so far, by every read, those that failed included.
    pub(crate) fn unzipped(&self) -> u64 {
        self.limits.max_total_unzipped - self.left
    }

    /// [`Archive::entry`] for the entry at `index`. What a failed read decompressed counts too.
    ///
    /// # Errors
    ///
    /// As [`Archive::entry`], and for an index past the last entry.
    pub(crate) fn entry_at(&mut self, index: usize, limit: u64) -> Result<Vec<u8>> {
        let cap = limit.min(self.limits.max_entry).min(self.left);
        let file = self.zip.by_index(index)?;
        if file.size() > cap {
            return Err(Refusal::TooLarge { max: cap }.into());
        }
        let mut counted = Counted { inner: file, read: 0 };
        let out = bytes::read_bounded(&mut counted, cap);
        // At most `cap + 1` bytes are read, and `cap` is within what is left.
        self.left -= counted.read.min(self.left);
        out
    }

    /// Decompresses every entry without keeping anything, each within `limits.max_entry` and all
    /// within what is left of `limits.max_total_unzipped`: what to check before handing the archive
    /// to a reader that reads it all on its own (a spreadsheet or document library, an external
    /// converter). The sizes the entries declare are not used: each entry is measured.
    ///
    /// # Errors
    ///
    /// Refuses ([`Refusal::TooLarge`], with the bound that applied) at the first entry that goes
    /// past its bound; fails when an entry cannot be read or decompressed.
    pub(crate) fn check_all(&mut self) -> Result<()> {
        for i in 0..self.zip.len() {
            let cap = self.limits.max_entry.min(self.left);
            let file = self.zip.by_index(i)?;
            self.left -= bytes::measure(file, cap)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbound::refusal;
    use std::io::Write;

    const MB: u64 = 1024 * 1024;
    const LIMITS: Limits = Limits { max_entries: 3, max_total_unzipped: 100, max_entry: 60 };

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = ::zip::write::SimpleFileOptions::default().compression_method(::zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            w.start_file(*name, options).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn refused<T: std::fmt::Debug>(r: Result<T>) -> Option<Refusal> {
        refusal(&r.unwrap_err())
    }

    #[test]
    fn bytes_that_are_not_an_archive_are_refused_or_passed_as_asked() {
        for bytes in [&b""[..], b"not an archive", b"PK\x03\x04 truncated", b"\0\x1b[2J\r\n\xe2\x80\xa8"] {
            assert_eq!(refused(open(bytes, LIMITS, NotZip::Refuse)), Some(Refusal::NotZip), "{bytes:?}");
            assert!(open(bytes, LIMITS, NotZip::Pass).unwrap().is_none(), "{bytes:?}");
        }
        // An archive preceded by other bytes is still an archive, and still checked.
        let mut prefixed = b"X".to_vec();
        prefixed.extend(zip_of(&[("a", b"hello")]));
        let mut zip = open(&prefixed, LIMITS, NotZip::Pass).unwrap().unwrap();
        assert_eq!(zip.entry("a", 10).unwrap().unwrap(), b"hello");
    }

    #[test]
    fn entries_are_counted_before_anything_is_read() {
        let three = zip_of(&[("a", b""), ("b", b""), ("c", b"")]);
        assert!(open(&three, LIMITS, NotZip::Refuse).is_ok());
        let four = zip_of(&[("a", b""), ("b", b""), ("c", b""), ("d", b"")]);
        assert_eq!(refused(open(&four, LIMITS, NotZip::Refuse)), Some(Refusal::TooManyEntries { count: 4 }));
        assert_eq!(refused(open(&four, LIMITS, NotZip::Pass)), Some(Refusal::TooManyEntries { count: 4 }));
    }

    #[test]
    fn an_entry_is_read_up_to_its_limit_within_the_total() {
        let data = zip_of(&[("small", &[b'x'; 10]), ("exact", &[b'y'; 50]), ("big", &[b'z'; 61])]);
        let mut zip = open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap();
        assert_eq!(zip.entry("missing", 60).unwrap(), None);
        assert_eq!(zip.entry("small", 10).unwrap().unwrap().len(), 10);
        assert_eq!(refused(zip.entry("small", 9)), Some(Refusal::TooLarge { max: 9 }), "the entry's own limit");
        assert_eq!(refused(zip.entry("big", 1000)), Some(Refusal::TooLarge { max: 60 }), "`max_entry`");
        assert_eq!(zip.entry("exact", 60).unwrap().unwrap().len(), 50);
        // 60 bytes read so far: 40 left of the 100.
        assert_eq!(refused(zip.entry("exact", 60)), Some(Refusal::TooLarge { max: 40 }), "the total");
        assert_eq!(zip.entry("small", 60).unwrap().unwrap().len(), 10);
    }

    #[test]
    fn check_all_measures_every_entry_against_the_total() {
        let data = zip_of(&[("a", &[b'x'; 40]), ("b", &[b'y'; 40]), ("c", &[b'z'; 20])]);
        assert!(open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap().check_all().is_ok(), "exactly the total");
        let data = zip_of(&[("a", &[b'x'; 40]), ("b", &[b'y'; 40]), ("c", &[b'z'; 21])]);
        assert_eq!(refused(open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap().check_all()), Some(Refusal::TooLarge { max: 20 }));
        let data = zip_of(&[("a", &[b'x'; 61])]);
        assert_eq!(refused(open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap().check_all()), Some(Refusal::TooLarge { max: 60 }));
        let empty = zip_of(&[]);
        assert!(open(&empty, LIMITS, NotZip::Refuse).unwrap().unwrap().check_all().is_ok());
    }

    /// A few kilobytes that decompress to megabytes: refused on the size the entry declares, and
    /// never decompressed past the bound when that size lies.
    #[test]
    fn a_zip_bomb_is_refused_without_being_decompressed() {
        let limits = Limits { max_entries: 10, max_total_unzipped: MB, max_entry: MB };
        let bomb = zip_of(&[("bomb", &vec![b' '; usize::try_from(8 * MB).unwrap()])]);
        assert!(bomb.len() < 64 * 1024, "small once compressed: {}", bomb.len());
        let mut zip = open(&bomb, limits, NotZip::Refuse).unwrap().unwrap();
        assert_eq!(refused(zip.entry("bomb", MB)), Some(Refusal::TooLarge { max: MB }));
        assert_eq!(refused(open(&bomb, limits, NotZip::Refuse).unwrap().unwrap().check_all()), Some(Refusal::TooLarge { max: MB }));

        // The same entry, its declared size rewritten to 10 bytes in both headers: the declared
        // size passes the check. The zip crate (9.x) itself stops reading past a declared size
        // (an error); if it did not, the bounded read would (`bytes` tests it with an endless
        // source). Either way the content is never returned, nor decompressed past the bound.
        let lying = with_declared_size(&bomb, 10);
        let mut zip = open(&lying, limits, NotZip::Refuse).unwrap().unwrap();
        let e = zip.entry("bomb", MB).unwrap_err();
        assert!(matches!(refusal(&e), None | Some(Refusal::TooLarge { max: MB })), "{e:#}");
        let e = open(&lying, limits, NotZip::Refuse).unwrap().unwrap().check_all().unwrap_err();
        assert!(matches!(refusal(&e), None | Some(Refusal::TooLarge { max: MB })), "{e:#}");
    }

    /// `bytes` (an archive of one entry written by [`zip_of`]) with the uncompressed size of that
    /// entry set to `size` in its local header and in the central directory.
    fn with_declared_size(bytes: &[u8], size: u32) -> Vec<u8> {
        let mut out = bytes.to_vec();
        // Local file header: signature, then the uncompressed size at offset 22.
        assert_eq!(&out[..4], b"PK\x03\x04");
        out[22..26].copy_from_slice(&size.to_le_bytes());
        // Central directory header: the uncompressed size at offset 24.
        let central = out.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        out[central + 24..central + 28].copy_from_slice(&size.to_le_bytes());
        out
    }

    /// Entries are named and read by their index; what every read decompressed is counted, a read
    /// that fails at the end of the entry (its checksum) included, so that a caller can bound what
    /// many failed reads cost in all.
    #[test]
    fn entries_are_listed_by_index_and_failed_reads_are_counted() {
        let data = zip_of(&[("a", b"hello"), ("dir/b.txt", &[b'y'; 20])]);
        let mut zip = open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap();
        assert_eq!(zip.len(), 2);
        assert_eq!((zip.name(0).as_deref(), zip.name(1).as_deref(), zip.name(2)), (Some("a"), Some("dir/b.txt"), None));
        assert_eq!(zip.unzipped(), 0, "naming decompresses nothing");
        assert_eq!(zip.entry_at(1, 60).unwrap().len(), 20);
        assert_eq!(zip.unzipped(), 20);
        assert!(zip.entry_at(2, 60).is_err(), "past the last entry");

        // A stored entry whose content was changed: every byte is read, then its checksum fails.
        let mut w = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.start_file("a", ::zip::write::SimpleFileOptions::default().compression_method(::zip::CompressionMethod::Stored)).unwrap();
        w.write_all(&[b'x'; 50]).unwrap();
        let mut damaged = w.finish().unwrap().into_inner();
        // After the 30-byte local header and the one-byte name.
        damaged[40] = b'z';
        let mut zip = open(&damaged, LIMITS, NotZip::Refuse).unwrap().unwrap();
        let e = zip.entry_at(0, 60).unwrap_err();
        assert_eq!(refusal(&e), None, "{e:#}");
        assert_eq!(zip.unzipped(), 50, "what the failed read decompressed counts");
    }

    #[test]
    fn a_damaged_entry_is_an_error_not_a_refusal() {
        let mut data = zip_of(&[("a", &[b'x'; 50])]);
        // Corrupt the start of the compressed data (after the 30-byte local header and the name).
        for b in &mut data[31..33] {
            *b ^= 0xff;
        }
        let mut zip = open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap();
        assert_eq!(refusal(&zip.entry("a", 60).unwrap_err()), None);
        assert_eq!(refusal(&open(&data, LIMITS, NotZip::Refuse).unwrap().unwrap().check_all().unwrap_err()), None);
    }
}
