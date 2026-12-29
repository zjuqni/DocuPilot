//! Closed, deterministic FFmpeg planning.  This module never inspects paths or
//! executes a process: all source observations are supplied as bounded facts.

use crate::media_contract::{
    H264Preset, MediaConversionRequest, MetadataPolicy, MovMode, Mp3RateControl, PcmFormat,
    SubtitleSelection, TrackOptional, TrackRequired,
};

pub const SEALED_INPUT: &str = "<SEALED_INPUT>";
pub const PRIVATE_STAGE: &str = "<PRIVATE_STAGE>";
pub const BASE: [&str; 11] = [
    "-hide_banner",
    "-nostdin",
    "-loglevel",
    "warning",
    "-max_alloc",
    "268435456",
    "-filter_threads",
    "2",
    "-filter_complex_threads",
    "2",
    "-y",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovEligibility {
    Remuxable,
    NeedsTranscode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamType {
    Video,
    Audio,
    Subtitle,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamCodec {
    H264,
    Aac,
    Subrip,
    Ass,
    Ssa,
    Webvtt,
    MovText,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamDescriptor {
    pub global_index: u8,
    pub stream_type: StreamType,
    pub codec: StreamCodec,
}

/// Parser-owned, bounded and typed observations.  No filename, ffmpeg token,
/// URL, filter expression, or user metadata may enter the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFacts {
    pub input_size_bytes: u64,
    pub duration_ms: u64,
    pub summed_duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fps_milli: u32,
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub stream_count: u8,
    pub descriptors: Vec<StreamDescriptor>,
    pub source_loop: u16,
    pub source_delay_is_unusual: bool,
    pub source_audio_tracks: u8,
    pub source_video_tracks: u8,
    pub source_subtitle_tracks: u8,
    pub selected_subtitle_supported: bool,
    pub channel_layout_changes: bool,
    pub mov: MovEligibility,
    /// Prevalidated global facts, emitted only as fixed `key=value` tokens.
    pub metadata: MetadataFacts,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MetadataFacts([Option<String>; 6]);
impl MetadataFacts {
    pub fn from_bounded(values: [Option<String>; 6]) -> Result<Self, &'static str> {
        if values
            .iter()
            .flatten()
            .any(|v| v.is_empty() || v.len() > 256 || v.chars().any(char::is_control))
        {
            return Err("MEDIA_METADATA_INVALID");
        }
        Ok(Self(values))
    }
    fn iter(&self) -> impl Iterator<Item = &Option<String>> {
        self.0.iter()
    }
}
impl Default for MediaFacts {
    fn default() -> Self {
        Self {
            input_size_bytes: 1,
            duration_ms: 1_000,
            summed_duration_ms: 1_000,
            width: 640,
            height: 480,
            frames: 1,
            fps_milli: 30_000,
            sample_rate_hz: 48_000,
            channels: 2,
            stream_count: 2,
            descriptors: vec![
                StreamDescriptor {
                    global_index: 0,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 1,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
            ],
            source_loop: 0,
            source_delay_is_unusual: false,
            source_audio_tracks: 1,
            source_video_tracks: 1,
            source_subtitle_tracks: 0,
            selected_subtitle_supported: true,
            channel_layout_changes: false,
            mov: MovEligibility::NeedsTranscode,
            metadata: MetadataFacts::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPlan {
    pub route_id: &'static str,
    pub tokens: Vec<String>,
    pub extension: &'static str,
    pub mime: &'static str,
    pub validator: &'static str,
    pub required_capabilities: Vec<&'static str>,
    pub warnings: Vec<&'static str>,
    pub limits: PlanLimits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanLimits {
    pub probe_seconds: u32,
    pub conversion_seconds: u32,
    pub process_memory_bytes: u64,
}
fn limits_for(route: &str) -> PlanLimits {
    let gib = 1024_u64 * 1024 * 1024;
    match route {
        "gif-to-mp4" | "gif-to-webp" => PlanLimits {
            probe_seconds: 30,
            conversion_seconds: 180,
            process_memory_bytes: gib,
        },
        id if id.contains("mp3") || id == "mp3-to-wav" || id == "wav-to-flac" => PlanLimits {
            probe_seconds: 30,
            conversion_seconds: 1800,
            process_memory_bytes: gib,
        },
        _ => PlanLimits {
            probe_seconds: 60,
            conversion_seconds: 7200,
            process_memory_bytes: 2 * gib,
        },
    }
}

fn push(out: &mut Vec<String>, values: &[&str]) {
    out.extend(values.iter().map(|v| (*v).to_string()));
}
fn base_input(out: &mut Vec<String>, demuxer: &'static str) {
    base_input_with(out, demuxer, &[]);
}
fn base_input_with(out: &mut Vec<String>, demuxer: &'static str, demux_options: &[&str]) {
    push(out, &BASE);
    push(
        out,
        &[
            "-protocol_whitelist",
            "file",
            "-probesize",
            "16777216",
            "-analyzeduration",
            "10000000",
            "-threads",
            "2",
            "-f",
            demuxer,
        ],
    );
    push(out, demux_options);
    push(out, &["-i", SEALED_INPUT]);
}
fn metadata(out: &mut Vec<String>, policy: MetadataPolicy, facts: &MediaFacts) {
    push(out, &["-map_metadata", "-1", "-map_chapters", "-1"]);
    if policy == MetadataPolicy::PreserveCompatible {
        for (key, value) in ["title", "artist", "album", "date", "genre", "track"]
            .iter()
            .zip(facts.metadata.iter())
        {
            if let Some(value) = value {
                // parser bounds values; quote-less fact serialization is internal.
                out.push("-metadata".into());
                out.push(format!("{key}={value}"));
            }
        }
    }
}
fn h264(out: &mut Vec<String>, crf: u8, preset: H264Preset) {
    let preset = match preset {
        H264Preset::Veryfast => "veryfast",
        H264Preset::Medium => "medium",
        H264Preset::Slow => "slow",
    };
    push(
        out,
        &[
            "-c:v",
            "libx264",
            "-crf",
            &crf.to_string(),
            "-preset",
            preset,
            "-pix_fmt",
            "yuv420p",
            "-threads",
            "2",
        ],
    );
}
fn mp3(out: &mut Vec<String>, control: &Mp3RateControl) {
    match control {
        Mp3RateControl::Vbr { quality } => push(
            out,
            &[
                "-c:a",
                "libmp3lame",
                "-q:a",
                &quality.to_string(),
                "-threads",
                "2",
            ],
        ),
        Mp3RateControl::Cbr { bitrate_kbps } => push(
            out,
            &[
                "-c:a",
                "libmp3lame",
                "-b:a",
                &format!("{}k", bitrate(bitrate_kbps)),
                "-threads",
                "2",
            ],
        ),
    }
}
fn bitrate(value: &crate::media_contract::Mp3Bitrate) -> &'static str {
    match value {
        crate::media_contract::Mp3Bitrate::K96 => "96",
        crate::media_contract::Mp3Bitrate::K128 => "128",
        crate::media_contract::Mp3Bitrate::K160 => "160",
        crate::media_contract::Mp3Bitrate::K192 => "192",
        crate::media_contract::Mp3Bitrate::K256 => "256",
    }
}
fn avi_bitrate(value: &crate::media_contract::AviAudioBitrate) -> &'static str {
    match value {
        crate::media_contract::AviAudioBitrate::K128 => "128",
        crate::media_contract::AviAudioBitrate::K160 => "160",
        crate::media_contract::AviAudioBitrate::K192 => "192",
    }
}
fn mp4_tail(out: &mut Vec<String>, limit: &'static str) {
    push(
        out,
        &[
            "-movflags",
            "+faststart",
            "-fs",
            limit,
            "-f",
            "mp4",
            PRIVATE_STAGE,
        ],
    );
}
fn finish(out: &mut Vec<String>, limit: &'static str, format: &'static str) {
    push(out, &["-fs", limit, "-f", format, PRIVATE_STAGE]);
}
fn common_audio_warnings(w: &mut Vec<&'static str>, facts: &MediaFacts) {
    if facts.source_audio_tracks > 1 {
        w.push("MEDIA_TRACKS_DISCARDED");
    }
    if facts.source_subtitle_tracks > 0 {
        w.push("MEDIA_SUBTITLE_DROPPED");
    }
}
fn input_limit_ok(request: &MediaConversionRequest, facts: &MediaFacts) -> bool {
    match request.route_id() {
        "gif-to-mp4" | "gif-to-webp" => {
            facts.input_size_bytes <= 64 * 1024 * 1024
                && facts.duration_ms > 0
                && facts.duration_ms <= 60_000
                && facts.summed_duration_ms <= 600_000
                && facts.frames.between(&1, &600)
                && facts.width <= 2048
                && facts.height <= 2048
                && facts.width.saturating_mul(facts.height) <= 4_194_304
                && facts.stream_count <= 4
        }
        id if id.contains("mp3") || id == "mp3-to-wav" || id == "wav-to-flac" => {
            facts.input_size_bytes <= 1024 * 1024 * 1024
                && facts.duration_ms <= 14_400_000
                && (8_000..=192_000).contains(&facts.sample_rate_hz)
                && (1..=8).contains(&facts.channels)
                && facts.stream_count <= 16
        }
        _ => {
            facts.input_size_bytes <= 2 * 1024 * 1024 * 1024
                && facts.duration_ms <= 7_200_000
                && facts.width <= 4096
                && facts.height <= 2160
                && facts.width.saturating_mul(facts.height) <= 8_847_360
                && facts.frames <= 500_000
                && facts.fps_milli <= 120_000
                && facts.stream_count <= 32
        }
    }
}
trait Between {
    fn between(&self, low: &Self, high: &Self) -> bool;
}
impl Between for u32 {
    fn between(&self, low: &Self, high: &Self) -> bool {
        *self >= *low && *self <= *high
    }
}

pub fn plan(request: &MediaConversionRequest) -> Result<MediaPlan, &'static str> {
    plan_with_facts(request, &MediaFacts::default())
}
pub fn plan_with_facts(
    request: &MediaConversionRequest,
    facts: &MediaFacts,
) -> Result<MediaPlan, &'static str> {
    request.validate()?;
    if !input_limit_ok(request, facts) {
        return Err("MEDIA_INPUT_LIMIT_EXCEEDED");
    }
    let mut t = Vec::new();
    let mut w = Vec::new();
    let (extension, mime, validator, caps) = match request {
        MediaConversionRequest::GifToMp4 { options, .. } => {
            base_input_with(
                &mut t,
                "gif",
                &[
                    "-ignore_loop",
                    "1",
                    "-min_delay",
                    "2",
                    "-default_delay",
                    "10",
                    "-max_gif_delay",
                    "6000",
                ],
            );
            let ew = facts.width + facts.width % 2;
            let eh = facts.height + facts.height % 2;
            t.extend(["-filter_complex".into(), format!("color=c=0x{:02X}{:02X}{:02X}:s={ew}x{eh}:r=30:d={}[bg];[bg][0:v:0]overlay=x=(W-w)/2:y=(H-h)/2:shortest=1:format=auto,format=yuv420p[v]", options.background.r, options.background.g, options.background.b, facts.duration_ms as f64 / 1000.0), "-map".into(), "[v]".into()]);
            push(
                &mut t,
                &[
                    "-an",
                    "-sn",
                    "-dn",
                    "-t",
                    &format!("{}", facts.duration_ms as f64 / 1000.0),
                ],
            );
            h264(&mut t, options.crf, options.preset);
            metadata(&mut t, MetadataPolicy::Strip, facts);
            mp4_tail(&mut t, "536870912");
            w.push("MEDIA_LOSSY_TRANSCODE");
            if facts.source_loop != 1 {
                w.push("MEDIA_ANIMATION_LOOP_NORMALIZED");
            }
            if facts.source_delay_is_unusual {
                w.push("MEDIA_GIF_DELAY_NORMALIZED");
            }
            (
                "mp4",
                "video/mp4",
                "mp4_ftyp",
                vec![
                    "protocol:file",
                    "demux:gif",
                    "mux:mp4",
                    "enc:libx264",
                    "filter:color",
                    "filter:overlay",
                    "filter:format",
                    "movflags:faststart",
                ],
            )
        }
        MediaConversionRequest::GifToWebp { options, .. } => {
            base_input_with(
                &mut t,
                "gif",
                &[
                    "-ignore_loop",
                    "1",
                    "-min_delay",
                    "2",
                    "-default_delay",
                    "10",
                    "-max_gif_delay",
                    "6000",
                ],
            );
            push(
                &mut t,
                &[
                    "-map",
                    "0:v:0",
                    "-an",
                    "-sn",
                    "-dn",
                    "-c:v",
                    "libwebp_anim",
                    "-lossless",
                    if options.lossless { "1" } else { "0" },
                    "-quality",
                    &options.quality.to_string(),
                    "-fps_mode",
                    "passthrough",
                    "-loop",
                    &facts.source_loop.to_string(),
                    "-threads",
                    "2",
                ],
            );
            metadata(&mut t, MetadataPolicy::Strip, facts);
            finish(&mut t, "536870912", "webp");
            if !options.lossless {
                w.push("MEDIA_LOSSY_TRANSCODE");
            }
            if facts.source_delay_is_unusual {
                w.push("MEDIA_GIF_DELAY_NORMALIZED");
            }
            (
                "webp",
                "image/webp",
                "webp_riff",
                vec!["protocol:file", "demux:gif", "mux:webp", "enc:libwebp_anim"],
            )
        }
        MediaConversionRequest::Mp3ToWav { options, .. } => {
            base_input(&mut t, "mp3");
            push(
                &mut t,
                &[
                    "-map",
                    "0:a:0",
                    "-vn",
                    "-sn",
                    "-dn",
                    "-c:a",
                    match options.pcm {
                        PcmFormat::S16le => "pcm_s16le",
                        PcmFormat::S24le => "pcm_s24le",
                    },
                    "-ar",
                    &options.sample_rate_hz.to_string(),
                    "-ac",
                    &options.channels.to_string(),
                    "-threads",
                    "2",
                ],
            );
            metadata(&mut t, MetadataPolicy::Strip, facts);
            push(&mut t, &["-rf64", "never"]);
            finish(&mut t, "4000000000", "wav");
            common_audio_warnings(&mut w, facts);
            if facts.channel_layout_changes {
                w.push("MEDIA_CHANNEL_LAYOUT_CHANGED");
            }
            (
                "wav",
                "audio/wav",
                "wav_riff",
                vec![
                    "protocol:file",
                    "demux:mp3",
                    "mux:wav",
                    match options.pcm {
                        PcmFormat::S16le => "enc:pcm_s16le",
                        PcmFormat::S24le => "enc:pcm_s24le",
                    },
                ],
            )
        }
        MediaConversionRequest::WavToMp3 { options, .. } => audio_mp3(
            &mut t,
            &mut w,
            facts,
            "wav",
            &options.rate_control,
            options.metadata_policy,
        ),
        MediaConversionRequest::FlacToMp3 { options, .. } => audio_mp3(
            &mut t,
            &mut w,
            facts,
            "flac",
            &options.rate_control,
            options.metadata_policy,
        ),
        MediaConversionRequest::M4aToMp3 { options, .. } => audio_mp3(
            &mut t,
            &mut w,
            facts,
            "m4a",
            &options.rate_control,
            options.metadata_policy,
        ),
        MediaConversionRequest::OggToMp3 { options, .. } => audio_mp3(
            &mut t,
            &mut w,
            facts,
            "ogg",
            &options.rate_control,
            options.metadata_policy,
        ),
        MediaConversionRequest::AiffToMp3 { options, .. } => {
            base_input(&mut t, "aiff");
            push(&mut t, &["-map", "0:a:0", "-vn", "-sn", "-dn"]);
            if options.normalize {
                push(&mut t, &["-af", "loudnorm=I=-16:LRA=11:TP=-1.5"]);
                w.push("MEDIA_NORMALIZATION_APPLIED");
            }
            mp3(&mut t, &options.rate_control);
            metadata(&mut t, options.metadata_policy, facts);
            finish(&mut t, "1073741824", "mp3");
            w.insert(0, "MEDIA_LOSSY_TRANSCODE");
            common_audio_warnings(&mut w, facts);
            ("mp3", "audio/mpeg", "mp3_id3_or_mpeg", {
                let mut caps = vec!["protocol:file", "demux:aiff", "mux:mp3", "enc:libmp3lame"];
                if options.normalize {
                    caps.push("filter:loudnorm");
                }
                caps
            })
        }
        MediaConversionRequest::Mp3ToAac { options, .. } => {
            base_input(&mut t, "mp3");
            push(
                &mut t,
                &[
                    "-map",
                    "0:a:0",
                    "-vn",
                    "-sn",
                    "-dn",
                    "-c:a",
                    "aac",
                    "-b:a",
                    &format!("{}k", bitrate(&options.bitrate_kbps)),
                    "-threads",
                    "2",
                ],
            );
            metadata(&mut t, options.metadata_policy, facts);
            push(&mut t, &["-movflags", "+faststart"]);
            finish(&mut t, "1073741824", "ipod");
            w.push("MEDIA_LOSSY_TRANSCODE");
            common_audio_warnings(&mut w, facts);
            (
                "m4a",
                "audio/mp4",
                "m4a_brand",
                vec![
                    "protocol:file",
                    "demux:mp3",
                    "mux:ipod",
                    "enc:aac",
                    "movflags:faststart",
                ],
            )
        }
        MediaConversionRequest::WavToFlac { options, .. } => {
            base_input(&mut t, "wav");
            push(
                &mut t,
                &[
                    "-map",
                    "0:a:0",
                    "-vn",
                    "-sn",
                    "-dn",
                    "-c:a",
                    "flac",
                    "-compression_level",
                    &options.compression_level.to_string(),
                    "-threads",
                    "2",
                ],
            );
            metadata(&mut t, options.metadata_policy, facts);
            finish(&mut t, "4000000000", "flac");
            common_audio_warnings(&mut w, facts);
            (
                "flac",
                "audio/flac",
                "flac_magic",
                vec!["protocol:file", "demux:wav", "mux:flac", "enc:flac"],
            )
        }
        MediaConversionRequest::Mp4ToAvi { options, .. } => video_avi(
            &mut t,
            &mut w,
            facts,
            options.video_quality,
            options.audio_bitrate_kbps,
        ),
        MediaConversionRequest::AviToMp4 { options, .. } => video_mp4(
            &mut t,
            &mut w,
            facts,
            "avi",
            options.crf,
            options.preset,
            options.audio_bitrate_kbps,
            MetadataPolicy::Strip,
        ),
        MediaConversionRequest::WebmToMp4 { options, .. } => video_mp4(
            &mut t,
            &mut w,
            facts,
            "webm",
            options.crf,
            options.preset,
            options.audio_bitrate_kbps,
            MetadataPolicy::Strip,
        ),
        MediaConversionRequest::MovToMp4 { options, .. } => match options.mode {
            MovMode::Auto if facts.mov == MovEligibility::Remuxable => {
                base_input(&mut t, "mov");
                push(
                    &mut t,
                    &[
                        "-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-c", "copy",
                    ],
                );
                metadata(&mut t, MetadataPolicy::PreserveCompatible, facts);
                mp4_tail(&mut t, "4000000000");
                common_audio_warnings(&mut w, facts);
                w.insert(0, "MEDIA_MOV_REMUXED");
                (
                    "mp4",
                    "video/mp4",
                    "mp4_ftyp",
                    vec![
                        "protocol:file",
                        "demux:mov",
                        "mux:mp4",
                        "movflags:faststart",
                    ],
                )
            }
            _ => {
                let fallback = options.mode == MovMode::Auto;
                let result = video_mp4(
                    &mut t,
                    &mut w,
                    facts,
                    "mov",
                    options.crf,
                    options.preset,
                    options.audio_bitrate_kbps,
                    MetadataPolicy::Strip,
                );
                if fallback {
                    w.insert(0, "MEDIA_MOV_TRANSCODE_FALLBACK");
                }
                result
            }
        },
        MediaConversionRequest::MkvToMp4 { options, .. } => {
            mkv_mp4(&mut t, &mut w, facts, options)?
        }
    };
    Ok(MediaPlan {
        route_id: request.route_id(),
        tokens: t,
        extension,
        mime,
        validator,
        required_capabilities: caps,
        warnings: w,
        limits: limits_for(request.route_id()),
    })
}
fn audio_mp3(
    t: &mut Vec<String>,
    w: &mut Vec<&'static str>,
    facts: &MediaFacts,
    demux: &'static str,
    rc: &Mp3RateControl,
    policy: MetadataPolicy,
) -> (&'static str, &'static str, &'static str, Vec<&'static str>) {
    base_input(t, demux);
    push(t, &["-map", "0:a:0", "-vn", "-sn", "-dn"]);
    mp3(t, rc);
    metadata(t, policy, facts);
    finish(t, "1073741824", "mp3");
    w.push("MEDIA_LOSSY_TRANSCODE");
    common_audio_warnings(w, facts);
    (
        "mp3",
        "audio/mpeg",
        "mp3_id3_or_mpeg",
        vec![
            "protocol:file",
            match demux {
                "wav" => "demux:wav",
                "flac" => "demux:flac",
                "m4a" => "demux:m4a",
                "ogg" => "demux:ogg",
                _ => "demux:mp3",
            },
            "mux:mp3",
            "enc:libmp3lame",
        ],
    )
}
fn video_avi(
    t: &mut Vec<String>,
    w: &mut Vec<&'static str>,
    facts: &MediaFacts,
    q: u8,
    b: crate::media_contract::AviAudioBitrate,
) -> (&'static str, &'static str, &'static str, Vec<&'static str>) {
    base_input(t, "mp4");
    push(
        t,
        &[
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-sn",
            "-dn",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
            "-c:v",
            "mpeg4",
            "-q:v",
            &q.to_string(),
            "-threads",
            "2",
            "-c:a",
            "libmp3lame",
            "-b:a",
            &format!("{}k", avi_bitrate(&b)),
            "-threads",
            "2",
        ],
    );
    metadata(t, MetadataPolicy::Strip, facts);
    finish(t, "4000000000", "avi");
    w.extend(["MEDIA_LOSSY_TRANSCODE", "MEDIA_OUTPUT_MAY_GROW"]);
    common_audio_warnings(w, facts);
    (
        "avi",
        "video/x-msvideo",
        "avi_riff",
        vec![
            "protocol:file",
            "demux:mp4",
            "mux:avi",
            "enc:mpeg4",
            "enc:libmp3lame",
            "filter:pad",
            "filter:format",
        ],
    )
}
#[allow(clippy::too_many_arguments)] // keeps each frozen media row explicit and auditable.
fn video_mp4(
    t: &mut Vec<String>,
    w: &mut Vec<&'static str>,
    facts: &MediaFacts,
    demux: &'static str,
    crf: u8,
    p: H264Preset,
    b: crate::media_contract::Mp3Bitrate,
    policy: MetadataPolicy,
) -> (&'static str, &'static str, &'static str, Vec<&'static str>) {
    base_input(t, demux);
    push(
        t,
        &[
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-sn",
            "-dn",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
        ],
    );
    h264(t, crf, p);
    push(
        t,
        &[
            "-c:a",
            "aac",
            "-b:a",
            &format!("{}k", bitrate(&b)),
            "-threads",
            "2",
        ],
    );
    metadata(t, policy, facts);
    mp4_tail(t, "4000000000");
    w.push("MEDIA_LOSSY_TRANSCODE");
    common_audio_warnings(w, facts);
    (
        "mp4",
        "video/mp4",
        "mp4_ftyp",
        vec![
            "protocol:file",
            match demux {
                "mov" => "demux:mov",
                "webm" => "demux:webm",
                _ => "demux:avi",
            },
            "mux:mp4",
            "enc:libx264",
            "enc:aac",
            "filter:pad",
            "filter:format",
            "movflags:faststart",
        ],
    )
}
fn resolve_required(
    facts: &MediaFacts,
    kind: StreamType,
    selection: &TrackRequired,
) -> Result<StreamDescriptor, &'static str> {
    let matching = facts
        .descriptors
        .iter()
        .filter(|stream| stream.stream_type == kind)
        .copied()
        .collect::<Vec<_>>();
    let ordinal = match selection {
        TrackRequired::First => 0,
        TrackRequired::Index { index } => *index as usize,
    };
    matching.get(ordinal).copied().ok_or("MEDIA_TRACK_INVALID")
}
fn resolve_optional(
    facts: &MediaFacts,
    kind: StreamType,
    selection: &TrackOptional,
) -> Result<Option<StreamDescriptor>, &'static str> {
    match selection {
        TrackOptional::None => Ok(None),
        TrackOptional::First => resolve_required(facts, kind, &TrackRequired::First).map(Some),
        TrackOptional::Index { index } => {
            resolve_required(facts, kind, &TrackRequired::Index { index: *index }).map(Some)
        }
    }
}
fn resolve_subtitle(
    facts: &MediaFacts,
    selection: &SubtitleSelection,
) -> Result<Option<StreamDescriptor>, &'static str> {
    let selected = match selection {
        SubtitleSelection::None => return Ok(None),
        SubtitleSelection::Index { index } => facts
            .descriptors
            .iter()
            .filter(|stream| stream.stream_type == StreamType::Subtitle)
            .nth(*index as usize)
            .copied()
            .ok_or("MEDIA_TRACK_INVALID")?,
    };
    matches!(
        selected.codec,
        StreamCodec::Subrip
            | StreamCodec::Ass
            | StreamCodec::Ssa
            | StreamCodec::Webvtt
            | StreamCodec::MovText
    )
    .then_some(Some(selected))
    .ok_or("MEDIA_SUBTITLE_UNSUPPORTED")
}
fn mkv_mp4(
    t: &mut Vec<String>,
    w: &mut Vec<&'static str>,
    facts: &MediaFacts,
    o: &crate::media_contract::MkvToMp4Options,
) -> Result<(&'static str, &'static str, &'static str, Vec<&'static str>), &'static str> {
    let video = resolve_required(facts, StreamType::Video, &o.video_track)?;
    let audio = resolve_optional(facts, StreamType::Audio, &o.audio_track)?;
    let subtitle = resolve_subtitle(facts, &o.subtitle_track)?;
    base_input(t, "matroska");
    push(t, &["-map", &format!("0:{}", video.global_index)]);
    if let Some(audio) = audio {
        push(t, &["-map", &format!("0:{}", audio.global_index)]);
    }
    if let Some(subtitle) = subtitle {
        push(t, &["-map", &format!("0:{}", subtitle.global_index)]);
    }
    push(
        t,
        &["-dn", "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p"],
    );
    h264(t, o.crf, o.preset);
    if audio.is_some() {
        push(
            t,
            &[
                "-c:a",
                "aac",
                "-b:a",
                &format!("{}k", bitrate(&o.audio_bitrate_kbps)),
                "-threads",
                "2",
            ],
        );
    }
    if subtitle.is_some() {
        push(t, &["-c:s", "mov_text"]);
    }
    metadata(t, MetadataPolicy::PreserveCompatible, facts);
    mp4_tail(t, "4000000000");
    w.push("MEDIA_LOSSY_TRANSCODE");
    let video_count = facts
        .descriptors
        .iter()
        .filter(|stream| stream.stream_type == StreamType::Video)
        .count();
    let audio_count = facts
        .descriptors
        .iter()
        .filter(|stream| stream.stream_type == StreamType::Audio)
        .count();
    let subtitle_count = facts
        .descriptors
        .iter()
        .filter(|stream| stream.stream_type == StreamType::Subtitle)
        .count();
    if audio_count > usize::from(audio.is_some()) || video_count > 1 {
        w.push("MEDIA_TRACKS_DISCARDED");
    }
    if subtitle_count > usize::from(subtitle.is_some()) {
        w.push("MEDIA_SUBTITLE_DROPPED");
    }
    let mut caps = vec![
        "protocol:file",
        "demux:matroska",
        "mux:mp4",
        "enc:libx264",
        "filter:pad",
        "filter:format",
        "movflags:faststart",
    ];
    if audio.is_some() {
        caps.push("enc:aac");
    }
    if subtitle.is_some() {
        caps.push("enc:mov_text");
    }
    Ok(("mp4", "video/mp4", "mp4_ftyp", caps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_contract::*;
    use crate::{CollisionPolicy, FileAsset};
    fn asset() -> FileAsset {
        FileAsset {
            id: "a".into(),
            canonical_path: "C:\\a".into(),
            name: "a".into(),
            extension: "x".into(),
            detected_mime: "x".into(),
            size: 1,
            created_at: None,
            modified_at: "x".into(),
            hash: "x".into(),
            safe_metadata: serde_json::Value::Null,
        }
    }
    fn req() -> MediaConversionRequest {
        MediaConversionRequest::GifToMp4 {
            asset: asset(),
            output_directory: "C:\\o".into(),
            collision: CollisionPolicy::Fail,
            options: GifToMp4Options {
                background: Rgb24::default(),
                crf: 23,
                preset: H264Preset::Medium,
            },
        }
    }
    #[test]
    fn plan_has_single_sealed_input_and_output() {
        let p = plan(&req()).unwrap();
        assert_eq!(p.tokens.iter().filter(|x| x.as_str() == "-i").count(), 1);
        assert_eq!(p.tokens.last().unwrap(), PRIVATE_STAGE);
        assert!(p
            .tokens
            .windows(2)
            .any(|w| w == ["-protocol_whitelist", "file"]));
    }
    #[test]
    fn plan_denies_network_protocol_tokens() {
        let p = plan(&req()).unwrap();
        for bad in [
            "http", "https", "tcp", "udp", "concat", "hls", "pipe", "data", "crypto", "subfile",
        ] {
            assert!(!p.tokens.iter().any(|v| v == bad));
        }
    }

    fn json_request(id: &str) -> MediaConversionRequest {
        serde_json::from_value(serde_json::json!({
            "conversionId": id, "asset": asset(), "outputDirectory": "C:\\out",
            "collision": "fail", "options": {}
        }))
        .unwrap_or_else(|error| panic!("{id}: {error}"))
    }

    #[test]
    fn every_default_row_is_sealed_and_has_its_exact_container_contract() {
        let rows = [
            ("gif-to-mp4", "gif", "mp4", "video/mp4"),
            ("gif-to-webp", "gif", "webp", "image/webp"),
            ("mp3-to-wav", "mp3", "wav", "audio/wav"),
            ("wav-to-mp3", "wav", "mp3", "audio/mpeg"),
            ("flac-to-mp3", "flac", "mp3", "audio/mpeg"),
            ("mp3-to-aac", "mp3", "m4a", "audio/mp4"),
            ("wav-to-flac", "wav", "flac", "audio/flac"),
            ("m4a-to-mp3", "m4a", "mp3", "audio/mpeg"),
            ("ogg-to-mp3", "ogg", "mp3", "audio/mpeg"),
            ("aiff-to-mp3", "aiff", "mp3", "audio/mpeg"),
            ("mp4-to-avi", "mp4", "avi", "video/x-msvideo"),
            ("avi-to-mp4", "avi", "mp4", "video/mp4"),
            ("mov-to-mp4", "mov", "mp4", "video/mp4"),
            ("mkv-to-mp4", "matroska", "mp4", "video/mp4"),
            ("webm-to-mp4", "webm", "mp4", "video/mp4"),
        ];
        for (id, demuxer, extension, mime) in rows {
            let p = plan(&json_request(id)).unwrap_or_else(|error| panic!("{id}: {error}"));
            assert_eq!(p.extension, extension, "{id}");
            assert_eq!(p.mime, mime, "{id}");
            assert_eq!(
                p.tokens.iter().filter(|v| v.as_str() == "-i").count(),
                1,
                "{id}"
            );
            assert_eq!(
                p.tokens
                    .iter()
                    .filter(|v| v.as_str() == PRIVATE_STAGE)
                    .count(),
                1,
                "{id}"
            );
            let input = p.tokens.iter().position(|v| v == "-i").unwrap();
            assert!(
                p.tokens[..input].windows(2).any(|w| w == ["-f", demuxer]),
                "{id}"
            );
            assert!(
                p.tokens[..input]
                    .windows(2)
                    .any(|w| w == ["-protocol_whitelist", "file"]),
                "{id}"
            );
            for forbidden in [
                "http", "https", "tcp", "udp", "concat", "hls", "pipe", "data", "crypto", "subfile",
            ] {
                assert!(
                    !p.tokens.iter().any(|v| v == forbidden),
                    "{id}: {forbidden}"
                );
            }
            for map in p.tokens.windows(2).filter(|w| w[0] == "-map") {
                assert!(
                    map[1] == "[v]" || map[1].starts_with("0:"),
                    "{id}: {}",
                    map[1]
                );
            }
        }
    }

    #[test]
    fn hard_caps_reject_gif_audio_and_video_facts() {
        let gif = MediaFacts {
            input_size_bytes: 64 * 1024 * 1024 + 1,
            ..MediaFacts::default()
        };
        assert_eq!(
            plan_with_facts(&json_request("gif-to-mp4"), &gif),
            Err("MEDIA_INPUT_LIMIT_EXCEEDED")
        );
        let audio = MediaFacts {
            sample_rate_hz: 7_999,
            ..MediaFacts::default()
        };
        assert_eq!(
            plan_with_facts(&json_request("wav-to-mp3"), &audio),
            Err("MEDIA_INPUT_LIMIT_EXCEEDED")
        );
        let video = MediaFacts {
            fps_milli: 120_001,
            ..MediaFacts::default()
        };
        assert_eq!(
            plan_with_facts(&json_request("avi-to-mp4"), &video),
            Err("MEDIA_INPUT_LIMIT_EXCEEDED")
        );
    }

    #[test]
    fn mkv_resolves_typed_global_indices_and_rejects_bad_subtitles() {
        let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({
            "conversionId":"mkv-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail",
            "options":{"videoTrack":{"mode":"first"},"audioTrack":{"mode":"first"},"subtitleTrack":{"mode":"index","index":0}}
        })).unwrap();
        let facts = MediaFacts {
            stream_count: 3,
            descriptors: vec![
                StreamDescriptor {
                    global_index: 7,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 2,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
                StreamDescriptor {
                    global_index: 4,
                    stream_type: StreamType::Subtitle,
                    codec: StreamCodec::Webvtt,
                },
            ],
            ..MediaFacts::default()
        };
        let plan = plan_with_facts(&request, &facts).unwrap();
        assert!(plan.tokens.windows(2).any(|pair| pair == ["-map", "0:7"]));
        assert!(plan.tokens.windows(2).any(|pair| pair == ["-map", "0:2"]));
        assert!(plan.tokens.windows(2).any(|pair| pair == ["-map", "0:4"]));
        assert!(plan.required_capabilities.contains(&"enc:aac"));
        assert!(plan.required_capabilities.contains(&"enc:mov_text"));
        let unsupported = MediaFacts {
            descriptors: vec![
                StreamDescriptor {
                    global_index: 0,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 1,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
                StreamDescriptor {
                    global_index: 2,
                    stream_type: StreamType::Subtitle,
                    codec: StreamCodec::Other,
                },
            ],
            stream_count: 3,
            ..MediaFacts::default()
        };
        assert_eq!(
            plan_with_facts(&request, &unsupported),
            Err("MEDIA_SUBTITLE_UNSUPPORTED")
        );
    }

    #[allow(clippy::too_many_arguments)] // Snapshot fields stay visibly literal at each route call site.
    fn assert_literal_plan(
        request: &MediaConversionRequest,
        facts: &MediaFacts,
        tokens: &[&str],
        extension: &str,
        mime: &str,
        validator: &str,
        capabilities_sorted: &[&str],
        warnings: &[&str],
        limits: PlanLimits,
    ) {
        let actual = plan_with_facts(request, facts).unwrap();
        assert_eq!(actual.tokens, tokens);
        assert_eq!(actual.extension, extension);
        assert_eq!(actual.mime, mime);
        assert_eq!(actual.validator, validator);
        let mut capabilities = actual.required_capabilities;
        capabilities.sort_unstable();
        assert_eq!(capabilities, capabilities_sorted);
        assert_eq!(actual.warnings, warnings);
        assert_eq!(actual.limits, limits);
    }

    #[test]
    fn every_default_route_has_a_literal_full_argv_snapshot() {
        let audio = PlanLimits {
            probe_seconds: 30,
            conversion_seconds: 1800,
            process_memory_bytes: 1073741824,
        };
        let gif = PlanLimits {
            probe_seconds: 30,
            conversion_seconds: 180,
            process_memory_bytes: 1073741824,
        };
        let video = PlanLimits {
            probe_seconds: 60,
            conversion_seconds: 7200,
            process_memory_bytes: 2147483648,
        };
        let facts = MediaFacts::default();
        assert_literal_plan(&json_request("gif-to-mp4"), &facts, &["-hide_banner","-nostdin","-loglevel","warning","-max_alloc","268435456","-filter_threads","2","-filter_complex_threads","2","-y","-protocol_whitelist","file","-probesize","16777216","-analyzeduration","10000000","-threads","2","-f","gif","-ignore_loop","1","-min_delay","2","-default_delay","10","-max_gif_delay","6000","-i","<SEALED_INPUT>","-filter_complex","color=c=0x000000:s=640x480:r=30:d=1[bg];[bg][0:v:0]overlay=x=(W-w)/2:y=(H-h)/2:shortest=1:format=auto,format=yuv420p[v]","-map","[v]","-an","-sn","-dn","-t","1","-c:v","libx264","-crf","23","-preset","medium","-pix_fmt","yuv420p","-threads","2","-map_metadata","-1","-map_chapters","-1","-movflags","+faststart","-fs","536870912","-f","mp4","<PRIVATE_STAGE>"], "mp4", "video/mp4", "mp4_ftyp", &["demux:gif","enc:libx264","filter:color","filter:format","filter:overlay","movflags:faststart","mux:mp4","protocol:file"], &["MEDIA_LOSSY_TRANSCODE","MEDIA_ANIMATION_LOOP_NORMALIZED"], gif);
        assert_literal_plan(
            &json_request("gif-to-webp"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "gif",
                "-ignore_loop",
                "1",
                "-min_delay",
                "2",
                "-default_delay",
                "10",
                "-max_gif_delay",
                "6000",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-c:v",
                "libwebp_anim",
                "-lossless",
                "1",
                "-quality",
                "90",
                "-fps_mode",
                "passthrough",
                "-loop",
                "0",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "536870912",
                "-f",
                "webp",
                "<PRIVATE_STAGE>",
            ],
            "webp",
            "image/webp",
            "webp_riff",
            &["demux:gif", "enc:libwebp_anim", "mux:webp", "protocol:file"],
            &[],
            gif,
        );
        assert_literal_plan(
            &json_request("mp3-to-wav"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mp3",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "pcm_s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-rf64",
                "never",
                "-fs",
                "4000000000",
                "-f",
                "wav",
                "<PRIVATE_STAGE>",
            ],
            "wav",
            "audio/wav",
            "wav_riff",
            &["demux:mp3", "enc:pcm_s16le", "mux:wav", "protocol:file"],
            &[],
            audio,
        );
        assert_literal_plan(
            &json_request("wav-to-mp3"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "wav",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "1073741824",
                "-f",
                "mp3",
                "<PRIVATE_STAGE>",
            ],
            "mp3",
            "audio/mpeg",
            "mp3_id3_or_mpeg",
            &["demux:wav", "enc:libmp3lame", "mux:mp3", "protocol:file"],
            &["MEDIA_LOSSY_TRANSCODE"],
            audio,
        );
        assert_literal_plan(
            &json_request("flac-to-mp3"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "flac",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "1073741824",
                "-f",
                "mp3",
                "<PRIVATE_STAGE>",
            ],
            "mp3",
            "audio/mpeg",
            "mp3_id3_or_mpeg",
            &["demux:flac", "enc:libmp3lame", "mux:mp3", "protocol:file"],
            &["MEDIA_LOSSY_TRANSCODE"],
            audio,
        );
        assert_literal_plan(
            &json_request("mp3-to-aac"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mp3",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "1073741824",
                "-f",
                "ipod",
                "<PRIVATE_STAGE>",
            ],
            "m4a",
            "audio/mp4",
            "m4a_brand",
            &[
                "demux:mp3",
                "enc:aac",
                "movflags:faststart",
                "mux:ipod",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE"],
            audio,
        );
        assert_literal_plan(
            &json_request("wav-to-flac"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "wav",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "flac",
                "-compression_level",
                "5",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "4000000000",
                "-f",
                "flac",
                "<PRIVATE_STAGE>",
            ],
            "flac",
            "audio/flac",
            "flac_magic",
            &["demux:wav", "enc:flac", "mux:flac", "protocol:file"],
            &[],
            audio,
        );
        assert_literal_plan(
            &json_request("m4a-to-mp3"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "m4a",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "1073741824",
                "-f",
                "mp3",
                "<PRIVATE_STAGE>",
            ],
            "mp3",
            "audio/mpeg",
            "mp3_id3_or_mpeg",
            &["demux:m4a", "enc:libmp3lame", "mux:mp3", "protocol:file"],
            &["MEDIA_LOSSY_TRANSCODE"],
            audio,
        );
        assert_literal_plan(
            &json_request("ogg-to-mp3"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "ogg",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "1073741824",
                "-f",
                "mp3",
                "<PRIVATE_STAGE>",
            ],
            "mp3",
            "audio/mpeg",
            "mp3_id3_or_mpeg",
            &["demux:ogg", "enc:libmp3lame", "mux:mp3", "protocol:file"],
            &["MEDIA_LOSSY_TRANSCODE"],
            audio,
        );
        assert_literal_plan(
            &json_request("aiff-to-mp3"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "aiff",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "1073741824",
                "-f",
                "mp3",
                "<PRIVATE_STAGE>",
            ],
            "mp3",
            "audio/mpeg",
            "mp3_id3_or_mpeg",
            &["demux:aiff", "enc:libmp3lame", "mux:mp3", "protocol:file"],
            &["MEDIA_LOSSY_TRANSCODE"],
            audio,
        );
        assert_literal_plan(
            &json_request("mp4-to-avi"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mp4",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "mpeg4",
                "-q:v",
                "4",
                "-threads",
                "2",
                "-c:a",
                "libmp3lame",
                "-b:a",
                "192k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "4000000000",
                "-f",
                "avi",
                "<PRIVATE_STAGE>",
            ],
            "avi",
            "video/x-msvideo",
            "avi_riff",
            &[
                "demux:mp4",
                "enc:libmp3lame",
                "enc:mpeg4",
                "filter:format",
                "filter:pad",
                "mux:avi",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE", "MEDIA_OUTPUT_MAY_GROW"],
            video,
        );
        assert_literal_plan(
            &json_request("avi-to-mp4"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "avi",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:avi",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE"],
            video,
        );
        assert_literal_plan(
            &json_request("mov-to-mp4"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mov",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:mov",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_MOV_TRANSCODE_FALLBACK", "MEDIA_LOSSY_TRANSCODE"],
            video,
        );
        assert_literal_plan(
            &json_request("mkv-to-mp4"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "matroska",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:0",
                "-map",
                "0:1",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:matroska",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE"],
            video,
        );
        assert_literal_plan(
            &json_request("webm-to-mp4"),
            &facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "webm",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:webm",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE"],
            video,
        );
    }

    #[test]
    fn literal_branch_argv_snapshots_cover_gif_aiff_mov_and_mkv() {
        let gif_limits = PlanLimits {
            probe_seconds: 30,
            conversion_seconds: 180,
            process_memory_bytes: 1073741824,
        };
        let audio_limits = PlanLimits {
            probe_seconds: 30,
            conversion_seconds: 1800,
            process_memory_bytes: 1073741824,
        };
        let video_limits = PlanLimits {
            probe_seconds: 60,
            conversion_seconds: 7200,
            process_memory_bytes: 2147483648,
        };
        let gif_mp4 = MediaFacts {
            duration_ms: 2_500,
            width: 641,
            height: 479,
            source_loop: 3,
            source_delay_is_unusual: true,
            ..MediaFacts::default()
        };
        assert_literal_plan(&json_request("gif-to-mp4"), &gif_mp4, &["-hide_banner","-nostdin","-loglevel","warning","-max_alloc","268435456","-filter_threads","2","-filter_complex_threads","2","-y","-protocol_whitelist","file","-probesize","16777216","-analyzeduration","10000000","-threads","2","-f","gif","-ignore_loop","1","-min_delay","2","-default_delay","10","-max_gif_delay","6000","-i","<SEALED_INPUT>","-filter_complex","color=c=0x000000:s=642x480:r=30:d=2.5[bg];[bg][0:v:0]overlay=x=(W-w)/2:y=(H-h)/2:shortest=1:format=auto,format=yuv420p[v]","-map","[v]","-an","-sn","-dn","-t","2.5","-c:v","libx264","-crf","23","-preset","medium","-pix_fmt","yuv420p","-threads","2","-map_metadata","-1","-map_chapters","-1","-movflags","+faststart","-fs","536870912","-f","mp4","<PRIVATE_STAGE>"], "mp4", "video/mp4", "mp4_ftyp", &["demux:gif","enc:libx264","filter:color","filter:format","filter:overlay","movflags:faststart","mux:mp4","protocol:file"], &["MEDIA_LOSSY_TRANSCODE","MEDIA_ANIMATION_LOOP_NORMALIZED","MEDIA_GIF_DELAY_NORMALIZED"], gif_limits);
        let gif_webp: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"gif-to-webp","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"lossless":false,"quality":75}})).unwrap();
        let gif_webp_facts = MediaFacts {
            source_loop: 7,
            source_delay_is_unusual: true,
            ..MediaFacts::default()
        };
        assert_literal_plan(
            &gif_webp,
            &gif_webp_facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "gif",
                "-ignore_loop",
                "1",
                "-min_delay",
                "2",
                "-default_delay",
                "10",
                "-max_gif_delay",
                "6000",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-c:v",
                "libwebp_anim",
                "-lossless",
                "0",
                "-quality",
                "75",
                "-fps_mode",
                "passthrough",
                "-loop",
                "7",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "536870912",
                "-f",
                "webp",
                "<PRIVATE_STAGE>",
            ],
            "webp",
            "image/webp",
            "webp_riff",
            &["demux:gif", "enc:libwebp_anim", "mux:webp", "protocol:file"],
            &["MEDIA_LOSSY_TRANSCODE", "MEDIA_GIF_DELAY_NORMALIZED"],
            gif_limits,
        );
        let normalized: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"aiff-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"normalize":true}})).unwrap();
        assert_literal_plan(
            &normalized,
            &MediaFacts::default(),
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "aiff",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-af",
                "loudnorm=I=-16:LRA=11:TP=-1.5",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-fs",
                "1073741824",
                "-f",
                "mp3",
                "<PRIVATE_STAGE>",
            ],
            "mp3",
            "audio/mpeg",
            "mp3_id3_or_mpeg",
            &[
                "demux:aiff",
                "enc:libmp3lame",
                "filter:loudnorm",
                "mux:mp3",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE", "MEDIA_NORMALIZATION_APPLIED"],
            audio_limits,
        );
        let remux_facts = MediaFacts {
            mov: MovEligibility::Remuxable,
            ..MediaFacts::default()
        };
        assert_literal_plan(
            &json_request("mov-to-mp4"),
            &remux_facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mov",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-c",
                "copy",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:mov",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_MOV_REMUXED"],
            video_limits,
        );
        let auto_fallback = MediaFacts {
            mov: MovEligibility::NeedsTranscode,
            ..MediaFacts::default()
        };
        assert_literal_plan(
            &json_request("mov-to-mp4"),
            &auto_fallback,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mov",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:mov",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_MOV_TRANSCODE_FALLBACK", "MEDIA_LOSSY_TRANSCODE"],
            video_limits,
        );
        let explicit_transcode: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"mov-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"mode":"transcode"}})).unwrap();
        assert_literal_plan(
            &explicit_transcode,
            &remux_facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "mov",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:mov",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE"],
            video_limits,
        );
        let selected: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"mkv-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"videoTrack":{"mode":"index","index":1},"audioTrack":{"mode":"index","index":1},"subtitleTrack":{"mode":"index","index":0}}})).unwrap();
        let selected_facts = MediaFacts {
            stream_count: 5,
            descriptors: vec![
                StreamDescriptor {
                    global_index: 5,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 9,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 2,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
                StreamDescriptor {
                    global_index: 8,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
                StreamDescriptor {
                    global_index: 4,
                    stream_type: StreamType::Subtitle,
                    codec: StreamCodec::Webvtt,
                },
            ],
            ..MediaFacts::default()
        };
        assert_literal_plan(
            &selected,
            &selected_facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "matroska",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:9",
                "-map",
                "0:8",
                "-map",
                "0:4",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-threads",
                "2",
                "-c:s",
                "mov_text",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:matroska",
                "enc:aac",
                "enc:libx264",
                "enc:mov_text",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE", "MEDIA_TRACKS_DISCARDED"],
            video_limits,
        );
        let audio_none: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"mkv-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"audioTrack":{"mode":"none"}}})).unwrap();
        let audio_none_facts = MediaFacts {
            stream_count: 2,
            descriptors: vec![
                StreamDescriptor {
                    global_index: 3,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 8,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
            ],
            ..MediaFacts::default()
        };
        assert_literal_plan(
            &audio_none,
            &audio_none_facts,
            &[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "warning",
                "-max_alloc",
                "268435456",
                "-filter_threads",
                "2",
                "-filter_complex_threads",
                "2",
                "-y",
                "-protocol_whitelist",
                "file",
                "-probesize",
                "16777216",
                "-analyzeduration",
                "10000000",
                "-threads",
                "2",
                "-f",
                "matroska",
                "-i",
                "<SEALED_INPUT>",
                "-map",
                "0:3",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v",
                "libx264",
                "-crf",
                "23",
                "-preset",
                "medium",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-fs",
                "4000000000",
                "-f",
                "mp4",
                "<PRIVATE_STAGE>",
            ],
            "mp4",
            "video/mp4",
            "mp4_ftyp",
            &[
                "demux:matroska",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE", "MEDIA_TRACKS_DISCARDED"],
            video_limits,
        );
    }

    #[test]
    fn mkv_rejects_missing_and_unsupported_selected_subtitles() {
        let missing: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"mkv-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"subtitleTrack":{"mode":"index","index":0}}})).unwrap();
        let no_subtitle = MediaFacts {
            stream_count: 2,
            descriptors: vec![
                StreamDescriptor {
                    global_index: 0,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 1,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
            ],
            ..MediaFacts::default()
        };
        assert_eq!(
            plan_with_facts(&missing, &no_subtitle),
            Err("MEDIA_TRACK_INVALID")
        );
        let unsupported = MediaFacts {
            stream_count: 3,
            descriptors: vec![
                StreamDescriptor {
                    global_index: 0,
                    stream_type: StreamType::Video,
                    codec: StreamCodec::H264,
                },
                StreamDescriptor {
                    global_index: 1,
                    stream_type: StreamType::Audio,
                    codec: StreamCodec::Aac,
                },
                StreamDescriptor {
                    global_index: 2,
                    stream_type: StreamType::Subtitle,
                    codec: StreamCodec::Other,
                },
            ],
            ..MediaFacts::default()
        };
        assert_eq!(
            plan_with_facts(&missing, &unsupported),
            Err("MEDIA_SUBTITLE_UNSUPPORTED")
        );
    }

    #[test]
    fn metadata_is_control_safe_and_emitted_in_the_closed_order() {
        let metadata = MetadataFacts::from_bounded([
            Some("Title".into()),
            Some("Artist".into()),
            Some("Album".into()),
            Some("2026".into()),
            Some("Genre".into()),
            Some("7".into()),
        ])
        .unwrap();
        let facts = MediaFacts {
            metadata,
            ..MediaFacts::default()
        };
        let preserve = plan_with_facts(&json_request("flac-to-mp3"), &facts).unwrap();
        let metadata_start = preserve
            .tokens
            .windows(2)
            .position(|pair| pair == ["-map_chapters", "-1"])
            .unwrap()
            + 2;
        assert_eq!(
            &preserve.tokens[metadata_start..metadata_start + 12],
            [
                "-metadata",
                "title=Title",
                "-metadata",
                "artist=Artist",
                "-metadata",
                "album=Album",
                "-metadata",
                "date=2026",
                "-metadata",
                "genre=Genre",
                "-metadata",
                "track=7"
            ]
        );
        let stripped = plan_with_facts(&json_request("wav-to-mp3"), &facts).unwrap();
        assert!(!stripped.tokens.iter().any(|token| token == "-metadata"));
        for bad in ["a\u{1b}b", "a\tb", "a\u{7f}b", "a\rb", "a\nb", "a\0b"] {
            assert_eq!(
                MetadataFacts::from_bounded([Some(bad.into()), None, None, None, None, None]),
                Err("MEDIA_METADATA_INVALID")
            );
        }
        assert_eq!(
            MetadataFacts::from_bounded([Some("x".repeat(257)), None, None, None, None, None]),
            Err("MEDIA_METADATA_INVALID")
        );
        let leading_dash =
            MetadataFacts::from_bounded([Some("-map 9".into()), None, None, None, None, None])
                .unwrap();
        let single_token = plan_with_facts(
            &json_request("flac-to-mp3"),
            &MediaFacts {
                metadata: leading_dash,
                ..MediaFacts::default()
            },
        )
        .unwrap();
        assert!(single_token
            .tokens
            .windows(2)
            .any(|pair| pair == ["-metadata", "title=-map 9"]));
    }

    #[test]
    fn gif_rgb_is_uppercase_closed_hex() {
        let request = MediaConversionRequest::GifToMp4 {
            asset: asset(),
            output_directory: "C:\\out".into(),
            collision: CollisionPolicy::Fail,
            options: GifToMp4Options {
                background: Rgb24 {
                    r: 10,
                    g: 176,
                    b: 255,
                },
                crf: 18,
                preset: H264Preset::Veryfast,
            },
        };
        let plan = plan(&request).unwrap();
        assert!(plan
            .tokens
            .iter()
            .any(|token| token.starts_with("color=c=0x0AB0FF:")));
        assert!(plan
            .tokens
            .windows(2)
            .any(|pair| pair == ["-preset", "veryfast"]));
        assert!(plan.tokens.windows(2).any(|pair| pair == ["-crf", "18"]));
    }

    fn assert_literal_option_neighborhood(
        request: MediaConversionRequest,
        expected_tokens: &[&str],
        expected_capabilities_sorted: &[&str],
        expected_warnings: &[&str],
    ) {
        let actual = plan(&request).unwrap();
        assert!(
            actual
                .tokens
                .windows(expected_tokens.len())
                .any(|window| window == expected_tokens),
            "missing literal argv neighborhood {expected_tokens:?} in {:?}",
            actual.tokens
        );
        let mut capabilities = actual.required_capabilities;
        capabilities.sort_unstable();
        assert_eq!(capabilities, expected_capabilities_sorted);
        assert_eq!(actual.warnings, expected_warnings);
    }

    #[test]
    fn literal_option_argv_boundaries_cover_audio_pcm_avi_and_h264() {
        for (quality, expected_tokens) in [
            (0, &["-c:a", "libmp3lame", "-q:a", "0", "-threads", "2"][..]),
            (6, &["-c:a", "libmp3lame", "-q:a", "6", "-threads", "2"][..]),
        ] {
            let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({
                "conversionId":"wav-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail",
                "options":{"rateControl":{"mode":"vbr","quality":quality}}
            }))
            .unwrap();
            assert_literal_option_neighborhood(
                request,
                expected_tokens,
                &["demux:wav", "enc:libmp3lame", "mux:mp3", "protocol:file"],
                &["MEDIA_LOSSY_TRANSCODE"],
            );
        }
        for (bitrate, expected_tokens) in [
            (
                96,
                &["-c:a", "libmp3lame", "-b:a", "96k", "-threads", "2"][..],
            ),
            (
                128,
                &["-c:a", "libmp3lame", "-b:a", "128k", "-threads", "2"][..],
            ),
            (
                160,
                &["-c:a", "libmp3lame", "-b:a", "160k", "-threads", "2"][..],
            ),
            (
                192,
                &["-c:a", "libmp3lame", "-b:a", "192k", "-threads", "2"][..],
            ),
            (
                256,
                &["-c:a", "libmp3lame", "-b:a", "256k", "-threads", "2"][..],
            ),
        ] {
            let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({
                "conversionId":"wav-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail",
                "options":{"rateControl":{"mode":"cbr","bitrateKbps":bitrate}}
            }))
            .unwrap();
            let actual = plan(&request).unwrap();
            assert!(actual
                .tokens
                .windows(expected_tokens.len())
                .any(|window| window == expected_tokens));
            assert!(!actual.tokens.iter().any(|token| token == "-q:a"));
            let mut capabilities = actual.required_capabilities;
            capabilities.sort_unstable();
            assert_eq!(
                capabilities,
                ["demux:wav", "enc:libmp3lame", "mux:mp3", "protocol:file"]
            );
            assert_eq!(actual.warnings, ["MEDIA_LOSSY_TRANSCODE"]);
        }
        let pcm_s24: MediaConversionRequest = serde_json::from_value(serde_json::json!({
            "conversionId":"mp3-to-wav","asset":asset(),"outputDirectory":"C:\\out","collision":"fail",
            "options":{"pcm":"s24le"}
        }))
        .unwrap();
        assert_literal_option_neighborhood(
            pcm_s24,
            &[
                "-c:a",
                "pcm_s24le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-threads",
                "2",
            ],
            &["demux:mp3", "enc:pcm_s24le", "mux:wav", "protocol:file"],
            &[],
        );
        for (quality, bitrate, expected_tokens) in [
            (
                2,
                128,
                &[
                    "-c:v",
                    "mpeg4",
                    "-q:v",
                    "2",
                    "-threads",
                    "2",
                    "-c:a",
                    "libmp3lame",
                    "-b:a",
                    "128k",
                    "-threads",
                    "2",
                ][..],
            ),
            (
                10,
                160,
                &[
                    "-c:v",
                    "mpeg4",
                    "-q:v",
                    "10",
                    "-threads",
                    "2",
                    "-c:a",
                    "libmp3lame",
                    "-b:a",
                    "160k",
                    "-threads",
                    "2",
                ][..],
            ),
        ] {
            let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({
                "conversionId":"mp4-to-avi","asset":asset(),"outputDirectory":"C:\\out","collision":"fail",
                "options":{"videoQuality":quality,"audioBitrateKbps":bitrate}
            }))
            .unwrap();
            assert_literal_option_neighborhood(
                request,
                expected_tokens,
                &[
                    "demux:mp4",
                    "enc:libmp3lame",
                    "enc:mpeg4",
                    "filter:format",
                    "filter:pad",
                    "mux:avi",
                    "protocol:file",
                ],
                &["MEDIA_LOSSY_TRANSCODE", "MEDIA_OUTPUT_MAY_GROW"],
            );
        }
        let slow_h264: MediaConversionRequest = serde_json::from_value(serde_json::json!({
            "conversionId":"avi-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail",
            "options":{"crf":30,"preset":"slow"}
        }))
        .unwrap();
        assert_literal_option_neighborhood(
            slow_h264,
            &[
                "-c:v", "libx264", "-crf", "30", "-preset", "slow", "-pix_fmt", "yuv420p",
                "-threads", "2",
            ],
            &[
                "demux:avi",
                "enc:aac",
                "enc:libx264",
                "filter:format",
                "filter:pad",
                "movflags:faststart",
                "mux:mp4",
                "protocol:file",
            ],
            &["MEDIA_LOSSY_TRANSCODE"],
        );
    }
}
