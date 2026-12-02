//! PDF text through `pdf-extract`, after a scan of the raw file that bounds what decoding its
//! streams would allocate: `lopdf` decodes each stream in full with no limit of its own (a
//! FlateDecode stream expands up to about 1,000 times, an LZW one more), while loading the file
//! (object and cross-reference streams) and while reading the pages.

use super::{MAX_RAW_TEXT, MAX_UNZIPPED_BYTES};
use anyhow::{Result, anyhow, bail};
use std::cell::Cell;
use std::io::Read;
use std::rc::Rc;

/// Filters `lopdf` decodes; any other one stops its decoding of the stream.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    Flate,
    Lzw { early_change: bool },
    Ascii85,
}

/// Filters chained on one stream: a longer chain is refused.
const MAX_FILTERS: usize = 16;
/// Nesting of arrays and dictionaries in a stream dictionary, as `lopdf`.
const MAX_NESTING: usize = 100;

/// Text of a PDF (`true`: cut at `MAX_RAW_TEXT`), once its decompressed size is checked; a
/// malformed file that would make the library panic becomes an error.
pub(super) fn pdf_text(bytes: &[u8]) -> Result<(String, bool)> {
    check_pdf(bytes, MAX_UNZIPPED_BYTES)?;
    match std::panic::catch_unwind(|| read_text(bytes)) {
        Ok(r) => r,
        Err(_) => bail!("PDF illisible : fichier malformé"),
    }
}

/// Text of every page, written until `MAX_RAW_TEXT` bytes (`true`: cut): a font can map one
/// character code to a long string.
fn read_text(bytes: &[u8]) -> Result<(String, bool)> {
    let doc = pdf_extract::Document::load_mem(bytes).map_err(|e| anyhow!("PDF illisible : {e}"))?;
    let mut text = CappedText::default();
    let result = pdf_extract::output_doc(&doc, &mut pdf_extract::PlainTextOutput::new(&mut text as &mut dyn std::io::Write));
    let out = String::from_utf8_lossy(&text.buf).into_owned();
    match result {
        Ok(()) => Ok((out, false)),
        Err(_) if text.full => Ok((out, true)),
        Err(e) => bail!("PDF illisible : {e}"),
    }
}

/// Extracted text, refused beyond `MAX_RAW_TEXT` bytes (the error stops the extraction).
#[derive(Default)]
struct CappedText {
    buf: Vec<u8>,
    full: bool,
}

impl std::io::Write for CappedText {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() + data.len() > MAX_RAW_TEXT {
            self.full = true;
            return Err(std::io::Error::other("text cap reached"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Refuses a PDF whose streams would decode to more than `limit` bytes in all, before `lopdf`
/// reads it. Each `stream` keyword of the file is measured with the filters of the dictionary in
/// front of it, decoded without keeping anything. Refused too, since they cannot be measured: an
/// encrypted PDF (its streams are ciphered here) and a stream whose dictionary cannot be read.
pub(super) fn check_pdf(bytes: &[u8], limit: u64) -> Result<()> {
    if has_name(bytes, b"Encrypt") {
        bail!("PDF protégé par chiffrement non pris en charge : enregistrez-en une copie sans protection");
    }
    let mut total = 0;
    let mut from = 0;
    while let Some((keyword, data)) = next_stream(bytes, from) {
        // The dictionary is searched after the previous stream's data, never across it.
        let Some(dict) = stream_dict(&bytes[from..keyword]) else {
            bail!("PDF illisible : structure non prise en charge");
        };
        let content = match dict.length {
            Some(n) if n <= bytes.len() - data => &bytes[data..data + n],
            _ => &bytes[data..],
        };
        total += decoded_len(content, &dict.filters, limit - total);
        if total > limit {
            bail!("document trop volumineux une fois décompressé (plus de {} Mo)", limit / 1024 / 1024);
        }
        from = data;
    }
    Ok(())
}

/// PDF white space (ISO 32000-1, 7.2.2).
fn is_white(c: u8) -> bool {
    b" \t\n\r\0\x0C".contains(&c)
}

/// Neither white space nor a delimiter: part of a name, a number or a keyword.
fn is_regular(c: u8) -> bool {
    !is_white(c) && !b"()<>[]{}/%".contains(&c)
}

fn hex_value(c: u8) -> Option<u8> {
    (c as char).to_digit(16).and_then(|d| u8::try_from(d).ok())
}

/// Whether the file holds the name `/target`, also when written with `#xx` escapes.
fn has_name(bytes: &[u8], target: &[u8]) -> bool {
    (0..bytes.len()).filter(|&i| bytes[i] == b'/').any(|i| {
        let mut name = Vec::with_capacity(target.len() + 1);
        let mut j = i + 1;
        while j < bytes.len() && is_regular(bytes[j]) && name.len() <= target.len() {
            if bytes[j] == b'#' {
                let Some(c) = bytes.get(j + 1..j + 3).and_then(|h| Some(hex_value(h[0])? << 4 | hex_value(h[1])?)) else {
                    return false;
                };
                name.push(c);
                j += 3;
            } else {
                name.push(bytes[j]);
                j += 1;
            }
        }
        name == target && !bytes.get(j).is_some_and(|c| is_regular(*c))
    })
}

/// Next `stream` keyword at or after `from` as `lopdf` reads it (after white space or a
/// dictionary, followed by an end of line): `(keyword position, data start)`.
fn next_stream(bytes: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut at = from;
    loop {
        let p = at + bytes.get(at..)?.windows(6).position(|w| w == b"stream")?;
        at = p + 1;
        if p == 0 || !(is_white(bytes[p - 1]) || bytes[p - 1] == b'>') {
            continue;
        }
        let mut d = p + 6;
        while bytes.get(d).is_some_and(|c| matches!(c, b' ' | b'\t')) {
            d += 1;
        }
        match (bytes.get(d), bytes.get(d + 1)) {
            (Some(b'\r'), Some(b'\n')) => return Some((p, d + 2)),
            (Some(b'\r' | b'\n'), _) => return Some((p, d + 1)),
            _ => {}
        }
    }
}

/// What the scan needs from a stream dictionary.
#[derive(Debug, PartialEq)]
struct StreamDict {
    filters: Vec<Filter>,
    /// Direct `/Length` (an indirect one is not followed: the data then runs to the end).
    length: Option<usize>,
}

/// Dictionary of the stream whose keyword ends `region`: the one after the closest `obj`
/// keyword, which must run exactly to the keyword. `None` when it cannot be read with certainty:
/// a comment on that line could hide the real start of the object, and the parser stops at any
/// comment, so text inside a string of the real dictionary cannot pass for one.
fn stream_dict(region: &[u8]) -> Option<StreamDict> {
    // `N G obj`, also written `N Gobj` (`lopdf` accepts it); `endobj` is not one.
    let obj = (1..region.len().saturating_sub(2)).rev().find(|&i| {
        &region[i..i + 3] == b"obj"
            && (is_white(region[i - 1]) || region[i - 1].is_ascii_digit())
            && !region.get(i + 3).is_some_and(|c| is_regular(*c))
    })?;
    let line = region[..obj].iter().rposition(|c| matches!(c, b'\n' | b'\r')).map_or(0, |i| i + 1);
    if region[line..obj].contains(&b'%') {
        return None;
    }
    let mut p = Parser { s: &region[obj + 3..], i: 0 };
    let Value::Dict(entries) = p.value(0)? else { return None };
    p.skip_white();
    if p.i != p.s.len() {
        return None;
    }
    let get = |key: &[u8]| entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v);
    let early_change = match get(b"DecodeParms") {
        Some(Value::Dict(params)) => !params.iter().rev().any(|(k, v)| k == b"EarlyChange" && *v == Value::Int(0)),
        _ => true,
    };
    let names: Vec<&[u8]> = match get(b"Filter") {
        Some(Value::Name(n)) => vec![n],
        Some(Value::Array(items)) => {
            items.iter().map(|v| if let Value::Name(n) = v { Some(n.as_slice()) } else { None }).collect::<Option<_>>().unwrap_or_default()
        }
        _ => vec![],
    };
    if names.len() > MAX_FILTERS {
        return None;
    }
    let filters = names
        .into_iter()
        .map_while(|n| match n {
            b"FlateDecode" => Some(Filter::Flate),
            b"LZWDecode" => Some(Filter::Lzw { early_change }),
            b"ASCII85Decode" => Some(Filter::Ascii85),
            _ => None,
        })
        .collect();
    let length = match get(b"Length") {
        Some(Value::Int(n)) => usize::try_from(*n).ok(),
        _ => None,
    };
    Some(StreamDict { filters, length })
}

/// PDF object, reduced to what a stream dictionary needs.
#[derive(Debug, PartialEq)]
enum Value {
    Name(Vec<u8>),
    Int(i64),
    Array(Vec<Value>),
    Dict(Vec<(Vec<u8>, Value)>),
    /// String, real number, reference, boolean or null.
    Other,
}

/// Strict parser of direct objects: anything it does not know (comments included) is a failure.
struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn skip_white(&mut self) {
        while self.s.get(self.i).is_some_and(|c| is_white(*c)) {
            self.i += 1;
        }
    }

    fn peek(&self, n: usize) -> Option<u8> {
        self.s.get(self.i + n).copied()
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_NESTING {
            return None;
        }
        self.skip_white();
        match self.peek(0)? {
            b'<' if self.peek(1) == Some(b'<') => {
                self.i += 2;
                let mut entries = vec![];
                loop {
                    self.skip_white();
                    if self.peek(0) == Some(b'>') && self.peek(1) == Some(b'>') {
                        self.i += 2;
                        return Some(Value::Dict(entries));
                    }
                    let key = self.name()?;
                    entries.push((key, self.value(depth + 1)?));
                }
            }
            b'<' => {
                self.i += 1;
                while self.peek(0)? != b'>' {
                    let c = self.peek(0)?;
                    if hex_value(c).is_none() && !is_white(c) {
                        return None;
                    }
                    self.i += 1;
                }
                self.i += 1;
                Some(Value::Other)
            }
            b'[' => {
                self.i += 1;
                let mut items = vec![];
                loop {
                    self.skip_white();
                    if self.peek(0)? == b']' {
                        self.i += 1;
                        return Some(Value::Array(items));
                    }
                    items.push(self.value(depth + 1)?);
                }
            }
            b'(' => {
                let mut nesting = 0usize;
                loop {
                    match self.peek(0)? {
                        b'\\' => self.i += 1,
                        b'(' => nesting += 1,
                        b')' => {
                            nesting -= 1;
                            if nesting == 0 {
                                self.i += 1;
                                return Some(Value::Other);
                            }
                        }
                        _ => {}
                    }
                    self.i += 1;
                }
            }
            b'/' => self.name().map(Value::Name),
            _ => {
                let token = self.token()?;
                if let Some(n) = int(token) {
                    // `N G R`: a reference.
                    let start = self.i;
                    self.skip_white();
                    if self.token().and_then(int).is_some() {
                        self.skip_white();
                        if self.token() == Some(&b"R"[..]) {
                            return Some(Value::Other);
                        }
                    }
                    self.i = start;
                    return Some(Value::Int(n));
                }
                let real = token.strip_prefix(b"+").or_else(|| token.strip_prefix(b"-")).unwrap_or(token);
                let digits = |s: &[u8]| s.iter().all(u8::is_ascii_digit);
                let is_real = match real.iter().position(|c| *c == b'.') {
                    Some(dot) => digits(&real[..dot]) && digits(&real[dot + 1..]) && real.len() > 1,
                    None => false,
                };
                (is_real || matches!(token, b"true" | b"false" | b"null")).then_some(Value::Other)
            }
        }
    }

    /// Run of regular characters (number or keyword).
    fn token(&mut self) -> Option<&'a [u8]> {
        let (s, start) = (self.s, self.i);
        while self.peek(0).is_some_and(is_regular) {
            self.i += 1;
        }
        (self.i > start).then(|| &s[start..self.i])
    }

    /// Name after its `/`, `#xx` escapes decoded.
    fn name(&mut self) -> Option<Vec<u8>> {
        if self.peek(0)? != b'/' {
            return None;
        }
        self.i += 1;
        let mut name = vec![];
        while let Some(c) = self.peek(0).filter(|c| is_regular(*c)) {
            if c == b'#' {
                name.push(hex_value(self.peek(1)?)? << 4 | hex_value(self.peek(2)?)?);
                self.i += 3;
            } else {
                name.push(c);
                self.i += 1;
            }
        }
        Some(name)
    }
}

fn int(token: &[u8]) -> Option<i64> {
    let digits = token.strip_prefix(b"+").or_else(|| token.strip_prefix(b"-")).unwrap_or(token);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(token).ok()?.parse().ok()
}

/// Bytes `lopdf` would produce decoding `data` with `filters` (every stage counted, since each
/// is held in memory in turn), counted without keeping them and stopped past `limit`.
fn decoded_len(data: &[u8], filters: &[Filter], limit: u64) -> u64 {
    if filters.is_empty() {
        return 0;
    }
    let total = Rc::new(Cell::new(0u64));
    let mut reader: Box<dyn Read + '_> = Box::new(data);
    for filter in filters {
        let stage: Box<dyn Read + '_> = match *filter {
            Filter::Flate => flate(reader),
            Filter::Lzw { early_change } => Box::new(Lzw::new(reader, early_change)),
            Filter::Ascii85 => Box::new(Ascii85::new(reader)),
        };
        reader = Box::new(Counted { inner: stage, total: total.clone(), limit });
    }
    let mut buf = vec![0; 64 * 1024];
    while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
    total.get()
}

/// Stage of a decoding chain whose output is added to a shared total, stopped past the limit.
struct Counted<R> {
    inner: R,
    total: Rc<Cell<u64>>,
    limit: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.total.get() > self.limit {
            return Err(std::io::Error::other("limit reached"));
        }
        let n = self.inner.read(buf)?;
        self.total.set(self.total.get() + n as u64);
        Ok(n)
    }
}

/// FlateDecode as `lopdf` reads it: zlib, or raw deflate after the first two bytes when the zlib
/// header is not valid.
fn flate<'a>(mut inner: Box<dyn Read + 'a>) -> Box<dyn Read + 'a> {
    let mut head = [0u8; 2];
    let mut n = 0;
    while n < 2 {
        match inner.read(&mut head[n..]) {
            Ok(k) if k > 0 => n += k,
            _ => break,
        }
    }
    let [cmf, flg] = head;
    let zlib = n == 2 && cmf & 0x0F == 8 && cmf >> 4 <= 7 && flg & 0x20 == 0 && (u16::from(cmf) << 8 | u16::from(flg)) % 31 == 0;
    if zlib {
        Box::new(flate2::read::ZlibDecoder::new(std::io::Cursor::new(head).chain(inner)))
    } else {
        Box::new(flate2::read::DeflateDecoder::new(inner))
    }
}

/// LZWDecode (most significant bit first, 8-bit symbols), as `lopdf` with `weezl`.
struct Lzw<R> {
    inner: R,
    decoder: weezl::decode::Decoder,
    input: Vec<u8>,
    pos: usize,
    len: usize,
    eof: bool,
    done: bool,
}

impl<R: Read> Lzw<R> {
    fn new(inner: R, early_change: bool) -> Self {
        use weezl::{BitOrder, decode::Decoder};
        let decoder = if early_change { Decoder::with_tiff_size_switch(BitOrder::Msb, 8) } else { Decoder::new(BitOrder::Msb, 8) };
        Lzw { inner, decoder, input: vec![0; 8 * 1024], pos: 0, len: 0, eof: false, done: false }
    }
}

impl<R: Read> Read for Lzw<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while !self.done && !buf.is_empty() {
            if self.pos == self.len && !self.eof {
                self.len = self.inner.read(&mut self.input)?;
                self.pos = 0;
                self.eof = self.len == 0;
            }
            let r = self.decoder.decode_bytes(&self.input[self.pos..self.len], buf);
            self.pos += r.consumed_in;
            let stuck = r.consumed_in == 0 && r.consumed_out == 0 && (self.eof || self.pos < self.len);
            if stuck || !matches!(r.status, Ok(weezl::LzwStatus::Ok | weezl::LzwStatus::NoProgress)) {
                self.done = true;
            }
            if r.consumed_out > 0 {
                return Ok(r.consumed_out);
            }
        }
        Ok(0)
    }
}

/// ASCII85Decode as `lopdf` reads it: stops at the first character outside the alphabet.
struct Ascii85<R> {
    bytes: std::io::Bytes<std::io::BufReader<R>>,
    group: u32,
    count: usize,
    out: [u8; 4],
    out_pos: usize,
    out_len: usize,
    done: bool,
}

impl<R: Read> Ascii85<R> {
    fn new(inner: R) -> Self {
        let bytes = std::io::BufReader::new(inner).bytes();
        Ascii85 { bytes, group: 0, count: 0, out: [0; 4], out_pos: 0, out_len: 0, done: false }
    }

    fn emit(&mut self, out: [u8; 4], len: usize) {
        (self.out, self.out_pos, self.out_len) = (out, 0, len);
    }

    /// End of the data: a partial group is padded with `u`.
    fn finish(&mut self) {
        self.done = true;
        if self.count > 1 {
            let padded = (self.count..5).try_fold(self.group, |g, _| g.checked_mul(85)?.checked_add(84));
            if let Some(g) = padded {
                self.emit(g.to_be_bytes(), self.count - 1);
            }
        }
    }
}

impl<R: Read> Read for Ascii85<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            if self.out_pos < self.out_len {
                buf[n] = self.out[self.out_pos];
                self.out_pos += 1;
                n += 1;
                continue;
            }
            if self.done {
                break;
            }
            match self.bytes.next() {
                Some(Ok(b'z')) if self.count == 0 => self.emit([0; 4], 4),
                Some(Ok(c)) if c.is_ascii_whitespace() => {}
                Some(Ok(c @ b'!'..=b'u')) => match self.group.checked_mul(85).and_then(|g| g.checked_add(u32::from(c - b'!'))) {
                    Some(g) if self.count == 4 => {
                        (self.group, self.count) = (0, 0);
                        self.emit(g.to_be_bytes(), 4);
                    }
                    Some(g) => (self.group, self.count) = (g, self.count + 1),
                    None => self.done = true,
                },
                // `z` inside a group: an error for `lopdf`.
                Some(Ok(b'z')) => self.done = true,
                Some(Err(e)) if n == 0 => return Err(e),
                Some(Err(_)) => break,
                Some(Ok(_)) | None => self.finish(),
            }
        }
        Ok(n)
    }
}
