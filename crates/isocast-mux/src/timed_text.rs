//! Add standard tx3g timed-text subtitle tracks to finished MOV/MP4 files.
//!
//! The recording writers produce plain movies (ftyp + media + moov). This
//! module rewrites a finished file once after recording: it copies every
//! top-level box except the old moov to a temporary file, updates any chunk
//! offsets if the old moov sat before the media, appends one mdat with the
//! cue samples and a new moov that carries the original tracks plus one
//! timed-text track per requested language. Empty tx3g samples cover gaps
//! so the text track has a continuous sample timeline starting at zero.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

const MOVIE_TIMESCALE_FALLBACK: u32 = 48_000;
const TEXT_TIMESCALE: u32 = 1_000;
const MAX_TRACKS: usize = 64;

/// One subtitle language to embed as a timed-text track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedTextTrack {
    /// Language tag such as `en`, `id`, `eng` or `ind`.
    pub language: String,
    /// Non-overlapping cues in take-local milliseconds: start, end, text.
    pub cues: Vec<(u64, u64, String)>,
}

impl TimedTextTrack {
    fn sample_plan(&self) -> Vec<(u32, Vec<u8>)> {
        let mut cues: Vec<(u64, u64, &str)> = self
            .cues
            .iter()
            .filter(|(start, end, text)| end > start && !text.trim().is_empty())
            .map(|(start, end, text)| (*start, *end, text.as_str()))
            .collect();
        cues.sort_by_key(|(start, ..)| *start);
        // Keep the track's samples non-overlapping even if a caller passes
        // overlapping cues: clip the earlier cue at the next start.
        let mut clipped: Vec<(u64, u64, &str)> = Vec::new();
        for (start, end, text) in cues {
            if let Some((prev_start, prev_end, _)) = clipped.last_mut()
                && start < *prev_end
            {
                if start <= *prev_start {
                    continue;
                }
                *prev_end = start;
            }
            if end > start {
                clipped.push((start, end, text));
            }
        }
        let mut samples = Vec::new();
        let mut cursor = 0u64;
        for (start, end, text) in clipped {
            if start > cursor {
                let gap = u32::try_from(start - cursor).unwrap_or(u32::MAX);
                samples.push((gap, vec![0, 0]));
                cursor = start;
            }
            let duration = u32::try_from(end - cursor).unwrap_or(u32::MAX);
            if duration == 0 {
                continue;
            }
            let mut len = text.len().min(u16::MAX as usize);
            while len > 0 && !text.is_char_boundary(len) {
                len -= 1;
            }
            let bytes = &text.as_bytes()[..len];
            let mut payload = Vec::with_capacity(2 + bytes.len());
            payload.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            payload.extend_from_slice(bytes);
            samples.push((duration, payload));
            cursor = end;
        }
        samples
    }
}

/// Embed `tracks` into a finished `.mov` or `.mp4` file, atomically
/// replacing it. Returns the language tags actually added (existing timed
/// text tracks with the same language are kept and skipped).
pub fn embed_timed_text_tracks(path: &Path, tracks: &[TimedTextTrack]) -> Result<Vec<String>> {
    let expected = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            e.eq_ignore_ascii_case("mov")
                || e.eq_ignore_ascii_case("mp4")
                || e.eq_ignore_ascii_case("m4v")
        })
        .unwrap_or(false);
    if !expected {
        bail!("{} is not a MOV, MP4 or M4V file", path.display());
    }
    let mut source = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let len = source.metadata()?.len();
    let top = scan_top(&mut source, len)?;
    let Some(moov_box) = top.iter().find(|b| &b.kind == b"moov") else {
        bail!("{} has no moov box", path.display());
    };
    let moov_bytes = read_range(&mut source, moov_box.start, moov_box.size)?;
    let moov_body = box_body(&moov_bytes)?;
    let children = child_ranges(moov_body)?;
    let mvhd_range = children
        .iter()
        .find(|(kind, _, _)| kind == b"mvhd")
        .map(|(_, start, end)| (*start, *end))
        .context("moov has no mvhd box")?;
    let existing_traks: Vec<(usize, usize)> = children
        .iter()
        .filter(|(kind, _, _)| kind == b"trak")
        .map(|(_, start, end)| (*start, *end))
        .collect();
    if top.len() > MAX_TRACKS || existing_traks.len() >= MAX_TRACKS {
        bail!("too many tracks to add timed text");
    }
    let mut max_track_id = 0u32;
    let mut existing_text_languages = Vec::new();
    for &(start, end) in &existing_traks {
        let trak = &moov_body[start..end];
        if let Some(id) = track_id(trak) {
            max_track_id = max_track_id.max(id);
        }
        if let Some(language) = text_track_language(trak) {
            existing_text_languages.push(language);
        }
    }
    let mut planned = Vec::new();
    for track in tracks {
        let language = iso639_2(&track.language);
        if existing_text_languages.contains(&language)
            || planned
                .iter()
                .any(|(_, iso, _, _): &(String, String, _, String)| *iso == language)
        {
            continue;
        }
        let samples = track.sample_plan();
        if samples.is_empty() {
            continue;
        }
        planned.push((
            track.language.clone(),
            language,
            samples,
            track.language.clone(),
        ));
    }
    if planned.is_empty() {
        return Ok(Vec::new());
    }
    let (movie_timescale, movie_duration, next_track_id, created) =
        read_mvhd(&moov_body[mvhd_range.0..mvhd_range.1])?;
    let movie_timescale = if movie_timescale == 0 {
        MOVIE_TIMESCALE_FALLBACK
    } else {
        movie_timescale
    };
    let next_id = next_track_id.max(max_track_id.saturating_add(1)).max(1);

    // Build the combined timed-text mdat payload and per-track sample sizes.
    let mut payload = Vec::new();
    let mut track_meta = Vec::new();
    for (_, iso, samples, raw_lang) in &planned {
        let mut offsets = Vec::with_capacity(samples.len());
        let total: u64 = samples.iter().map(|(_, data)| data.len() as u64).sum();
        ensure!(samples.len() <= 100_000, "too many subtitle cues");
        let mut index = payload.len() as u64;
        for (duration, data) in samples {
            ensure!(
                !data.is_empty() && data.len() <= u32::MAX as usize,
                "invalid timed text sample"
            );
            offsets.push((index, *duration, data.len() as u32));
            payload.extend_from_slice(data);
            index += data.len() as u64;
        }
        let track_duration: u64 = samples.iter().map(|(d, _)| u64::from(*d)).sum();
        track_meta.push((
            iso.clone(),
            raw_lang.clone(),
            offsets,
            track_duration,
            total,
        ));
    }
    if payload.len() > i64::MAX as usize {
        bail!("timed text payload is too large");
    }

    let temp = temp_path(path);
    let _ = fs::remove_file(&temp);
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .with_context(|| format!("creating {}", temp.display()))?;
    let mov = container_is_mov(&top, &mut source)?;
    let result = (|| -> Result<Vec<String>> {
        // Copy every top-level box except moov, remembering the mapping from
        // original offsets to new offsets for chunk-offset adjustment.
        let mut mapping = Vec::new();
        let mut position = 0u64;
        for b in &top {
            if &b.kind == b"moov" {
                continue;
            }
            copy_range(&mut source, b.start, b.size, &mut out)?;
            mapping.push((b.start, b.start + b.size, position));
            position += b.size;
        }
        let map_offset = |old: u64| -> Result<u64> {
            for &(start, end, new_start) in &mapping {
                if old >= start && old < end {
                    return Ok(new_start + (old - start));
                }
            }
            bail!("chunk offset {old} is outside the copied media boxes")
        };

        let mdat_start = position;
        let mdat_header_len = if payload.len() + 8 <= u32::MAX as usize {
            8u64
        } else {
            16u64
        };
        write_mdat_header(&mut out, payload.len())?;
        out.write_all(&payload)?;
        let payload_start = mdat_start + mdat_header_len;

        // Rebuild moov: patch mvhd duration/next id, adjust existing trak
        // chunk offsets, then append the new timed-text tracks.
        let mut new_body = Vec::with_capacity(moov_bytes.len() + payload.len().min(1 << 20));
        let mut added_ids = Vec::new();
        let mut id = next_id;
        let mut updated_duration = movie_duration;
        let mut new_traks = Vec::new();
        for (iso, raw_lang, offsets, track_duration, _total) in &track_meta {
            let movie_track_duration = track_duration
                .checked_mul(u64::from(movie_timescale))
                .map(|n| n.div_ceil(1000))
                .context("subtitle track duration overflow")?;
            updated_duration = updated_duration.max(movie_track_duration);
            let sample_entry = tx3g_sample_entry();
            let trak = build_trak(&TrakInput {
                id,
                mov,
                created,
                movie_duration: movie_track_duration,
                language: iso,
                sample_entry: &sample_entry,
                payload_start,
                samples: offsets,
            })?;
            id = id.checked_add(1).context("track id overflow")?;
            new_traks.push(trak);
            added_ids.push(raw_lang.clone());
        }
        let last_trak = children.iter().rposition(|(kind, _, _)| kind == b"trak");
        let mvhd_index = children.iter().position(|(kind, _, _)| kind == b"mvhd");
        for (index, (kind, start, end)) in children.iter().enumerate() {
            if kind == b"mvhd" {
                let mut updated = moov_body[*start..*end].to_vec();
                patch_mvhd(&mut updated, updated_duration, id)?;
                new_body.extend_from_slice(&updated);
            } else if kind == b"trak" {
                let mut updated = moov_body[*start..*end].to_vec();
                adjust_trak_offsets(&mut updated, &map_offset)?;
                new_body.extend_from_slice(&updated);
            } else {
                new_body.extend_from_slice(&moov_body[*start..*end]);
            }
            let insert_after = last_trak
                .map_or(index == mvhd_index.unwrap_or(usize::MAX), |last| {
                    index == last
                });
            if insert_after {
                for trak in &new_traks {
                    new_body.extend_from_slice(trak);
                }
            }
        }
        let moov = boxed(b"moov", &new_body);
        out.write_all(&moov)?;
        out.sync_all()?;
        Ok(added_ids)
    })();
    drop(out);
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return result;
    }
    let permissions = source.metadata().ok().map(|m| m.permissions());
    if let Some(permissions) = permissions {
        let _ = fs::set_permissions(&temp, permissions);
    }
    drop(source);
    fs::rename(&temp, path).with_context(|| format!("replacing {}", path.display()))?;
    result
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "movie".into());
    path.with_file_name(format!(".{name}.timed-text.part"))
}

struct TopBox {
    kind: [u8; 4],
    start: u64,
    size: u64,
}

fn scan_top(file: &mut File, len: u64) -> Result<Vec<TopBox>> {
    let mut out = Vec::new();
    let mut at = 0u64;
    while at < len {
        if len - at < 8 {
            bail!("trailing bytes after the last top-level box");
        }
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0u8; 8];
        file.read_exact(&mut head)?;
        let size32 = u32::from_be_bytes(head[..4].try_into().unwrap());
        let kind: [u8; 4] = head[4..8].try_into().unwrap();
        let (size, header) = match size32 {
            0 => (len - at, 8u64),
            1 => {
                let mut large = [0u8; 8];
                file.read_exact(&mut large)?;
                (u64::from_be_bytes(large), 16u64)
            }
            n => (u64::from(n), 8u64),
        };
        ensure!(
            size >= header,
            "box {} is shorter than its header",
            String::from_utf8_lossy(&kind)
        );
        ensure!(
            at.checked_add(size).is_some_and(|end| end <= len),
            "box {} extends past the file",
            String::from_utf8_lossy(&kind)
        );
        out.push(TopBox {
            kind,
            start: at,
            size,
        });
        at += size;
    }
    ensure!(!out.is_empty(), "file has no top-level boxes");
    Ok(out)
}

fn read_range(file: &mut File, start: u64, size: u64) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; usize::try_from(size).context("box is too large to read")?];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn copy_range(file: &mut File, start: u64, size: u64, out: &mut File) -> Result<()> {
    file.seek(SeekFrom::Start(start))?;
    let mut limited = file.take(size);
    std::io::copy(&mut limited, out)?;
    Ok(())
}

fn box_body(raw: &[u8]) -> Result<&[u8]> {
    ensure!(raw.len() >= 8, "short box");
    let size32 = u32::from_be_bytes(raw[..4].try_into().unwrap());
    let header = if size32 == 1 {
        ensure!(raw.len() >= 16, "short large box header");
        16
    } else {
        8
    };
    Ok(&raw[header..])
}

fn child_ranges(data: &[u8]) -> Result<Vec<([u8; 4], usize, usize)>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        ensure!(data.len() - at >= 8, "truncated child box");
        let size32 = u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
        let kind: [u8; 4] = data[at + 4..at + 8].try_into().unwrap();
        let (size, header) = if size32 == 1 {
            ensure!(data.len() - at >= 16, "truncated large child box");
            let large = u64::from_be_bytes(data[at + 8..at + 16].try_into().unwrap());
            (usize::try_from(large).context("large box too big")?, 16)
        } else if size32 == 0 {
            (data.len() - at, 8)
        } else {
            (size32 as usize, 8)
        };
        ensure!(
            size >= header && at + size <= data.len(),
            "invalid child box size"
        );
        out.push((kind, at, at + size));
        at += size;
    }
    Ok(out)
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let size = 8 + body.len();
    if size <= u32::MAX as usize {
        let mut out = Vec::with_capacity(size);
        out.extend_from_slice(&(size as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    } else {
        let mut out = Vec::with_capacity(16 + body.len());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(&(size as u64 + 8).to_be_bytes());
        out.extend_from_slice(body);
        out
    }
}

fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + body.len());
    payload.push(version);
    payload.extend_from_slice(&flags.to_be_bytes()[1..]);
    payload.extend_from_slice(body);
    boxed(kind, &payload)
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(
        data.get(at..at + 2)
            .context("short u16")?
            .try_into()
            .unwrap(),
    ))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(
        data.get(at..at + 4)
            .context("short u32")?
            .try_into()
            .unwrap(),
    ))
}

fn u64_at(data: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(
        data.get(at..at + 8)
            .context("short u64")?
            .try_into()
            .unwrap(),
    ))
}

fn write_mdat_header(out: &mut File, payload_len: usize) -> Result<()> {
    if payload_len + 8 <= u32::MAX as usize {
        out.write_all(&((payload_len + 8) as u32).to_be_bytes())?;
        out.write_all(b"mdat")?;
    } else {
        out.write_all(&1u32.to_be_bytes())?;
        out.write_all(b"mdat")?;
        out.write_all(&(payload_len as u64 + 16).to_be_bytes())?;
    }
    Ok(())
}

fn read_mvhd(raw: &[u8]) -> Result<(u32, u64, u32, u64)> {
    ensure!(raw.len() >= 108 && &raw[4..8] == b"mvhd", "invalid mvhd");
    let version = raw[8];
    match version {
        0 => {
            ensure!(raw.len() >= 108, "short mvhd version 0");
            let created = u64::from(u32_at(raw, 12)?);
            let timescale = u32_at(raw, 20)?;
            let duration = u64::from(u32_at(raw, 24)?);
            let next = u32_at(raw, 104)?;
            Ok((timescale, duration, next, created))
        }
        1 => {
            ensure!(raw.len() >= 120, "short mvhd version 1");
            let created = u64_at(raw, 12)?;
            let timescale = u32_at(raw, 28)?;
            let duration = u64_at(raw, 32)?;
            let next = u32_at(raw, 116)?;
            Ok((timescale, duration, next, created))
        }
        _ => bail!("unsupported mvhd version {version}"),
    }
}

fn patch_mvhd(raw: &mut [u8], duration: u64, next_track_id: u32) -> Result<()> {
    match raw[8] {
        0 => {
            let capped = duration.min(u64::from(u32::MAX));
            raw[24..28].copy_from_slice(&(capped as u32).to_be_bytes());
            raw[104..108].copy_from_slice(&next_track_id.to_be_bytes());
        }
        1 => {
            raw[32..40].copy_from_slice(&duration.to_be_bytes());
            raw[116..120].copy_from_slice(&next_track_id.to_be_bytes());
        }
        v => bail!("unsupported mvhd version {v}"),
    }
    Ok(())
}

fn track_id(trak: &[u8]) -> Option<u32> {
    let body = box_body(trak).ok()?;
    let children = child_ranges(body).ok()?;
    let (_, start, end) = children.into_iter().find(|(k, _, _)| *k == *b"tkhd")?;
    let tkhd = &body[start..end];
    let version = *tkhd.get(8)?;
    let at = match version {
        0 => 20,
        1 => 28,
        _ => return None,
    };
    u32_at(tkhd, at).ok()
}

fn text_track_language(trak: &[u8]) -> Option<String> {
    let body = box_body(trak).ok()?;
    let children = child_ranges(body).ok()?;
    let (_, mdia_start, mdia_end) = children.into_iter().find(|(k, _, _)| *k == *b"mdia")?;
    let mdia = box_body(&body[mdia_start..mdia_end]).ok()?;
    let mdia_children = child_ranges(mdia).ok()?;
    let mut is_text = false;
    let mut language = None;
    for (kind, start, end) in mdia_children {
        let raw = &mdia[start..end];
        if kind == *b"hdlr" {
            if raw.len() >= 20 {
                let handler = &raw[16..20];
                if handler == b"text" || handler == b"sbtl" || handler == b"subt" {
                    is_text = true;
                }
            }
        } else if kind == *b"mdhd" && raw.len() >= 24 {
            let version = raw[8];
            let at = if version == 1 {
                8 + 4 + 8 + 8 + 4 + 8
            } else {
                8 + 4 + 4 + 4 + 4 + 4
            };
            if let Ok(code) = u16_at(raw, at) {
                language = Some(unpack_language(code));
            }
        }
    }
    is_text.then_some(language.unwrap_or_else(|| "und".into()))
}

fn container_is_mov(top: &[TopBox], source: &mut File) -> Result<bool> {
    for b in top {
        if &b.kind == b"ftyp" && b.size >= 12 {
            let raw = read_range(source, b.start, 12)?;
            return Ok(&raw[8..12] == b"qt  ");
        }
    }
    Ok(false)
}

fn adjust_trak_offsets(trak: &mut [u8], map: &impl Fn(u64) -> Result<u64>) -> Result<()> {
    fn descend(data: &mut [u8], map: &impl Fn(u64) -> Result<u64>) -> Result<()> {
        let ranges = child_ranges(data)?;
        for (kind, start, end) in ranges {
            if kind == *b"stco" || kind == *b"co64" {
                let count = u32_from(data, start + 12)? as usize;
                let payload = &mut data[start + 16..end];
                if kind == *b"stco" {
                    ensure!(payload.len() >= count * 4, "short stco");
                    for i in 0..count {
                        let at = i * 4;
                        let old = u32::from_be_bytes(payload[at..at + 4].try_into().unwrap());
                        let new = map(u64::from(old))?;
                        let new = u32::try_from(new).context("stco offset overflow")?;
                        payload[at..at + 4].copy_from_slice(&new.to_be_bytes());
                    }
                } else {
                    ensure!(payload.len() >= count * 8, "short co64");
                    for i in 0..count {
                        let at = i * 8;
                        let old = u64::from_be_bytes(payload[at..at + 8].try_into().unwrap());
                        let new = map(old)?;
                        payload[at..at + 8].copy_from_slice(&new.to_be_bytes());
                    }
                }
            } else if kind == *b"mdia" || kind == *b"minf" || kind == *b"stbl" {
                descend(&mut data[start + 8..end], map)?;
            }
        }
        Ok(())
    }
    descend(&mut trak[8..], map)
}

fn u32_from(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(
        data.get(at..at + 4)
            .context("short u32")?
            .try_into()
            .unwrap(),
    ))
}

struct TrakInput<'a> {
    id: u32,
    mov: bool,
    created: u64,
    movie_duration: u64,
    language: &'a str,
    sample_entry: &'a [u8],
    payload_start: u64,
    /// Relative payload offset, duration in milliseconds, and byte size.
    samples: &'a [(u64, u32, u32)],
}

fn build_trak(input: &TrakInput<'_>) -> Result<Vec<u8>> {
    let TrakInput {
        id,
        mov,
        created,
        movie_duration,
        language,
        sample_entry,
        payload_start,
        samples,
    } = *input;
    let mut body = Vec::new();
    let v1 = movie_duration > u64::from(u32::MAX) || created > u64::from(u32::MAX);
    body.extend(full(b"tkhd", u8::from(v1), 0xf, &{
        let mut b = Vec::new();
        if v1 {
            b.extend_from_slice(&created.to_be_bytes());
            b.extend_from_slice(&created.to_be_bytes());
        } else {
            b.extend_from_slice(&(created as u32).to_be_bytes());
            b.extend_from_slice(&(created as u32).to_be_bytes());
        }
        b.extend_from_slice(&id.to_be_bytes());
        b.extend_from_slice(&[0u8; 4]);
        if v1 {
            b.extend_from_slice(&movie_duration.to_be_bytes());
        } else {
            b.extend_from_slice(&(movie_duration as u32).to_be_bytes());
        }
        b.extend_from_slice(&[0u8; 8]);
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&[0u8; 2]);
        for matrix in [0x0001_0000i32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
            b.extend_from_slice(&matrix.to_be_bytes());
        }
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(&0u32.to_be_bytes());
        b
    }));

    let total_ms: u64 = samples.iter().map(|(_, d, _)| u64::from(*d)).sum();
    let mut mdia = Vec::new();
    let mdhd_body = {
        let mut b = Vec::new();
        b.extend_from_slice(&[0u8; 4]);
        b.extend_from_slice(&[0u8; 4]);
        b.extend_from_slice(&TEXT_TIMESCALE.to_be_bytes());
        b.extend_from_slice(&(total_ms.min(u64::from(u32::MAX)) as u32).to_be_bytes());
        b.extend_from_slice(&pack_language(language).to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b
    };
    mdia.extend(full(b"mdhd", 0, 0, &mdhd_body));
    mdia.extend(hdlr_text(mov));
    let mut minf = Vec::new();
    minf.extend(full(b"nmhd", 0, 0, &[]));
    let dref_entry = if mov {
        full(b"alis", 0, 1, &[])
    } else {
        full(b"url ", 0, 1, &[])
    };
    let mut dref = 1u32.to_be_bytes().to_vec();
    dref.extend(dref_entry);
    minf.extend(boxed(b"dinf", &full(b"dref", 0, 0, &dref)));
    minf.extend(build_stbl(sample_entry, payload_start, samples)?);
    mdia.extend(boxed(b"minf", &minf));
    body.extend(boxed(b"mdia", &mdia));
    Ok(boxed(b"trak", &body))
}

fn hdlr_text(mov: bool) -> Vec<u8> {
    let name = "SubtitleHandler";
    let mut body = Vec::new();
    if mov {
        body.extend_from_slice(b"mhlr");
        body.extend_from_slice(b"text");
        body.extend_from_slice(b"appl");
        body.extend_from_slice(&[0u8; 8]);
        body.push(name.len() as u8);
        body.extend_from_slice(name.as_bytes());
    } else {
        body.extend_from_slice(&[0u8; 4]);
        body.extend_from_slice(b"text");
        body.extend_from_slice(&[0u8; 12]);
        body.extend_from_slice(name.as_bytes());
        body.push(0);
    }
    full(b"hdlr", 0, 0, &body)
}

fn build_stbl(
    sample_entry: &[u8],
    payload_start: u64,
    samples: &[(u64, u32, u32)],
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut stsd = 1u32.to_be_bytes().to_vec();
    stsd.extend_from_slice(sample_entry);
    body.extend(full(b"stsd", 0, 0, &stsd));

    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &(_, duration, _) in samples {
        ensure!(duration > 0, "timed text sample duration must be positive");
        match runs.last_mut() {
            Some((count, last)) if *last == duration => *count += 1,
            _ => runs.push((1, duration)),
        }
    }
    let mut stts = (runs.len() as u32).to_be_bytes().to_vec();
    for (count, duration) in &runs {
        stts.extend_from_slice(&count.to_be_bytes());
        stts.extend_from_slice(&duration.to_be_bytes());
    }
    body.extend(full(b"stts", 0, 0, &stts));

    let mut stsc = 1u32.to_be_bytes().to_vec();
    stsc.extend_from_slice(&1u32.to_be_bytes());
    stsc.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    stsc.extend_from_slice(&1u32.to_be_bytes());
    body.extend(full(b"stsc", 0, 0, &stsc));

    let mut stsz = 0u32.to_be_bytes().to_vec();
    stsz.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    for (_, _, size) in samples {
        stsz.extend_from_slice(&size.to_be_bytes());
    }
    body.extend(full(b"stsz", 0, 0, &stsz));

    let offset = payload_start;
    if offset <= u64::from(u32::MAX) {
        let mut stco = 1u32.to_be_bytes().to_vec();
        stco.extend_from_slice(&(offset as u32).to_be_bytes());
        body.extend(full(b"stco", 0, 0, &stco));
    } else {
        let mut co64 = 1u32.to_be_bytes().to_vec();
        co64.extend_from_slice(&offset.to_be_bytes());
        body.extend(full(b"co64", 0, 0, &co64));
    }
    Ok(boxed(b"stbl", &body))
}

fn tx3g_sample_entry() -> Vec<u8> {
    let mut body = Vec::with_capacity(38);
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes()); // display flags
    body.push(1); // horizontal justification: center
    body.push(0xff); // vertical justification: bottom (-1)
    body.extend_from_slice(&0u32.to_be_bytes()); // background color
    body.extend_from_slice(&[0u8; 8]); // default text box
    let mut style = [0u8; 12];
    style[0..2].copy_from_slice(&0u16.to_be_bytes()); // start char
    style[2..4].copy_from_slice(&0xffffu16.to_be_bytes()); // end char
    style[4..6].copy_from_slice(&0xffffu16.to_be_bytes()); // font id
    style[6] = 0; // face style flags
    style[7] = 18; // font size
    style[8..12].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]); // white text
    body.extend_from_slice(&style);
    boxed(b"tx3g", &body)
}

fn iso639_2(language: &str) -> String {
    let lower = language.to_ascii_lowercase();
    match lower.as_str() {
        "en" | "eng" => "eng".into(),
        "id" | "ind" => "ind".into(),
        _ if lower.len() == 3 && lower.bytes().all(|b| b.is_ascii_alphabetic()) => lower,
        _ => "und".into(),
    }
}

fn pack_language(language: &str) -> u16 {
    let code = iso639_2(language);
    let bytes = code.as_bytes();
    let mut packed = 0u16;
    for &b in &bytes[..3] {
        let value = u16::from(b.to_ascii_lowercase().saturating_sub(0x60)).min(31);
        packed = (packed << 5) | value;
    }
    packed
}

fn unpack_language(packed: u16) -> String {
    if packed == 0 {
        return "und".into();
    }
    let mut out = String::new();
    for shift in [10, 5, 0] {
        let value = (packed >> shift) & 0x1f;
        if value == 0 || value > 26 {
            return "und".into();
        }
        out.push((b'a' + (value as u8) - 1) as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_pack_round_trip() {
        for code in ["eng", "ind", "und"] {
            assert_eq!(unpack_language(pack_language(code)), code);
        }
        assert_eq!(iso639_2("en"), "eng");
        assert_eq!(iso639_2("id"), "ind");
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[test]
    fn embeds_and_skips_duplicate_language_tracks() {
        use crate::mp4::{FragmentTrack, Track, TrackKind, Writer, aac_sample_entry};
        use isocast_protocol::Container;
        use std::time::SystemTime;

        let dir = std::env::temp_dir().join(format!(
            "isocast-timed-text-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("take.mov");
        let mut writer = Writer::create(&path, Container::Mov, SystemTime::now()).unwrap();
        writer
            .set_tracks(vec![Track {
                kind: TrackKind::Audio {
                    channels: 2,
                    sample_rate: 48_000,
                },
                timescale: 48_000,
                skip: 0,
                fragment_shift: 0,
                sample_entry: aac_sample_entry(Container::Mov, 2, 48_000).unwrap(),
            }])
            .unwrap();
        writer
            .write_fragment(&[FragmentTrack {
                samples: &[(1, 0, 24_000, true)],
                data: &[0],
            }])
            .unwrap();
        writer.finish().unwrap();

        let track = TimedTextTrack {
            language: "en".into(),
            cues: vec![(100, 500, "Hello".into()), (800, 1200, "World".into())],
        };
        assert_eq!(
            embed_timed_text_tracks(&path, std::slice::from_ref(&track)).unwrap(),
            vec!["en"]
        );
        let bytes = fs::read(&path).unwrap();
        assert!(contains(&bytes, b"tx3g"));
        assert!(contains(&bytes, &pack_language("eng").to_be_bytes()));
        assert!(contains(&bytes, b"Hello"));
        assert!(contains(&bytes, b"World"));
        assert!(embed_timed_text_tracks(&path, &[track]).unwrap().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sample_plan_covers_gaps_and_clips_overlaps() {
        let track = TimedTextTrack {
            language: "en".into(),
            cues: vec![
                (1000, 2000, "Hello".into()),
                (1500, 2500, "overlap".into()),
                (3000, 4000, "World".into()),
            ],
        };
        let samples = track.sample_plan();
        assert_eq!(samples[0], (1000, vec![0, 0]));
        let first = &samples[1];
        assert_eq!(first.0, 500);
        assert_eq!(&first.1[..2], &(5u16).to_be_bytes());
        assert_eq!(&samples[samples.len() - 1].1[2..], b"World");
    }
}
