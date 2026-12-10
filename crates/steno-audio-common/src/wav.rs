//! Écriture WAV PCM 16 bits mono 16 kHz (fichier en 0600) et lecture en Float32 16 kHz mono.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// A sample as 16-bit PCM: clipped to [-1, 1], silence when it is not a number.
fn pcm16(sample: f32) -> i16 {
    let clipped = if sample.is_finite() { sample.clamp(-1.0, 1.0) } else { 0.0 };
    #[expect(clippy::cast_possible_truncation, reason = "within ±32767 once clipped")]
    let pcm = (clipped * 32767.0) as i16;
    pcm
}

#[derive(Debug)]
pub struct WavWriter {
    pub path: PathBuf,
    sample_rate: u32,
    file: File,
    data_bytes: u32,
    /// `data_bytes` when the header was last written.
    header_bytes: u32,
    closed: bool,
}

/// The header is rewritten with the current sizes every this many seconds of audio, so a sidecar
/// killed before `close` (SIGKILL, crash) leaves a readable file missing at most that much audio.
pub const HEADER_REFRESH_SECONDS: u32 = 5;

impl WavWriter {
    /// A new, empty recording at `path`, replacing any earlier file there (the diagnostic
    /// tools: each run writes its own take). Capture sessions use [`WavWriter::create`].
    pub fn create_new(path: &Path, sample_rate: u32) -> Result<Self> {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("remove {}", path.display())),
        }
        Self::create(path, sample_rate)
    }

    /// Opens the recording at `path` to resume it (a meeting restarted after an interruption):
    /// a valid file is kept and written at its end, an invalid one is set aside.
    ///
    /// A new file is readable by the user only: 0600 on Unix. On Windows it keeps the access list
    /// it inherits from its folder, as the core's data folder does (`steno_core::paths`): under
    /// `%LOCALAPPDATA%` (the user's profile) that is the user, `SYSTEM` and the administrators
    /// only. A `STENO_HOME` elsewhere gets whatever that folder grants.
    pub fn create(path: &Path, sample_rate: u32) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(path) {
            Ok(mut file) => {
                if let Some(data_bytes) = resume_bytes(&mut file, sample_rate)? {
                    file.seek(SeekFrom::End(0))?;
                    let mut writer = WavWriter { path: path.to_path_buf(), sample_rate, file, data_bytes, header_bytes: 0, closed: false };
                    writer.refresh_header()?;
                    return Ok(writer);
                }
                drop(file);
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
                std::fs::rename(path, path.with_extension(format!("corrupt-{stamp}.wav"))).context("preserve invalid recording")?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("open recording for resume"),
        }
        let mut file = options.create_new(true).open(path).with_context(|| format!("create {}", path.display()))?;
        file.write_all(&header(sample_rate, 0))?;
        Ok(WavWriter { path: path.to_path_buf(), sample_rate, file, data_bytes: 0, header_bytes: 0, closed: false })
    }

    /// A writer on a file already open, holding `data_bytes` bytes of audio (tests: a file that
    /// cannot be written, a file at the WAV size limit).
    #[cfg(test)]
    pub fn on_file(path: &Path, file: File, data_bytes: u32) -> Self {
        WavWriter { path: path.to_path_buf(), sample_rate: 16_000, file, data_bytes, header_bytes: data_bytes, closed: false }
    }

    /// Both pipelines start a new clock at zero, at the same existing file offset.
    pub fn align_pair(a: &mut Self, b: &mut Self) -> Result<()> {
        let end = a.data_bytes.max(b.data_bytes);
        for writer in [a, b] {
            writer.append_silence(((end - writer.data_bytes) / 2) as usize)?;
            writer.refresh_header()?;
        }
        Ok(())
    }

    /// Ajoute des échantillons Float32 dans [-1, 1].
    pub fn append(&mut self, samples: &[f32]) -> Result<()> {
        if self.closed || samples.is_empty() {
            return Ok(());
        }
        let mut data = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            data.extend_from_slice(&pcm16(*s).to_le_bytes());
        }
        self.write(&data)
    }

    /// Ajoute `count` échantillons de silence (trous du flux). Never capped: the segmenter clock
    /// advances by the whole gap, and `retranscribe` / diarization cut the WAV at `t0`/`t1`, so the
    /// file must advance by as much (about 115 MB per hour of gap; the 4 GiB WAV limit still
    /// applies).
    pub fn append_silence(&mut self, count: usize) -> Result<()> {
        if self.closed || count == 0 {
            return Ok(());
        }
        let mut remaining = count;
        let chunk = vec![0u8; self.sample_rate as usize * 2];
        while remaining > 0 {
            let n = remaining.min(self.sample_rate as usize);
            self.write(&chunk[..n * 2])?;
            remaining -= n;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn duration_seconds(&self) -> f64 {
        (self.data_bytes / 2) as f64 / self.sample_rate as f64
    }

    /// Réécrit l'en-tête avec les tailles finales et ferme le fichier.
    pub fn close(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.sample_rate, self.data_bytes))?;
        self.file.sync_all()?;
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        // WAV format limit (4 GiB): an error rather than a corrupt file, so the pipeline reports
        // that the audio is no longer recorded (about 37 hours at 16 kHz).
        let total = u32::try_from(data.len()).ok().and_then(|n| self.data_bytes.checked_add(n)).filter(|n| *n < u32::MAX - 64);
        let Some(total) = total else { bail!("limite de 4 Gio du format WAV atteinte") };
        self.file.write_all(data)?;
        self.data_bytes = total;
        if self.data_bytes - self.header_bytes >= HEADER_REFRESH_SECONDS * self.sample_rate * 2 {
            self.refresh_header()?;
        }
        Ok(())
    }

    /// Rewrites the header with the current sizes, then goes back to the end of the file.
    fn refresh_header(&mut self) -> Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.sample_rate, self.data_bytes))?;
        self.file.seek(SeekFrom::End(0))?;
        self.header_bytes = self.data_bytes;
        Ok(())
    }
}

/// Validate the fixed PCM layout produced by our writer, including stale crash headers.
/// Never append to a partial sample or reinterpret a different audio format.
fn resume_bytes(file: &mut File, sample_rate: u32) -> Result<Option<u32>> {
    let len = file.metadata()?.len();
    let Some(bytes) = len.checked_sub(44).and_then(|n| u32::try_from(n).ok()) else { return Ok(None) };
    if bytes % 2 != 0 || bytes >= u32::MAX - 64 {
        return Ok(None);
    }
    let mut h = [0; 44];
    file.read_exact(&mut h)?;
    let expected = header(sample_rate, bytes);
    let declared = u32::from_le_bytes([h[40], h[41], h[42], h[43]]);
    let riff = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    Ok((h[..4] == expected[..4]
        && h[8..40] == expected[8..40]
        && declared % 2 == 0
        && declared <= bytes
        && riff >= 36
        && u64::from(riff) + 8 <= len)
        .then_some(bytes))
}

impl Drop for WavWriter {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub fn header(sample_rate: u32, data_bytes: u32) -> Vec<u8> {
    let mut d = Vec::with_capacity(44);
    let (channels, bits) = (1u16, 16u16);
    d.extend_from_slice(b"RIFF");
    d.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    d.extend_from_slice(b"WAVEfmt ");
    d.extend_from_slice(&16u32.to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&channels.to_le_bytes());
    d.extend_from_slice(&sample_rate.to_le_bytes());
    d.extend_from_slice(&(sample_rate * channels as u32 * (bits / 8) as u32).to_le_bytes());
    d.extend_from_slice(&(channels * bits / 8).to_le_bytes());
    d.extend_from_slice(&bits.to_le_bytes());
    d.extend_from_slice(b"data");
    d.extend_from_slice(&data_bytes.to_le_bytes());
    d
}

// MARK: - Reading

/// Rate of every sample handed to the models.
const TARGET_RATE: u32 = 16_000;

/// Most samples `load_mono_16k` decodes at once (diarization, `--spike-transcribe`), both at the
/// file's rate and at 16 kHz: 2 GiB per Float32 buffer, about 9 hours at 16 kHz.
pub const MAX_FULL_READ_SAMPLES: u64 = 1 << 29;

/// Chunks visited before both `fmt ` and `data` are found; real files have a handful.
const MAX_CHUNKS: usize = 1_024;

/// Bytes of the `fmt ` body that are read (`WAVEFORMATEXTENSIBLE` is 40 bytes long).
const MAX_FMT_BYTES: usize = 40;

/// Raw bytes decoded per read (at least one frame), so the file's bytes are never all in memory.
const DECODE_BLOCK_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavError {
    NotWav,
    MissingFmt,
    MissingData,
    TruncatedFmt,
    UnsupportedEncoding { format: u16, bits: u16 },
    NoChannels,
    ZeroSampleRate,
    TooManyChunks,
    TooLong { samples: u64, limit: u64 },
}

impl std::fmt::Display for WavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WavError::NotWav => write!(f, "not a RIFF/WAVE file"),
            WavError::MissingFmt => write!(f, "WAV file without a fmt chunk"),
            WavError::MissingData => write!(f, "WAV file without a data chunk"),
            WavError::TruncatedFmt => write!(f, "WAV fmt chunk shorter than 16 bytes"),
            WavError::UnsupportedEncoding { format, bits } => write!(f, "unsupported WAV encoding (format {format}, {bits} bits)"),
            WavError::NoChannels => write!(f, "WAV file with zero channels"),
            WavError::ZeroSampleRate => write!(f, "WAV file with a zero sample rate"),
            WavError::TooManyChunks => write!(f, "WAV file with more than {MAX_CHUNKS} chunks before its audio"),
            WavError::TooLong { samples, limit } => write!(f, "WAV audio of {samples} samples exceeds the {limit}-sample limit"),
        }
    }
}

impl std::error::Error for WavError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    U8,
    I16,
    I24,
    I32,
    F32,
}

impl Encoding {
    fn bytes(self) -> usize {
        match self {
            Encoding::U8 => 1,
            Encoding::I16 => 2,
            Encoding::I24 => 3,
            Encoding::I32 | Encoding::F32 => 4,
        }
    }

    /// One sample in [-1, 1] (float samples are clamped, non-finite ones become silence);
    /// `sample` is exactly `self.bytes()` long.
    fn decode(self, sample: &[u8]) -> f32 {
        match (self, sample) {
            (Encoding::U8, &[a]) => (f32::from(a) - 128.0) / 128.0,
            (Encoding::I16, &[a, b]) => f32::from(i16::from_le_bytes([a, b])) / 32_768.0,
            (Encoding::I24, &[a, b, c]) => (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 / 8_388_608.0,
            (Encoding::I32, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
            (Encoding::F32, &[a, b, c, d]) => {
                let v = f32::from_le_bytes([a, b, c, d]);
                if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
            }
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WavFormat {
    encoding: Encoding,
    channels: u16,
    rate: u32,
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

impl WavFormat {
    fn parse(body: &[u8]) -> Result<Self, WavError> {
        let (Some(tag), Some(channels), Some(rate), Some(bits)) = (le16(body, 0), le16(body, 2), le32(body, 4), le16(body, 14)) else {
            return Err(WavError::TruncatedFmt);
        };
        // WAVE_FORMAT_EXTENSIBLE: the real format code opens the sub-format GUID.
        let format = if tag == 0xFFFE { le16(body, 24).unwrap_or(tag) } else { tag };
        let encoding = match (format, bits) {
            (1, 8) => Encoding::U8,
            (1, 16) => Encoding::I16,
            (1, 24) => Encoding::I24,
            (1, 32) => Encoding::I32,
            (3, 32) => Encoding::F32,
            _ => return Err(WavError::UnsupportedEncoding { format, bits }),
        };
        if channels == 0 {
            return Err(WavError::NoChannels);
        }
        if rate == 0 {
            return Err(WavError::ZeroSampleRate);
        }
        Ok(WavFormat { encoding, channels, rate })
    }

    /// Never zero: `parse` rejects zero channels and every encoding has at least one byte.
    fn frame_bytes(self) -> usize {
        usize::from(self.channels) * self.encoding.bytes()
    }

    /// Average of the channels of one frame (`frame` is exactly `frame_bytes()` long).
    fn mono(self, frame: &[u8]) -> f32 {
        let sum: f32 = frame.chunks_exact(self.encoding.bytes()).map(|s| self.encoding.decode(s)).sum();
        sum / f32::from(self.channels)
    }
}

/// Where the audio sits in a WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    format: WavFormat,
    data_offset: u64,
    /// Whole frames in the `data` chunk, clamped to the bytes actually present.
    frames: u64,
}

/// Walks the RIFF chunks, reading only their 8-byte headers and the `fmt ` body. An interrupted
/// recording (data size 0 or 0xFFFF_FFFF in the header) gets its audio up to the end of the file.
fn parse_layout<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<Layout> {
    let mut riff = [0u8; 12];
    if file_len < 12 {
        bail!(WavError::NotWav);
    }
    r.seek(SeekFrom::Start(0))?;
    r.read_exact(&mut riff)?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        bail!(WavError::NotWav);
    }
    let (mut format, mut data): (Option<WavFormat>, Option<(u64, u64)>) = (None, None);
    let mut pos: u64 = 12;
    let mut chunks = 0;
    while format.is_none() || data.is_none() {
        let Some(body_start) = pos.checked_add(8).filter(|end| *end <= file_len) else { break };
        chunks += 1;
        if chunks > MAX_CHUNKS {
            bail!(WavError::TooManyChunks);
        }
        let mut head = [0u8; 8];
        r.seek(SeekFrom::Start(pos))?;
        r.read_exact(&mut head)?;
        let [i0, i1, i2, i3, s0, s1, s2, s3] = head;
        let size = u32::from_le_bytes([s0, s1, s2, s3]);
        let available = file_len - body_start;
        match &[i0, i1, i2, i3] {
            b"fmt " => {
                let mut body = [0u8; MAX_FMT_BYTES];
                let len = usize::try_from(u64::from(size).min(available)).map_or(MAX_FMT_BYTES, |n| n.min(MAX_FMT_BYTES));
                r.read_exact(&mut body[..len])?;
                format = Some(WavFormat::parse(&body[..len])?);
            }
            b"data" => {
                let len = if size == 0 || size == u32::MAX { available } else { u64::from(size).min(available) };
                data = Some((body_start, len));
                if len == available {
                    break;
                }
            }
            _ => {}
        }
        let Some(next) = body_start.checked_add(u64::from(size) + u64::from(size & 1)) else { break };
        pos = next;
    }
    let format = format.ok_or(WavError::MissingFmt)?;
    let (data_offset, data_len) = data.ok_or(WavError::MissingData)?;
    Ok(Layout { format, data_offset, frames: data_len / format.frame_bytes() as u64 })
}

/// Reads excerpts of a PCM WAV (8/16/24/32-bit integer or 32-bit float, any rate, any channel
/// count) as 16 kHz mono Float32, seeking to each excerpt instead of loading the whole file
/// (`WavClipReader` in `Retranscriber.swift`).
#[derive(Debug)]
pub struct WavClipReader {
    file: File,
    layout: Layout,
}

impl WavClipReader {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let len = file.metadata().with_context(|| format!("reading {}", path.display()))?.len();
        let layout = parse_layout(&mut file, len).with_context(|| format!("reading {}", path.display()))?;
        Ok(WavClipReader { file, layout })
    }

    /// Mono samples of frames `start..end` at the file's own rate (clamped to the audio).
    fn read_frames(&mut self, start: u64, end: u64) -> Result<Vec<f32>> {
        let end = end.min(self.layout.frames);
        if end <= start {
            return Ok(vec![]);
        }
        let format = self.layout.format;
        let frame_bytes = format.frame_bytes();
        let offset = start
            .checked_mul(frame_bytes as u64)
            .and_then(|o| o.checked_add(self.layout.data_offset))
            .context("WAV excerpt offset out of range")?;
        let total = usize::try_from(end - start)?;
        let block_frames = (DECODE_BLOCK_BYTES / frame_bytes).max(1);
        let mut mono = Vec::new();
        mono.try_reserve_exact(total).context("not enough memory for the WAV audio")?;
        let mut buf = vec![0u8; total.min(block_frames) * frame_bytes];
        self.file.seek(SeekFrom::Start(offset))?;
        let mut left = total;
        while left > 0 {
            let n = left.min(block_frames);
            let bytes = &mut buf[..n * frame_bytes];
            self.file.read_exact(bytes).context("WAV audio shorter than its header says")?;
            mono.extend(bytes.chunks_exact(frame_bytes).map(|f| format.mono(f)));
            left -= n;
        }
        Ok(mono)
    }

    fn to_target_rate(&self, mono: Vec<f32>) -> Vec<f32> {
        let rate = self.layout.format.rate;
        if rate == TARGET_RATE { mono } else { crate::resample::linear(&mono, f64::from(rate), f64::from(TARGET_RATE)) }
    }

    /// Converts a position between the file's rate and 16 kHz, rounding down or up.
    fn convert(position: u64, from: u32, to: u32, round_up: bool) -> u64 {
        let scaled = u128::from(position) * u128::from(to);
        let (from, extra) = (u128::from(from), if round_up { u128::from(from) - 1 } else { 0 });
        u64::try_from((scaled + extra) / from).unwrap_or(u64::MAX)
    }
}

impl crate::post::ClipSource for WavClipReader {
    fn length(&self) -> usize {
        let samples = Self::convert(self.layout.frames, self.layout.format.rate, TARGET_RATE, false);
        usize::try_from(samples).unwrap_or(usize::MAX)
    }

    fn read(&mut self, range: std::ops::Range<usize>) -> Result<Vec<f32>> {
        let rate = self.layout.format.rate;
        let start = Self::convert(range.start as u64, TARGET_RATE, rate, false);
        let end = Self::convert(range.end as u64, TARGET_RATE, rate, true);
        let mono = self.read_frames(start, end)?;
        Ok(self.to_target_rate(mono))
    }
}

/// Reads a whole PCM WAV as 16 kHz mono Float32 (at most `MAX_FULL_READ_SAMPLES`).
pub fn load_mono_16k(path: &Path) -> Result<Vec<f32>> {
    let mut reader = WavClipReader::open(path)?;
    let samples = reader.layout.frames.max(crate::post::ClipSource::length(&reader) as u64);
    if samples > MAX_FULL_READ_SAMPLES {
        return Err(WavError::TooLong { samples, limit: MAX_FULL_READ_SAMPLES }).with_context(|| format!("reading {}", path.display()));
    }
    let mono = reader.read_frames(0, reader.layout.frames).with_context(|| format!("reading {}", path.display()))?;
    Ok(reader.to_target_rate(mono))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file is readable by the user only (0600). Windows relies on the folder's inherited
    /// access list instead (`WavWriter::create`).
    fn assert_owner_only(p: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        #[cfg(not(unix))]
        let _ = p;
    }

    #[test]
    fn restart_preserves_samples_and_aligns_both_channels() {
        let dir = tempfile::tempdir().unwrap();
        let me = dir.path().join("me.wav");
        let them = dir.path().join("them.wav");
        // Stale headers simulate SIGKILL before the next periodic header update.
        std::fs::write(&me, [header(16_000, 0), vec![1, 0, 2, 0, 3, 0]].concat()).unwrap();
        std::fs::write(&them, [header(16_000, 2), vec![4, 0]].concat()).unwrap();
        let mut a = WavWriter::create(&me, 16_000).unwrap();
        let mut b = WavWriter::create(&them, 16_000).unwrap();
        WavWriter::align_pair(&mut a, &mut b).unwrap();
        assert_eq!(a.duration_seconds(), 3.0 / 16_000.0);
        assert_eq!(a.duration_seconds(), b.duration_seconds());
        a.append(&[0.5]).unwrap();
        b.append(&[-0.5]).unwrap();
        a.close().unwrap();
        b.close().unwrap();
        assert_eq!(&std::fs::read(me).unwrap()[44..], &[1, 0, 2, 0, 3, 0, 255, 63]);
        assert_eq!(&std::fs::read(them).unwrap()[44..], &[4, 0, 0, 0, 0, 0, 1, 192]);
    }

    #[test]
    fn invalid_recording_is_backed_up_before_replacement() {
        let dir = tempfile::tempdir().unwrap();
        for bytes in [b"broken".to_vec(), [header(16_000, 0), vec![1]].concat(), header(48_000, 0)] {
            let path = dir.path().join("me.wav");
            std::fs::write(&path, &bytes).unwrap();
            let mut writer = WavWriter::create(&path, 16_000).unwrap();
            writer.close().unwrap();
            assert!(
                std::fs::read_dir(dir.path())
                    .unwrap()
                    .map(|p| p.unwrap().path())
                    .any(|p| p.to_string_lossy().contains(".corrupt-") && std::fs::read(p).unwrap() == bytes)
            );
            assert_eq!(std::fs::metadata(path).unwrap().len(), 44);
        }
    }

    #[test]
    fn create_new_replaces_an_earlier_recording() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("me.wav");
        for (samples, value) in [(3200, 0.5), (1600, -0.25)] {
            let mut w = WavWriter::create_new(&p, 16_000).unwrap();
            w.append(&vec![value; samples]).unwrap();
            w.close().unwrap();
            let s = load_mono_16k(&p).unwrap();
            assert_eq!(s.len(), samples);
            assert!((s[0] - value).abs() < 1e-3);
        }
        assert_owner_only(&p);
    }

    #[test]
    fn ecriture_puis_lecture() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sous/them.wav");
        let mut w = WavWriter::create(&p, 16_000).unwrap();
        w.append(&[0.5; 1600]).unwrap();
        w.append_silence(1600).unwrap();
        assert!((w.duration_seconds() - 0.2).abs() < 1e-9);
        w.close().unwrap();
        assert_owner_only(&p);
        let s = load_mono_16k(&p).unwrap();
        assert_eq!(s.len(), 3200);
        assert!((s[10] - 0.5).abs() < 1e-3);
        assert_eq!(s[3000], 0.0);
    }

    #[test]
    fn header_is_valid_before_close() {
        // A sidecar killed before `close` must still leave a readable file.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("me.wav");
        let mut w = WavWriter::create(&p, 16_000).unwrap();
        w.append(&vec![0.25; 16_000 * HEADER_REFRESH_SECONDS as usize]).unwrap();
        w.append(&[0.25; 800]).unwrap();
        let s = load_mono_16k(&p).unwrap();
        assert_eq!(s.len(), 16_000 * HEADER_REFRESH_SECONDS as usize);
        std::mem::forget(w); // no close, as after SIGKILL
    }

    #[test]
    fn the_wav_size_limit_is_an_error_not_a_silent_drop() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("me.wav");
        let file = OpenOptions::new().write(true).create_new(true).open(&p).unwrap();
        // One sample left before the 4 GiB limit.
        let mut w = WavWriter::on_file(&p, file, u32::MAX - 68);
        w.append(&[0.5]).unwrap();
        let e = w.append(&[0.5]).unwrap_err();
        assert_eq!(format!("{e:#}"), "limite de 4 Gio du format WAV atteinte");
        assert!(w.append_silence(1).is_err());
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 2);
        std::mem::forget(w); // `close` would write a header for a 4 GiB file
    }

    #[test]
    fn long_gaps_are_filled_completely() {
        // The segmenter clock advances by the whole gap: the WAV must stay aligned with it.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("them.wav");
        let mut w = WavWriter::create(&p, 100).unwrap();
        w.append_silence(100 * 3600).unwrap();
        assert!((w.duration_seconds() - 3600.0).abs() < 1e-9);
    }

    use crate::post::ClipSource;
    use std::io::Cursor;

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut c = id.to_vec();
        c.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        c.extend_from_slice(body);
        if body.len() % 2 == 1 {
            c.push(0);
        }
        c
    }

    fn fmt(format: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let block = channels * bits / 8;
        let mut b = vec![];
        b.extend_from_slice(&format.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
        b.extend_from_slice(&block.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b
    }

    /// A `data` chunk whose header declares `declared` bytes, followed by `payload`.
    fn data(declared: u32, payload: &[u8]) -> Vec<u8> {
        let mut c = b"data".to_vec();
        c.extend_from_slice(&declared.to_le_bytes());
        c.extend_from_slice(payload);
        c
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = chunks.concat();
        let mut f = b"RIFF".to_vec();
        f.extend_from_slice(&(4 + u32::try_from(body.len()).unwrap()).to_le_bytes());
        f.extend_from_slice(b"WAVE");
        f.extend_from_slice(&body);
        f
    }

    fn pcm16(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn write(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn layout_error(bytes: &[u8]) -> WavError {
        let err = parse_layout(&mut Cursor::new(bytes), bytes.len() as u64).unwrap_err();
        *err.downcast_ref::<WavError>().unwrap_or_else(|| panic!("not a WavError: {err:#}"))
    }

    #[test]
    fn clip_reader_16k_mono_reads_exact_samples() {
        let dir = tempfile::tempdir().unwrap();
        let samples: Vec<i16> = (0..48_000).map(|i| (i % 30_000) as i16).collect();
        let p = write(&dir, "me.wav", &riff(&[chunk(b"fmt ", &fmt(1, 1, 16_000, 16)), chunk(b"data", &pcm16(&samples))]));
        let mut r = WavClipReader::open(&p).unwrap();
        assert_eq!(r.length(), 48_000);
        let clip = r.read(16_000..16_010).unwrap();
        let expected: Vec<f32> = samples[16_000..16_010].iter().map(|s| f32::from(*s) / 32_768.0).collect();
        assert_eq!(clip, expected);
        // Reads in any order on the same open file, past the end clamped, empty ranges empty.
        assert_eq!(r.read(0..3).unwrap(), vec![0.0, 1.0 / 32_768.0, 2.0 / 32_768.0]);
        assert_eq!(r.read(47_998..60_000).unwrap().len(), 2);
        assert!(r.read(50_000..60_000).unwrap().is_empty());
        assert!(r.read(10..10).unwrap().is_empty());
        assert_eq!(load_mono_16k(&p).unwrap().len(), 48_000);
    }

    #[test]
    fn clip_reader_resamples_48k_stereo_and_skips_extra_chunks() {
        let dir = tempfile::tempdir().unwrap();
        // One second at (0.5, 0.25), then one second at (-0.5, -0.5).
        let mut frames = vec![];
        for i in 0..96_000 {
            let (l, r) = if i < 48_000 { (16_384i16, 8_192i16) } else { (-16_384, -16_384) };
            frames.extend_from_slice(&[l, r]);
        }
        let bytes = riff(&[
            chunk(b"JUNK", &[0; 7]),
            chunk(b"fmt ", &fmt(1, 2, 48_000, 16)),
            chunk(b"LIST", b"INFOabc"),
            chunk(b"data", &pcm16(&frames)),
        ]);
        let p = write(&dir, "them.wav", &bytes);
        let mut r = WavClipReader::open(&p).unwrap();
        assert_eq!(r.length(), 32_000);
        let first = r.read(4_000..12_000).unwrap();
        assert_eq!(first.len(), 8_000);
        assert!(first.iter().all(|s| (s - 0.375).abs() < 1e-6));
        let second = r.read(20_000..30_000).unwrap();
        assert_eq!(second.len(), 10_000);
        assert!(second.iter().all(|s| (s + 0.5).abs() < 1e-6));
        assert_eq!(load_mono_16k(&p).unwrap().len(), 32_000);
    }

    #[test]
    fn interrupted_headers_read_up_to_the_end_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let payload = pcm16(&[1_000; 1_601]);
        for declared in [0, u32::MAX] {
            let mut bytes = riff(&[chunk(b"fmt ", &fmt(1, 1, 16_000, 16)), data(declared, &payload)]);
            bytes.push(0x7f); // half a sample: dropped
            let p = write(&dir, "me.wav", &bytes);
            let mut r = WavClipReader::open(&p).unwrap();
            assert_eq!(r.length(), 1_601, "declared {declared:#x}");
            assert_eq!(r.read(1_600..1_700).unwrap(), vec![1_000.0 / 32_768.0]);
            assert_eq!(load_mono_16k(&p).unwrap().len(), 1_601);
        }
        // A declared size larger than the file is clamped to what is there.
        let p = write(&dir, "short.wav", &riff(&[chunk(b"fmt ", &fmt(1, 1, 16_000, 16)), data(1 << 20, &payload)]));
        assert_eq!(WavClipReader::open(&p).unwrap().length(), 1_601);
    }

    #[test]
    fn every_pcm_encoding_is_decoded() {
        let cases: Vec<(Vec<u8>, Vec<u8>, f32)> = vec![
            (fmt(1, 1, 16_000, 8), vec![192], 0.5),
            (fmt(1, 1, 16_000, 24), vec![0x00, 0x00, 0xC0], -0.5),
            (fmt(1, 1, 16_000, 32), 0x4000_0000i32.to_le_bytes().to_vec(), 0.5),
            (fmt(3, 1, 16_000, 32), 0.25f32.to_le_bytes().to_vec(), 0.25),
            (fmt(3, 1, 16_000, 32), f32::NAN.to_le_bytes().to_vec(), 0.0),
            (fmt(3, 1, 16_000, 32), f32::INFINITY.to_le_bytes().to_vec(), 0.0),
            (fmt(3, 2, 16_000, 32), [f32::MAX.to_le_bytes(), f32::MAX.to_le_bytes()].concat(), 1.0),
            (fmt(3, 2, 16_000, 32), [(-3.0f32).to_le_bytes(), 0.5f32.to_le_bytes()].concat(), -0.25),
        ];
        for (format, sample, expected) in cases {
            let bytes = riff(&[chunk(b"fmt ", &format), chunk(b"data", &sample)]);
            let mut file = Cursor::new(bytes.clone());
            let layout = parse_layout(&mut file, bytes.len() as u64).unwrap();
            assert_eq!(layout.frames, 1);
            let offset = usize::try_from(layout.data_offset).unwrap();
            let frame = &bytes[offset..offset + layout.format.frame_bytes()];
            assert_eq!(layout.format.mono(frame), expected, "{:?}", layout.format);
        }
        // WAVE_FORMAT_EXTENSIBLE carrying float samples.
        let mut ext = fmt(0xFFFE, 2, 48_000, 32);
        ext.extend_from_slice(&22u16.to_le_bytes());
        ext.extend_from_slice(&32u16.to_le_bytes());
        ext.extend_from_slice(&3u32.to_le_bytes());
        ext.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
        let bytes = riff(&[chunk(b"fmt ", &ext), chunk(b"data", &[0; 16])]);
        let layout = parse_layout(&mut Cursor::new(&bytes), bytes.len() as u64).unwrap();
        assert_eq!((layout.format.encoding, layout.format.channels, layout.frames), (Encoding::F32, 2, 2));
    }

    #[test]
    fn corrupt_headers_are_rejected() {
        let pcm = || chunk(b"data", &[0; 4]);
        assert_eq!(layout_error(b"RIFF"), WavError::NotWav);
        assert_eq!(layout_error(b"RIFX\0\0\0\0WAVEfmt "), WavError::NotWav);
        assert_eq!(layout_error(&riff(&[chunk(b"fmt ", &fmt(1, 0, 16_000, 16)), pcm()])), WavError::NoChannels);
        assert_eq!(layout_error(&riff(&[chunk(b"fmt ", &fmt(1, 1, 0, 16)), pcm()])), WavError::ZeroSampleRate);
        assert_eq!(
            layout_error(&riff(&[chunk(b"fmt ", &fmt(1, 1, 16_000, 12)), pcm()])),
            WavError::UnsupportedEncoding { format: 1, bits: 12 }
        );
        assert_eq!(
            layout_error(&riff(&[chunk(b"fmt ", &fmt(3, 1, 16_000, 16)), pcm()])),
            WavError::UnsupportedEncoding { format: 3, bits: 16 }
        );
        assert_eq!(
            layout_error(&riff(&[chunk(b"fmt ", &fmt(6, 1, 8_000, 8)), pcm()])),
            WavError::UnsupportedEncoding { format: 6, bits: 8 }
        );
        assert_eq!(layout_error(&riff(&[chunk(b"fmt ", &[1, 0, 1, 0]), pcm()])), WavError::TruncatedFmt);
        assert_eq!(layout_error(&riff(&[pcm()])), WavError::MissingFmt);
        assert_eq!(layout_error(&riff(&[chunk(b"fmt ", &fmt(1, 1, 16_000, 16))])), WavError::MissingData);
        // A chunk claiming 4 GiB ends the walk without overflowing.
        let mut huge = b"LIST".to_vec();
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(layout_error(&riff(&[huge, chunk(b"fmt ", &fmt(1, 1, 16_000, 16)), pcm()])), WavError::MissingFmt);
        let many: Vec<Vec<u8>> = (0..=MAX_CHUNKS).map(|_| chunk(b"JUNK", &[])).collect();
        assert_eq!(layout_error(&riff(&many)), WavError::TooManyChunks);
    }

    #[test]
    fn whole_file_reads_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        // 8-bit mono, interrupted header, sparse audio one sample over the limit.
        let p = write(&dir, "long.wav", &riff(&[chunk(b"fmt ", &fmt(1, 1, 16_000, 8)), data(0, &[])]));
        let file = OpenOptions::new().write(true).open(&p).unwrap();
        file.set_len(std::fs::metadata(&p).unwrap().len() + MAX_FULL_READ_SAMPLES + 1).unwrap();
        let err = load_mono_16k(&p).unwrap_err();
        assert_eq!(
            err.downcast_ref::<WavError>(),
            Some(&WavError::TooLong { samples: MAX_FULL_READ_SAMPLES + 1, limit: MAX_FULL_READ_SAMPLES })
        );
        // The excerpt reader still opens it and reads a window.
        let mut r = WavClipReader::open(&p).unwrap();
        assert_eq!(r.read(1_000..1_100).unwrap(), vec![-1.0; 100]);
    }
}
