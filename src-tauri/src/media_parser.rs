//! Bounded, content-authoritative media container parsing.
//!
//! These parsers are deliberately only format facts: they do not authorize a route,
//! open a file, invoke a tool, or retain attacker-controlled metadata.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerIdentity {
    Gif,
    Aiff,
    Avi,
    M4a,
    Mp4,
    QuickTime,
    Matroska,
    Webm,
    Mp3,
    Wav,
    Flac,
    Ogg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaParseError {
    TooLarge,
    Truncated,
    Invalid,
    Unsupported,
}

pub const MAX_SIGNATURE_BYTES: usize = 64 * 1024;
pub const MAX_GIF_BYTES: usize = 64 * 1024 * 1024;
const MAX_GIF_FRAMES: usize = 600;
const MAX_GIF_BLOCKS: usize = 16_384;
const MAX_GIF_SUBBLOCKS: usize = 65_536;
const MAX_BOXES: usize = 1_024;
const MAX_EBML_ELEMENTS: usize = 128;
const MAX_EBML_STRING: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GifLoop {
    Unspecified,
    Infinite,
    Finite(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GifFacts {
    pub width: u16,
    pub height: u16,
    pub frame_count: u16,
    pub raw_delays_cs: Vec<u16>,
    pub one_cycle_duration_ms: u64,
    pub loop_semantics: GifLoop,
    pub has_transparency: bool,
    pub total_pixels: u64,
}

/// Parses a complete GIF, with structural limits appropriate for planning facts.
pub fn parse_gif(bytes: &[u8]) -> Result<GifFacts, MediaParseError> {
    if bytes.len() > MAX_GIF_BYTES {
        return Err(MediaParseError::TooLarge);
    }
    if bytes.len() < 13 {
        return Err(MediaParseError::Truncated);
    }
    if !matches!(&bytes[..6], b"GIF87a" | b"GIF89a") {
        return Err(MediaParseError::Invalid);
    }
    let width = le16(bytes, 6)?;
    let height = le16(bytes, 8)?;
    if width == 0 || height == 0 {
        return Err(MediaParseError::Invalid);
    }
    let mut cursor = 13usize;
    let packed = bytes[10];
    if packed & 0x80 != 0 {
        cursor = advance_color_table(bytes, cursor, packed)?;
    }

    let mut frames = 0usize;
    let mut delays = Vec::new();
    let mut total_pixels = 0u64;
    let mut blocks = 0usize;
    let mut subblocks = 0usize;
    let mut pending_delay = 0u16;
    let mut pending_transparency = false;
    let mut has_transparency = false;
    let mut loop_semantics = GifLoop::Unspecified;
    let mut saw_loop_extension = false;

    loop {
        blocks = blocks.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if blocks > MAX_GIF_BLOCKS {
            return Err(MediaParseError::Unsupported);
        }
        let marker = *bytes.get(cursor).ok_or(MediaParseError::Truncated)?;
        cursor = cursor.checked_add(1).ok_or(MediaParseError::Invalid)?;
        match marker {
            0x3b => {
                if cursor != bytes.len() {
                    return Err(MediaParseError::Invalid);
                }
                if frames == 0 {
                    return Err(MediaParseError::Invalid);
                }
                let one_cycle_duration_ms = delays.iter().try_fold(0u64, |sum, delay| {
                    sum.checked_add(u64::from(*delay) * 10)
                        .ok_or(MediaParseError::Invalid)
                })?;
                return Ok(GifFacts {
                    width,
                    height,
                    frame_count: u16::try_from(frames).map_err(|_| MediaParseError::Invalid)?,
                    raw_delays_cs: delays,
                    one_cycle_duration_ms,
                    loop_semantics,
                    has_transparency,
                    total_pixels,
                });
            }
            0x2c => {
                let descriptor = take(bytes, cursor, 9)?;
                cursor = cursor.checked_add(9).ok_or(MediaParseError::Invalid)?;
                let image_left = u16::from_le_bytes([descriptor[0], descriptor[1]]);
                let image_top = u16::from_le_bytes([descriptor[2], descriptor[3]]);
                let image_width = u16::from_le_bytes([descriptor[4], descriptor[5]]);
                let image_height = u16::from_le_bytes([descriptor[6], descriptor[7]]);
                if image_width == 0 || image_height == 0 {
                    return Err(MediaParseError::Invalid);
                }
                if u32::from(image_left)
                    .checked_add(u32::from(image_width))
                    .ok_or(MediaParseError::Invalid)?
                    > u32::from(width)
                    || u32::from(image_top)
                        .checked_add(u32::from(image_height))
                        .ok_or(MediaParseError::Invalid)?
                        > u32::from(height)
                {
                    return Err(MediaParseError::Invalid);
                }
                if descriptor[8] & 0x80 != 0 {
                    cursor = advance_color_table(bytes, cursor, descriptor[8])?;
                }
                let min_code_size = *bytes.get(cursor).ok_or(MediaParseError::Truncated)?;
                if !(2..=8).contains(&min_code_size) {
                    return Err(MediaParseError::Invalid);
                }
                cursor = cursor.checked_add(1).ok_or(MediaParseError::Invalid)?;
                cursor = skip_subblocks(bytes, cursor, &mut subblocks)?;
                frames = frames.checked_add(1).ok_or(MediaParseError::Invalid)?;
                if frames > MAX_GIF_FRAMES {
                    return Err(MediaParseError::Unsupported);
                }
                total_pixels = total_pixels
                    .checked_add(u64::from(image_width) * u64::from(image_height))
                    .ok_or(MediaParseError::Invalid)?;
                delays.push(pending_delay);
                has_transparency |= pending_transparency;
                pending_delay = 0;
                pending_transparency = false;
            }
            0x21 => {
                let label = *bytes.get(cursor).ok_or(MediaParseError::Truncated)?;
                cursor = cursor.checked_add(1).ok_or(MediaParseError::Invalid)?;
                match label {
                    0xf9 => {
                        if *bytes.get(cursor).ok_or(MediaParseError::Truncated)? != 4 {
                            return Err(MediaParseError::Invalid);
                        }
                        let data = take(
                            bytes,
                            cursor.checked_add(1).ok_or(MediaParseError::Invalid)?,
                            4,
                        )?;
                        cursor = cursor.checked_add(5).ok_or(MediaParseError::Invalid)?;
                        if *bytes.get(cursor).ok_or(MediaParseError::Truncated)? != 0 {
                            return Err(MediaParseError::Invalid);
                        }
                        cursor = cursor.checked_add(1).ok_or(MediaParseError::Invalid)?;
                        pending_delay = u16::from_le_bytes([data[1], data[2]]);
                        pending_transparency = data[0] & 1 != 0;
                    }
                    0xff => {
                        if *bytes.get(cursor).ok_or(MediaParseError::Truncated)? != 11 {
                            return Err(MediaParseError::Invalid);
                        }
                        let app = take(
                            bytes,
                            cursor.checked_add(1).ok_or(MediaParseError::Invalid)?,
                            11,
                        )?;
                        cursor = cursor.checked_add(12).ok_or(MediaParseError::Invalid)?;
                        let (next, payload, payload_blocks) =
                            read_subblocks(bytes, cursor, &mut subblocks)?;
                        cursor = next;
                        if app == b"NETSCAPE2.0" || app == b"ANIMEXTS1.0" {
                            if saw_loop_extension
                                || payload_blocks != 1
                                || payload.len() != 3
                                || payload[0] != 1
                            {
                                return Err(MediaParseError::Invalid);
                            }
                            saw_loop_extension = true;
                            let count = u16::from_le_bytes([payload[1], payload[2]]);
                            loop_semantics = if count == 0 {
                                GifLoop::Infinite
                            } else {
                                GifLoop::Finite(count)
                            };
                        }
                    }
                    0x01 => {
                        if *bytes.get(cursor).ok_or(MediaParseError::Truncated)? != 12 {
                            return Err(MediaParseError::Invalid);
                        }
                        cursor = cursor.checked_add(13).ok_or(MediaParseError::Invalid)?;
                        cursor = skip_subblocks(bytes, cursor, &mut subblocks)?;
                    }
                    0xfe => cursor = skip_subblocks(bytes, cursor, &mut subblocks)?,
                    _ => return Err(MediaParseError::Invalid),
                }
            }
            _ => return Err(MediaParseError::Invalid),
        }
    }
}

/// Parses a bounded prefix using the authoritative total length supplied by the caller.
///
/// `prefix` must start at offset zero and is deliberately never supplemented by a
/// file read here.  This prevents a declared container length from being confused
/// with the size of a convenient signature buffer.
pub fn parse_container_prefix(
    prefix: &[u8],
    total_length: u64,
) -> Result<ContainerIdentity, MediaParseError> {
    if prefix.is_empty()
        || prefix.len() > MAX_SIGNATURE_BYTES
        || (prefix.len() as u64) > total_length
    {
        return Err(MediaParseError::Invalid);
    }
    let bytes = prefix;
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Ok(ContainerIdentity::Gif);
    }
    if bytes.starts_with(b"FORM") {
        return form_identity(bytes, total_length);
    }
    if bytes.starts_with(b"RIFF") {
        return riff_identity(bytes, total_length);
    }
    if bytes.starts_with(b"fLaC") {
        return flac_identity(bytes);
    }
    if bytes.starts_with(b"OggS") {
        return ogg_identity(bytes);
    }
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return ebml_identity(bytes);
    }
    if bytes.starts_with(b"ID3") || bytes.first() == Some(&0xff) {
        return mp3_identity(bytes);
    }
    if bytes.len() >= 8 {
        return iso_identity(bytes, total_length);
    }
    Err(MediaParseError::Invalid)
}

/// Full-buffer compatibility wrapper. Production callers should supply their
/// independently known total length to [`parse_container_prefix`].
pub fn parse_container_identity(bytes: &[u8]) -> Result<ContainerIdentity, MediaParseError> {
    let prefix = bytes
        .get(..bytes.len().min(MAX_SIGNATURE_BYTES))
        .ok_or(MediaParseError::Invalid)?;
    parse_container_prefix(prefix, bytes.len() as u64)
}

/// Compatibility helper for callers that only need a closed yes/no identity answer.
pub fn identify(bytes: &[u8]) -> Option<ContainerIdentity> {
    parse_container_identity(bytes).ok()
}

fn form_identity(bytes: &[u8], total_length: u64) -> Result<ContainerIdentity, MediaParseError> {
    let declared = u64::from(be32(bytes, 4)?);
    let end = declared.checked_add(8).ok_or(MediaParseError::Invalid)?;
    if end != total_length || declared < 4 {
        return Err(MediaParseError::Invalid);
    }
    match take(bytes, 8, 4)? {
        b"AIFF" | b"AIFC" => Ok(ContainerIdentity::Aiff),
        _ => Err(MediaParseError::Invalid),
    }
}

fn riff_identity(bytes: &[u8], total_length: u64) -> Result<ContainerIdentity, MediaParseError> {
    let declared = u64::from(le32(bytes, 4)?);
    let end = declared.checked_add(8).ok_or(MediaParseError::Invalid)?;
    if end != total_length || declared < 4 {
        return Err(MediaParseError::Invalid);
    }
    match take(bytes, 8, 4)? {
        b"AVI " => Ok(ContainerIdentity::Avi),
        b"WAVE" => Ok(ContainerIdentity::Wav),
        _ => Err(MediaParseError::Invalid),
    }
}

fn flac_identity(bytes: &[u8]) -> Result<ContainerIdentity, MediaParseError> {
    let header = take(bytes, 4, 4)?;
    if header[0] & 0x7f != 0 || header[1..] != [0, 0, 34] {
        return Err(MediaParseError::Invalid);
    }
    take(bytes, 8, 34)?;
    Ok(ContainerIdentity::Flac)
}

fn ogg_identity(bytes: &[u8]) -> Result<ContainerIdentity, MediaParseError> {
    let header = take(bytes, 0, 27)?;
    if header[4] != 0 {
        return Err(MediaParseError::Invalid);
    }
    let segment_count = usize::from(header[26]);
    let segments = take(bytes, 27, segment_count)?;
    let body = segments.iter().try_fold(0usize, |sum, value| {
        sum.checked_add(usize::from(*value))
            .ok_or(MediaParseError::Invalid)
    })?;
    take(
        bytes,
        27usize
            .checked_add(segment_count)
            .ok_or(MediaParseError::Invalid)?,
        body,
    )?;
    Ok(ContainerIdentity::Ogg)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IsoClass {
    M4a,
    Mp4,
    QuickTime,
}

fn iso_identity(bytes: &[u8], total_length: u64) -> Result<ContainerIdentity, MediaParseError> {
    let mut cursor = 0usize;
    let mut boxes = 0usize;
    let mut identity = None;
    while cursor < bytes.len() {
        boxes = boxes.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if boxes > MAX_BOXES {
            return Err(MediaParseError::Unsupported);
        }
        if bytes
            .len()
            .checked_sub(cursor)
            .ok_or(MediaParseError::Invalid)?
            < 8
        {
            return Err(MediaParseError::Truncated);
        }
        let size32 = be32(bytes, cursor)?;
        let kind = take(
            bytes,
            cursor.checked_add(4).ok_or(MediaParseError::Invalid)?,
            4,
        )?;
        let (header_size, size) = if size32 == 1 {
            let size = be64(
                bytes,
                cursor.checked_add(8).ok_or(MediaParseError::Invalid)?,
            )?;
            (16usize, size)
        } else if size32 == 0 {
            (
                8usize,
                total_length
                    .checked_sub(cursor as u64)
                    .ok_or(MediaParseError::Invalid)?,
            )
        } else {
            (8usize, u64::from(size32))
        };
        if size < header_size as u64 {
            return Err(MediaParseError::Invalid);
        }
        let end = (cursor as u64)
            .checked_add(size)
            .ok_or(MediaParseError::Invalid)?;
        if end > total_length {
            return Err(MediaParseError::Invalid);
        }
        if kind == b"ftyp" {
            if identity.is_some() {
                return Err(MediaParseError::Invalid);
            }
            let size = usize::try_from(size).map_err(|_| MediaParseError::Invalid)?;
            if size < header_size + 8 || (size - header_size - 8) % 4 != 0 {
                return Err(MediaParseError::Invalid);
            }
            let payload = take(bytes, cursor + header_size, size - header_size)?;
            identity = Some(iso_ftyp_class(payload)?);
        }
        let end = usize::try_from(end).map_err(|_| MediaParseError::Invalid)?;
        if end > bytes.len() {
            return identity.ok_or(MediaParseError::Truncated);
        }
        cursor = end;
    }
    match identity {
        Some(identity) if cursor as u64 == total_length => Ok(identity),
        Some(_) => Err(MediaParseError::Truncated),
        None => Err(MediaParseError::Invalid),
    }
}

fn iso_ftyp_class(payload: &[u8]) -> Result<ContainerIdentity, MediaParseError> {
    let major = iso_brand_class(&payload[..4]).ok_or(MediaParseError::Invalid)?;
    for brand in payload[8..].chunks_exact(4) {
        if let Some(specific) = iso_specific_compatible_class(brand) {
            if specific != major {
                return Err(MediaParseError::Invalid);
            }
        }
    }
    Ok(match major {
        IsoClass::M4a => ContainerIdentity::M4a,
        IsoClass::Mp4 => ContainerIdentity::Mp4,
        IsoClass::QuickTime => ContainerIdentity::QuickTime,
    })
}

fn iso_brand_class(brand: &[u8]) -> Option<IsoClass> {
    match brand {
        b"M4A " | b"M4B " => Some(IsoClass::M4a),
        b"qt  " => Some(IsoClass::QuickTime),
        b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" => Some(IsoClass::Mp4),
        _ => None,
    }
}

fn iso_specific_compatible_class(brand: &[u8]) -> Option<IsoClass> {
    match brand {
        b"M4A " | b"M4B " => Some(IsoClass::M4a),
        b"qt  " => Some(IsoClass::QuickTime),
        b"avc1" => Some(IsoClass::Mp4),
        _ => None,
    }
}

fn ebml_identity(bytes: &[u8]) -> Result<ContainerIdentity, MediaParseError> {
    if take(bytes, 0, 4)? != [0x1a, 0x45, 0xdf, 0xa3] {
        return Err(MediaParseError::Invalid);
    }
    let (header_size, size_len) = ebml_vint(bytes, 4)?;
    let content_start = 4usize
        .checked_add(size_len)
        .ok_or(MediaParseError::Invalid)?;
    let content_end = content_start
        .checked_add(header_size)
        .ok_or(MediaParseError::Invalid)?;
    if content_end > bytes.len() {
        return Err(MediaParseError::Truncated);
    }
    let mut cursor = content_start;
    let mut count = 0usize;
    let mut doctype = None;
    while cursor < content_end {
        count = count.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if count > MAX_EBML_ELEMENTS {
            return Err(MediaParseError::Unsupported);
        }
        let (id, id_len) = ebml_id(bytes, cursor)?;
        cursor = cursor.checked_add(id_len).ok_or(MediaParseError::Invalid)?;
        let (size, size_len) = ebml_vint(bytes, cursor)?;
        cursor = cursor
            .checked_add(size_len)
            .ok_or(MediaParseError::Invalid)?;
        let end = cursor.checked_add(size).ok_or(MediaParseError::Invalid)?;
        if end > content_end {
            return Err(MediaParseError::Truncated);
        }
        if id == 0x4282 {
            if doctype.is_some() || size == 0 || size > MAX_EBML_STRING {
                return Err(MediaParseError::Invalid);
            }
            doctype = Some(take(bytes, cursor, size)?);
        }
        cursor = end;
    }
    match doctype {
        Some(b"matroska") => Ok(ContainerIdentity::Matroska),
        Some(b"webm") => Ok(ContainerIdentity::Webm),
        _ => Err(MediaParseError::Invalid),
    }
}

fn mp3_identity(bytes: &[u8]) -> Result<ContainerIdentity, MediaParseError> {
    let mut start = 0usize;
    if bytes.starts_with(b"ID3") {
        let header = take(bytes, 0, 10)?;
        if !(2..=4).contains(&header[3]) || header[6..10].iter().any(|part| part & 0x80 != 0) {
            return Err(MediaParseError::Invalid);
        }
        let size = header[6..10]
            .iter()
            .fold(0usize, |value, part| (value << 7) | usize::from(*part));
        start = 10usize.checked_add(size).ok_or(MediaParseError::Invalid)?;
        if header[5] & 0x10 != 0 {
            start = start.checked_add(10).ok_or(MediaParseError::Invalid)?;
        }
        if start > bytes.len() {
            return Err(MediaParseError::Truncated);
        }
    }
    if start > MAX_SIGNATURE_BYTES {
        return Err(MediaParseError::Unsupported);
    }
    let first = parse_layer_iii_frame(bytes, start)?;
    let second_start = start
        .checked_add(first.length)
        .ok_or(MediaParseError::Invalid)?;
    let second = parse_layer_iii_frame(bytes, second_start)?;
    if first.version != second.version || first.sample_rate != second.sample_rate {
        return Err(MediaParseError::Invalid);
    }
    Ok(ContainerIdentity::Mp3)
}

#[derive(Clone, Copy)]
struct LayerIiiFrame {
    version: u8,
    sample_rate: u32,
    length: usize,
}

fn parse_layer_iii_frame(bytes: &[u8], offset: usize) -> Result<LayerIiiFrame, MediaParseError> {
    let header = take(bytes, offset, 4)?;
    if header[0] != 0xff || header[1] & 0xe0 != 0xe0 {
        return Err(MediaParseError::Invalid);
    }
    let version = (header[1] >> 3) & 0x03;
    let layer = (header[1] >> 1) & 0x03;
    let bitrate = (header[2] >> 4) & 0x0f;
    let sample_rate = (header[2] >> 2) & 0x03;
    let padding = u32::from((header[2] >> 1) & 1);
    if version == 1 || layer != 1 || bitrate == 0 || bitrate == 15 || sample_rate == 3 {
        return Err(MediaParseError::Invalid);
    }
    let bitrate_kbps = match version {
        3 => [
            0u32, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ][usize::from(bitrate)],
        0 | 2 => [
            0u32, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160,
        ][usize::from(bitrate)],
        _ => return Err(MediaParseError::Invalid),
    };
    let sample_rate_hz = match (version, sample_rate) {
        (3, 0) => 44_100,
        (3, 1) => 48_000,
        (3, 2) => 32_000,
        (2, 0) => 22_050,
        (2, 1) => 24_000,
        (2, 2) => 16_000,
        (0, 0) => 11_025,
        (0, 1) => 12_000,
        (0, 2) => 8_000,
        _ => return Err(MediaParseError::Invalid),
    };
    let coefficient = if version == 3 { 144u32 } else { 72u32 };
    let frame_length = coefficient
        .checked_mul(bitrate_kbps)
        .and_then(|value| value.checked_mul(1_000))
        .ok_or(MediaParseError::Invalid)?
        .checked_div(sample_rate_hz)
        .and_then(|value| value.checked_add(padding))
        .ok_or(MediaParseError::Invalid)?;
    let length = usize::try_from(frame_length).map_err(|_| MediaParseError::Invalid)?;
    if length < 4 {
        return Err(MediaParseError::Invalid);
    }
    take(bytes, offset, length)?;
    Ok(LayerIiiFrame {
        version,
        sample_rate: sample_rate_hz,
        length,
    })
}

fn advance_color_table(bytes: &[u8], cursor: usize, packed: u8) -> Result<usize, MediaParseError> {
    let entries = 1usize
        .checked_shl(u32::from((packed & 7) + 1))
        .ok_or(MediaParseError::Invalid)?;
    let bytes_needed = entries.checked_mul(3).ok_or(MediaParseError::Invalid)?;
    take(bytes, cursor, bytes_needed)?;
    cursor
        .checked_add(bytes_needed)
        .ok_or(MediaParseError::Invalid)
}

fn skip_subblocks(
    bytes: &[u8],
    mut cursor: usize,
    count: &mut usize,
) -> Result<usize, MediaParseError> {
    loop {
        *count = count.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if *count > MAX_GIF_SUBBLOCKS {
            return Err(MediaParseError::Unsupported);
        }
        let size = usize::from(*bytes.get(cursor).ok_or(MediaParseError::Truncated)?);
        cursor = cursor.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if size == 0 {
            return Ok(cursor);
        }
        take(bytes, cursor, size)?;
        cursor = cursor.checked_add(size).ok_or(MediaParseError::Invalid)?;
    }
}

fn read_subblocks(
    bytes: &[u8],
    mut cursor: usize,
    count: &mut usize,
) -> Result<(usize, Vec<u8>, usize), MediaParseError> {
    let mut payload = Vec::new();
    let mut payload_blocks = 0usize;
    loop {
        *count = count.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if *count > MAX_GIF_SUBBLOCKS {
            return Err(MediaParseError::Unsupported);
        }
        let size = usize::from(*bytes.get(cursor).ok_or(MediaParseError::Truncated)?);
        cursor = cursor.checked_add(1).ok_or(MediaParseError::Invalid)?;
        if size == 0 {
            return Ok((cursor, payload, payload_blocks));
        }
        payload_blocks = payload_blocks
            .checked_add(1)
            .ok_or(MediaParseError::Invalid)?;
        let data = take(bytes, cursor, size)?;
        if payload
            .len()
            .checked_add(data.len())
            .ok_or(MediaParseError::Invalid)?
            > 64
        {
            return Err(MediaParseError::Unsupported);
        }
        payload.extend_from_slice(data);
        cursor = cursor.checked_add(size).ok_or(MediaParseError::Invalid)?;
    }
}

fn take(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], MediaParseError> {
    let end = offset.checked_add(length).ok_or(MediaParseError::Invalid)?;
    bytes.get(offset..end).ok_or(MediaParseError::Truncated)
}
fn le16(bytes: &[u8], offset: usize) -> Result<u16, MediaParseError> {
    Ok(u16::from_le_bytes(
        take(bytes, offset, 2)?
            .try_into()
            .map_err(|_| MediaParseError::Invalid)?,
    ))
}
fn le32(bytes: &[u8], offset: usize) -> Result<u32, MediaParseError> {
    Ok(u32::from_le_bytes(
        take(bytes, offset, 4)?
            .try_into()
            .map_err(|_| MediaParseError::Invalid)?,
    ))
}
fn be32(bytes: &[u8], offset: usize) -> Result<u32, MediaParseError> {
    Ok(u32::from_be_bytes(
        take(bytes, offset, 4)?
            .try_into()
            .map_err(|_| MediaParseError::Invalid)?,
    ))
}
fn be64(bytes: &[u8], offset: usize) -> Result<u64, MediaParseError> {
    Ok(u64::from_be_bytes(
        take(bytes, offset, 8)?
            .try_into()
            .map_err(|_| MediaParseError::Invalid)?,
    ))
}

fn ebml_vint(bytes: &[u8], offset: usize) -> Result<(usize, usize), MediaParseError> {
    let first = *bytes.get(offset).ok_or(MediaParseError::Truncated)?;
    let length = (first.leading_zeros() as usize)
        .checked_add(1)
        .ok_or(MediaParseError::Invalid)?;
    if length > 8 {
        return Err(MediaParseError::Invalid);
    }
    let raw = take(bytes, offset, length)?;
    let mut value = usize::from(first & ((1u8 << (8 - length)) - 1));
    for byte in &raw[1..] {
        value = value.checked_shl(8).ok_or(MediaParseError::Invalid)? | usize::from(*byte);
    }
    let unknown = (1usize
        .checked_shl((7 * length) as u32)
        .ok_or(MediaParseError::Invalid)?)
    .checked_sub(1)
    .ok_or(MediaParseError::Invalid)?;
    if value == unknown {
        return Err(MediaParseError::Invalid);
    }
    Ok((value, length))
}

fn ebml_id(bytes: &[u8], offset: usize) -> Result<(u32, usize), MediaParseError> {
    let first = *bytes.get(offset).ok_or(MediaParseError::Truncated)?;
    let length = first.leading_zeros() as usize + 1;
    if length > 4 {
        return Err(MediaParseError::Invalid);
    }
    let raw = take(bytes, offset, length)?;
    let mut id = 0u32;
    for byte in raw {
        id = id.checked_shl(8).ok_or(MediaParseError::Invalid)? | u32::from(*byte);
    }
    Ok((id, length))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gif(frame: bool) -> Vec<u8> {
        let mut bytes = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
        if frame {
            bytes.extend_from_slice(b",\0\0\0\0\x01\0\x01\0\0\x02\x01\x00\0;");
        } else {
            bytes.push(b';');
        }
        bytes
    }
    #[test]
    fn gif_facts_are_structural_and_bounded() {
        let mut bytes = gif(true);
        bytes.splice(
            13..13,
            b"!\xf9\x04\x01\x05\0\0\0!\xff\x0bNETSCAPE2.0\x03\x01\0\0\0"
                .iter()
                .copied(),
        );
        let facts = parse_gif(&bytes).expect("gif");
        assert_eq!(facts.raw_delays_cs, [5]);
        assert_eq!(facts.one_cycle_duration_ms, 50);
        assert_eq!(facts.loop_semantics, GifLoop::Infinite);
        assert!(facts.has_transparency);
        assert_eq!(facts.total_pixels, 1);
        for end in 0..bytes.len() {
            assert!(parse_gif(&bytes[..end]).is_err());
        }
        assert!(parse_gif(&gif(false)).is_err());
    }
    #[test]
    fn gif_rejects_bad_structure_and_caps() {
        let mut bad = gif(true);
        bad[6] = 0;
        assert!(parse_gif(&bad).is_err());
        let mut trailing = gif(true);
        trailing.push(0);
        assert!(parse_gif(&trailing).is_err());
        let mut many = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
        for _ in 0..601 {
            many.extend_from_slice(b",\0\0\0\0\x01\0\x01\0\0\x02\x01\x00\0");
        }
        many.push(b';');
        assert_eq!(parse_gif(&many), Err(MediaParseError::Unsupported));
    }
    #[test]
    fn gif_rejects_off_canvas_images_and_accepts_the_boundary() {
        let mut boundary = gif(true);
        boundary[6] = 2;
        boundary[8] = 2;
        boundary[14] = 1;
        boundary[16] = 1;
        assert!(parse_gif(&boundary).is_ok());
        let mut off_canvas = boundary;
        off_canvas[14] = 2;
        assert_eq!(parse_gif(&off_canvas), Err(MediaParseError::Invalid));
    }
    #[test]
    fn identities_reject_magic_only_and_accept_minimal_containers() {
        assert!(identify(b"fLaC").is_none());
        assert!(identify(b"OggS").is_none());
        let mut flac = b"fLaC\0\0\0\x22".to_vec();
        flac.extend_from_slice(&[0; 34]);
        assert_eq!(identify(&flac), Some(ContainerIdentity::Flac));
        let mut ogg = vec![0; 27];
        ogg[..5].copy_from_slice(b"OggS\0");
        assert_eq!(identify(&ogg), Some(ContainerIdentity::Ogg));
        let wav = b"RIFF\x04\0\0\0WAVE";
        assert_eq!(identify(wav), Some(ContainerIdentity::Wav));
        let aiff = b"FORM\0\0\0\x04AIFF";
        assert_eq!(identify(aiff), Some(ContainerIdentity::Aiff));
    }
    #[test]
    fn total_length_identity_accepts_large_containers_without_prefix_truncation() {
        let total = 70_000u64;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&((total - 8) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        assert_eq!(
            parse_container_prefix(&wav, total),
            Ok(ContainerIdentity::Wav)
        );
        let mut avi = b"RIFF".to_vec();
        avi.extend_from_slice(&((total - 8) as u32).to_le_bytes());
        avi.extend_from_slice(b"AVI ");
        assert_eq!(
            parse_container_prefix(&avi, total),
            Ok(ContainerIdentity::Avi)
        );
        let mut aiff = b"FORM".to_vec();
        aiff.extend_from_slice(&((total - 8) as u32).to_be_bytes());
        aiff.extend_from_slice(b"AIFF");
        assert_eq!(
            parse_container_prefix(&aiff, total),
            Ok(ContainerIdentity::Aiff)
        );
        assert!(parse_container_prefix(&wav, total - 1).is_err());
        assert!(parse_container_prefix(&wav[..8], total).is_err());
        let m4a = b"\0\0\0\x14ftypM4A \0\0\0\0isom";
        let mut m4a_with_mdat = m4a.to_vec();
        m4a_with_mdat.extend_from_slice(&((total - m4a.len() as u64) as u32).to_be_bytes());
        m4a_with_mdat.extend_from_slice(b"mdat");
        assert_eq!(
            parse_container_prefix(&m4a_with_mdat, total),
            Ok(ContainerIdentity::M4a)
        );
        assert_eq!(
            parse_container_prefix(&m4a[..16], 20),
            Err(MediaParseError::Truncated)
        );
    }
    #[test]
    fn iso_requires_a_complete_next_header_when_total_extends_past_ftyp() {
        let ftyp = b"\0\0\0\x14ftypM4A \0\0\0\0isom";
        for total in (ftyp.len() as u64 + 1)..=(ftyp.len() as u64 + 7) {
            assert_eq!(
                parse_container_prefix(ftyp, total),
                Err(MediaParseError::Truncated)
            );
        }
        for partial in 1..8 {
            let mut prefix = ftyp.to_vec();
            prefix.extend(std::iter::repeat_n(0, partial));
            assert_eq!(
                parse_container_prefix(&prefix, prefix.len() as u64),
                Err(MediaParseError::Truncated)
            );
        }
        let mut extended_partial = ftyp.to_vec();
        extended_partial.extend_from_slice(b"\0\0\0\x01mdat");
        assert_eq!(
            parse_container_prefix(&extended_partial, ftyp.len() as u64 + 16),
            Err(MediaParseError::Truncated)
        );
    }
    #[test]
    fn iso_brand_classes_are_specific_without_generic_conflicts() {
        let m4a = b"\0\0\0\x14ftypM4A \0\0\0\0isom";
        assert_eq!(identify(m4a), Some(ContainerIdentity::M4a));
        let conflict = b"\0\0\0\x18ftypM4A \0\0\0\0isomqt  ";
        assert!(identify(conflict).is_none());
        let repeated = b"\0\0\0\x14ftypisom\0\0\0\0mp42\0\0\0\x14ftypisom\0\0\0\0mp42";
        assert!(identify(repeated).is_none());
    }
    #[test]
    fn iso_ebml_and_mp3_are_not_magic_scans() {
        let mp4 = b"\0\0\0\x14ftypisom\0\0\0\0mp42";
        assert_eq!(identify(mp4), Some(ContainerIdentity::Mp4));
        let ebml = b"\x1a\x45\xdf\xa3\x87\x42\x82\x84webm";
        assert_eq!(identify(ebml), Some(ContainerIdentity::Webm));
        assert!(identify(b"\x1a\x45\xdf\xa3\x81\x42").is_none());
        assert!(identify(b"ID3\x04\0\0\0\0\0\0").is_none());
    }
    fn layer_iii_frames(second: [u8; 4]) -> Vec<u8> {
        let mut bytes = vec![0; 834];
        bytes[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        bytes[417..421].copy_from_slice(&second);
        bytes
    }
    #[test]
    fn mp3_requires_two_complete_compatible_layer_iii_frames() {
        assert_eq!(
            identify(&layer_iii_frames([0xff, 0xfb, 0x90, 0])),
            Some(ContainerIdentity::Mp3)
        );
        assert!(identify(b"\xff\xfb\x90\0").is_none());
        assert!(identify(&layer_iii_frames([0xff, 0xfd, 0x90, 0])).is_none());
        assert!(identify(&layer_iii_frames([0xff, 0xfb, 0x94, 0])).is_none());
        let mut leading_junk = layer_iii_frames([0xff, 0xfb, 0x90, 0]);
        leading_junk.splice(0..0, [0u8]);
        assert!(identify(&leading_junk).is_none());
    }
}
