//! Lines from outside (a process's output, a protocol on a pipe), read with a bound: the rest of a
//! line longer than its limit is read and dropped, so it never makes the reader hold more than the
//! limit, and the next line is read as usual.

use std::io::{self, BufRead};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

/// Where the read of a line stands, between two buffered chunks.
#[derive(Debug, Default)]
struct Progress {
    /// Something was read: the stream had not ended before the line.
    started: bool,
    /// Bytes of the line so far (kept or not), without its `\n`.
    len: usize,
    /// The last of those bytes is `\r`.
    ends_with_cr: bool,
}

impl Progress {
    /// Takes what `chunk` holds of the line, keeping at most `max` bytes in `line`: the number of
    /// bytes to consume, and whether the line ended in it.
    fn take(&mut self, chunk: &[u8], line: &mut Vec<u8>, max: usize) -> (usize, bool) {
        self.started = true;
        let newline = chunk.iter().position(|&b| b == b'\n');
        let content = &chunk[..newline.unwrap_or(chunk.len())];
        let kept = content.len().min(max.saturating_sub(line.len()));
        line.extend_from_slice(&content[..kept]);
        if let Some(&last) = content.last() {
            self.ends_with_cr = last == b'\r';
        }
        self.len = self.len.saturating_add(content.len());
        (newline.map_or(chunk.len(), |i| i + 1), newline.is_some())
    }

    /// The length of the line once read (`None` when the stream had ended before it): a `\r`
    /// before its `\n` is not part of it.
    fn finish(mut self, line: &mut Vec<u8>, ended: bool) -> Option<usize> {
        if ended && self.ends_with_cr {
            self.len -= 1;
            if line.len() > self.len {
                line.pop();
            }
        }
        self.started.then_some(self.len)
    }
}

/// Reads the next line of `reader` into `line`, without its `\n` (nor a `\r` just before it),
/// keeping at most `max` bytes of it: the rest of a longer line is read and dropped. Returns `None`
/// at the end of the stream, otherwise the length in bytes of the whole line, more than `max` when
/// it was cut.
///
/// # Errors
///
/// A read error is passed on as is.
pub(crate) async fn next_line<R: AsyncBufRead + Unpin>(reader: &mut R, line: &mut Vec<u8>, max: usize) -> io::Result<Option<usize>> {
    line.clear();
    let mut progress = Progress::default();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(progress.finish(line, false));
        }
        let (consumed, ended) = progress.take(chunk, line, max);
        reader.consume(consumed);
        if ended {
            return Ok(progress.finish(line, true));
        }
    }
}

/// Reads the next line of `reader` into `line`, without its `\n` (nor a `\r` just before it),
/// keeping at most `max` bytes of it: the rest of a longer line is read and dropped. Returns `None`
/// at the end of the stream, otherwise the length in bytes of the whole line, more than `max` when
/// it was cut. For the programs built on the core, such as the MCP server of the `steno` CLI,
/// which read their requests with it.
///
/// # Errors
///
/// A read error is passed on as is.
pub fn read_bounded_line(reader: &mut impl BufRead, line: &mut Vec<u8>, max: usize) -> io::Result<Option<usize>> {
    line.clear();
    let mut progress = Progress::default();
    loop {
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            return Ok(progress.finish(line, false));
        }
        let (consumed, ended) = progress.take(chunk, line, max);
        reader.consume(consumed);
        if ended {
            return Ok(progress.finish(line, true));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every line of `input` read with `max`, through a buffer of `capacity` bytes: (kept text,
    /// whole length), by both readers, which must agree.
    async fn read_all(input: &[u8], max: usize, capacity: usize) -> Vec<(String, usize)> {
        let mut out = vec![];
        let mut reader = tokio::io::BufReader::with_capacity(capacity, input);
        let mut line = Vec::new();
        while let Some(len) = next_line(&mut reader, &mut line, max).await.unwrap() {
            out.push((String::from_utf8(line.clone()).unwrap(), len));
        }
        let mut blocking = vec![];
        let mut reader = io::BufReader::with_capacity(capacity, input);
        while let Some(len) = read_bounded_line(&mut reader, &mut line, max).unwrap() {
            blocking.push((String::from_utf8(line.clone()).unwrap(), len));
        }
        assert_eq!(out, blocking, "both readers read the same lines");
        out
    }

    fn lines(expected: &[(&str, usize)]) -> Vec<(String, usize)> {
        expected.iter().map(|(s, n)| (s.to_string(), *n)).collect()
    }

    #[tokio::test]
    async fn lines_are_kept_up_to_their_limit_and_measured_whole() {
        let input = b"abcd\nabcde\r\nabcd\r\n\n\r\nlong line here\nlast";
        let expected = lines(&[("abcd", 4), ("abcd", 5), ("abcd", 4), ("", 0), ("", 0), ("long", 14), ("last", 4)]);
        // Whatever the buffer cuts the input into, `\r\n` across two chunks included.
        for capacity in [1, 2, 3, 5, 8, 1024] {
            assert_eq!(read_all(input, 4, capacity).await, expected, "capacity {capacity}");
        }
        assert_eq!(read_all(b"", 4, 8).await, lines(&[]));
        assert_eq!(read_all(b"\n", 4, 8).await, lines(&[("", 0)]));
        // A lone `\r` is not a line end, and one at the end of the stream stays.
        assert_eq!(read_all(b"a\rb\nc\r", 10, 8).await, lines(&[("a\rb", 3), ("c\r", 2)]));
        assert_eq!(read_all(b"abc", 0, 8).await, lines(&[("", 3)]));
    }

    #[tokio::test]
    async fn a_huge_line_is_never_held_and_the_next_one_is_read() {
        let mut input = vec![b'x'; 10 * 1024 * 1024];
        input.extend_from_slice(b"\nnext\n");
        let mut reader = tokio::io::BufReader::new(&input[..]);
        let mut line = Vec::new();
        assert_eq!(next_line(&mut reader, &mut line, 16).await.unwrap(), Some(10 * 1024 * 1024));
        assert_eq!(line, b"x".repeat(16));
        assert!(line.capacity() < 1024, "capacity {}", line.capacity());
        assert_eq!(next_line(&mut reader, &mut line, 16).await.unwrap(), Some(4));
        assert_eq!(line, b"next");
        assert_eq!(next_line(&mut reader, &mut line, 16).await.unwrap(), None);
    }

    #[tokio::test]
    async fn bytes_are_bytes() {
        // Invalid UTF-8, NUL and escapes are the caller's business.
        let input = b"\xff\xfe\0\x1b[2J\n";
        let mut reader = &input[..];
        let mut line = Vec::new();
        assert_eq!(next_line(&mut reader, &mut line, 100).await.unwrap(), Some(7));
        assert_eq!(line, b"\xff\xfe\0\x1b[2J");
    }
}
