//! Raw bytes from outside: reads bounded whatever the source announces, and base64 checked before
//! it is decoded.

use super::Refusal;
use anyhow::{Context, Result};
use std::io::{self, Read};
use std::path::Path;

/// Reads `reader` to its end, keeping at most `max + 1` bytes: `None` when it holds more than `max`
/// (nothing is read past that extra byte). The buffer grows with what is read, doubling, but never
/// beyond `max + 1` bytes.
fn read_up_to(reader: impl Read, max: u64) -> io::Result<Option<Vec<u8>>> {
    let limit = max.saturating_add(1);
    let hold = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut reader = reader.take(limit);
    let mut out = Vec::new();
    let mut chunk = [0u8; 8 * 1024];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if out.capacity() - out.len() < n {
            // `take` keeps `out.len() + n` within `hold`.
            let want = out.capacity().saturating_mul(2).max(out.len() + n).min(hold);
            out.reserve_exact(want.saturating_sub(out.len()));
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok((out.len() as u64 <= max).then_some(out))
}

/// Reads `reader` to its end: at most `max` bytes are accepted, at most `max + 1` are read and
/// held, whatever size the source declares (a file, a pipe, a decompressing reader).
///
/// # Errors
///
/// Refuses ([`Refusal::TooLarge`]) a reader that holds more than `max` bytes; a read error is
/// passed on as is.
pub(crate) fn read_bounded(reader: impl Read, max: u64) -> Result<Vec<u8>> {
    read_up_to(reader, max)?.ok_or_else(|| Refusal::TooLarge { max }.into())
}

/// Reads the file at `path` to its end with a bound: at most `max` bytes are accepted, at most
/// `max + 1` are read and held, whatever size the file system reports for it (a device or a pipe
/// reports none). For the programs built on the core, such as the `steno` CLI, which read the
/// files they are given with it.
///
/// # Errors
///
/// Fails when the file cannot be opened or read, and refuses a file of more than `max` bytes
/// (« contenu trop volumineux »).
pub fn read_bounded_file(path: &Path, max: u64) -> Result<Vec<u8>> {
    read_bounded(std::fs::File::open(path)?, max)
}

/// Refuses data already in memory (a text sent through the API) of more than `max` bytes, as
/// [`read_bounded`] refuses a reader.
///
/// # Errors
///
/// Refuses ([`Refusal::TooLarge`]) data of more than `max` bytes.
pub(crate) fn check_size(data: &[u8], max: u64) -> Result<()> {
    if data.len() as u64 > max {
        return Err(Refusal::TooLarge { max }.into());
    }
    Ok(())
}

/// Reads `reader` to its end without keeping anything, `max + 1` bytes at most: the number of
/// bytes it holds.
///
/// # Errors
///
/// Refuses ([`Refusal::TooLarge`]) a reader that holds more than `max` bytes; a read error is
/// passed on as is.
pub(crate) fn measure(reader: impl Read, max: u64) -> Result<u64> {
    let read = io::copy(&mut reader.take(max.saturating_add(1)), &mut io::sink())?;
    if read > max {
        return Err(Refusal::TooLarge { max }.into());
    }
    Ok(read)
}

/// Decodes standard base64 (with padding, white space around it ignored) meant to hold at most
/// `max_bytes` bytes. The length of the text is checked before decoding, so an oversized input is
/// never decoded in memory. The check allows 64 characters of margin: the bytes may be slightly
/// more than `max_bytes`, and the caller checks their size again.
///
/// # Errors
///
/// Refuses ([`Refusal::TooLarge`]) a text longer than the base64 of `max_bytes` bytes, and fails
/// on a text that is not base64.
pub(crate) fn decode_base64(data: &str, max_bytes: usize) -> Result<Vec<u8>> {
    use base64::Engine;
    let data = data.trim();
    if data.len() > (max_bytes / 3).saturating_mul(4).saturating_add(64) {
        return Err(Refusal::TooLarge { max: max_bytes as u64 }.into());
    }
    base64::engine::general_purpose::STANDARD.decode(data).context("contenu du fichier illisible (base64 attendu)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbound::refusal;
    use base64::Engine;

    /// A reader that announces nothing and never ends: only a bound stops it.
    struct Endless;

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(b'x');
            Ok(buf.len())
        }
    }

    /// A reader that fails after a few bytes.
    struct Failing(usize);

    impl Read for Failing {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("device gone"));
            }
            let n = self.0.min(buf.len());
            buf[..n].fill(b'x');
            self.0 -= n;
            Ok(n)
        }
    }

    #[test]
    fn a_read_is_accepted_up_to_its_limit_and_refused_one_byte_beyond() {
        assert_eq!(read_bounded(&b"abcd"[..], 4).unwrap(), b"abcd");
        assert_eq!(refusal(&read_bounded(&b"abcde"[..], 4).unwrap_err()), Some(Refusal::TooLarge { max: 4 }));
        assert_eq!(read_bounded(&b""[..], 4).unwrap(), b"");
        assert_eq!(read_bounded(&b""[..], 0).unwrap(), b"");
        assert_eq!(refusal(&read_bounded(&b"a"[..], 0).unwrap_err()), Some(Refusal::TooLarge { max: 0 }));
        // Bytes are bytes: NUL, escape, line separators and `\r\n` are not this check's business.
        let raw = "a\0\u{1b}[2J\u{2028}\u{2029}\r\n".as_bytes();
        assert_eq!(read_bounded(raw, raw.len() as u64).unwrap(), raw);
    }

    #[test]
    fn an_endless_source_is_cut_one_byte_past_the_limit_without_holding_more() {
        let max = 3 * 8 * 1024 + 5;
        assert_eq!(refusal(&read_bounded(Endless, max).unwrap_err()), Some(Refusal::TooLarge { max }));
        let held = read_up_to(Endless, max).unwrap();
        assert!(held.is_none());
        // What is kept never grows past the limit and one byte, whatever the source holds.
        let mut source = Endless.take(max + 1);
        let kept = read_up_to(&mut source, max + 1).unwrap().unwrap();
        assert_eq!(kept.len() as u64, max + 1);
        assert!(kept.capacity() as u64 <= max + 2, "capacity {}", kept.capacity());
        assert_eq!(measure(Endless.take(10), 10).unwrap(), 10);
        assert_eq!(refusal(&measure(Endless, 10).unwrap_err()), Some(Refusal::TooLarge { max: 10 }));
        assert_eq!(measure(&b""[..], 0).unwrap(), 0);
    }

    #[test]
    fn data_in_memory_is_refused_one_byte_beyond_its_limit() {
        assert!(check_size(b"abcd", 4).is_ok());
        assert!(check_size(b"", 0).is_ok());
        assert_eq!(refusal(&check_size(b"abcde", 4).unwrap_err()), Some(Refusal::TooLarge { max: 4 }));
        assert_eq!(refusal(&check_size(b"a", 0).unwrap_err()), Some(Refusal::TooLarge { max: 0 }));
    }

    #[test]
    fn a_file_is_read_up_to_its_limit_and_refused_beyond() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "[voice]\nwake_word = \"Greffier\"\n").unwrap();
        assert_eq!(read_bounded_file(&path, 31).unwrap(), b"[voice]\nwake_word = \"Greffier\"\n");
        assert_eq!(refusal(&read_bounded_file(&path, 30).unwrap_err()), Some(Refusal::TooLarge { max: 30 }));
        // A missing file is a read error, not a refusal.
        let missing = read_bounded_file(&dir.path().join("missing.toml"), 30).unwrap_err();
        assert_eq!(refusal(&missing), None);
        assert!(missing.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::NotFound));
    }

    /// A device that never ends and reports no size is read up to its bound, never to its end.
    #[cfg(unix)]
    #[test]
    fn an_endless_device_is_refused_past_the_limit() {
        let e = read_bounded_file(Path::new("/dev/zero"), 64 * 1024).unwrap_err();
        assert_eq!(refusal(&e), Some(Refusal::TooLarge { max: 64 * 1024 }));
    }

    #[test]
    fn a_read_error_is_passed_on_and_is_not_a_refusal() {
        let e = read_bounded(Failing(5), 100).unwrap_err();
        assert_eq!(refusal(&e), None);
        assert_eq!(e.to_string(), "device gone");
        assert_eq!(refusal(&measure(Failing(5), 100).unwrap_err()), None);
    }

    #[test]
    fn base64_is_checked_before_it_is_decoded() {
        let b64 = base64::engine::general_purpose::STANDARD;
        assert_eq!(decode_base64(&format!(" {}\n", b64.encode(b"hello")), 5).unwrap(), b"hello");
        assert_eq!(decode_base64("", 5).unwrap(), b"");
        // The limit, exactly, then one character beyond it (never decoded, even if valid).
        let max = 300;
        let at_limit = "A".repeat(max / 3 * 4 + 64);
        assert_eq!(decode_base64(&at_limit, max).unwrap().len(), (max / 3 * 4 + 64) / 4 * 3);
        let over = "A".repeat(max / 3 * 4 + 65);
        assert_eq!(refusal(&decode_base64(&over, max).unwrap_err()), Some(Refusal::TooLarge { max: max as u64 }));
        assert_eq!(refusal(&decode_base64(&format!("{over}@@"), max).unwrap_err()), Some(Refusal::TooLarge { max: max as u64 }));
        // Not base64: control characters, line breaks inside, another alphabet.
        for text in ["@@@", "aGVs\0bG8=", "aGVs\r\nbG8=", "aGVs\u{1b}bG8=", "aGVs\u{2028}bG8=", "aGVsbG8-_w"] {
            let e = decode_base64(text, max).unwrap_err();
            assert_eq!(refusal(&e), None, "{text:?}");
            assert_eq!(e.to_string(), "contenu du fichier illisible (base64 attendu)");
        }
    }
}
