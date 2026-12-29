//! Closed media-conversion IPC ABI. Planning/execution are deliberately separate.

use crate::{CollisionPolicy, FileAsset};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum H264Preset {
    Veryfast,
    #[default]
    Medium,
    Slow,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MetadataPolicy {
    PreserveCompatible,
    Strip,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PcmFormat {
    #[default]
    S16le,
    S24le,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "mode",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Mp3RateControl {
    Vbr {
        #[serde(default = "default_vbr_quality")]
        quality: u8,
    },
    Cbr {
        bitrate_kbps: Mp3Bitrate,
    },
}
fn default_vbr_quality() -> u8 {
    2
}
impl Default for Mp3RateControl {
    fn default() -> Self {
        Self::Vbr { quality: 2 }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "u16", into = "u16")]
pub enum Mp3Bitrate {
    K96,
    K128,
    K160,
    K192,
    K256,
}
impl TryFrom<u16> for Mp3Bitrate {
    type Error = &'static str;
    fn try_from(value: u16) -> Result<Self, Self::Error> {
        match value {
            96 => Ok(Self::K96),
            128 => Ok(Self::K128),
            160 => Ok(Self::K160),
            192 => Ok(Self::K192),
            256 => Ok(Self::K256),
            _ => Err("MEDIA_BITRATE_INVALID"),
        }
    }
}
impl From<Mp3Bitrate> for u16 {
    fn from(value: Mp3Bitrate) -> Self {
        match value {
            Mp3Bitrate::K96 => 96,
            Mp3Bitrate::K128 => 128,
            Mp3Bitrate::K160 => 160,
            Mp3Bitrate::K192 => 192,
            Mp3Bitrate::K256 => 256,
        }
    }
}

/// AVI's legacy audio profile deliberately has a narrower closed allowlist.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "u16", into = "u16")]
pub enum AviAudioBitrate {
    K128,
    K160,
    K192,
}
impl TryFrom<u16> for AviAudioBitrate {
    type Error = &'static str;
    fn try_from(value: u16) -> Result<Self, Self::Error> {
        match value {
            128 => Ok(Self::K128),
            160 => Ok(Self::K160),
            192 => Ok(Self::K192),
            _ => Err("MEDIA_AVI_BITRATE_INVALID"),
        }
    }
}
impl From<AviAudioBitrate> for u16 {
    fn from(value: AviAudioBitrate) -> Self {
        match value {
            AviAudioBitrate::K128 => 128,
            AviAudioBitrate::K160 => 160,
            AviAudioBitrate::K192 => 192,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackRequired {
    #[default]
    First,
    Index {
        index: u16,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackOptional {
    #[default]
    First,
    Index {
        index: u16,
    },
    None,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum SubtitleSelection {
    #[default]
    None,
    Index {
        index: u16,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Rgb24 {
    #[serde(default)]
    pub r: u8,
    #[serde(default)]
    pub g: u8,
    #[serde(default)]
    pub b: u8,
}

macro_rules! route_options {
 ($name:ident { $($field:ident : $ty:ty = $default:expr),* $(,)? }) => {
  #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
  #[serde(rename_all="camelCase", deny_unknown_fields)]
  pub struct $name { $(#[serde(default = $default)] pub $field: $ty),* }
 };
}
route_options!(GifToMp4Options {
    background: Rgb24 = "Rgb24::default",
    crf: u8 = "gif_crf",
    preset: H264Preset = "H264Preset::default"
});
fn gif_crf() -> u8 {
    23
}
route_options!(GifToWebpOptions {
    lossless: bool = "webp_lossless",
    quality: u8 = "webp_quality"
});
fn webp_lossless() -> bool {
    true
}
fn webp_quality() -> u8 {
    90
}
route_options!(Mp3ToWavOptions {
    sample_rate_hz: u32 = "sr_48000",
    channels: u8 = "stereo",
    pcm: PcmFormat = "PcmFormat::default"
});
fn sr_48000() -> u32 {
    48_000
}
fn stereo() -> u8 {
    2
}
route_options!(WavToMp3Options {
    rate_control: Mp3RateControl = "Mp3RateControl::default",
    metadata_policy: MetadataPolicy = "strip"
});
route_options!(FlacToMp3Options {
    rate_control: Mp3RateControl = "Mp3RateControl::default",
    metadata_policy: MetadataPolicy = "preserve"
});
route_options!(Mp3ToAacOptions {
    bitrate_kbps: Mp3Bitrate = "bitrate_160",
    metadata_policy: MetadataPolicy = "preserve"
});
route_options!(WavToFlacOptions {
    compression_level: u8 = "flac_level",
    metadata_policy: MetadataPolicy = "preserve"
});
route_options!(M4aToMp3Options {
    rate_control: Mp3RateControl = "Mp3RateControl::default",
    metadata_policy: MetadataPolicy = "preserve"
});
route_options!(OggToMp3Options {
    rate_control: Mp3RateControl = "Mp3RateControl::default",
    metadata_policy: MetadataPolicy = "preserve"
});
route_options!(AiffToMp3Options {
    rate_control: Mp3RateControl = "Mp3RateControl::default",
    normalize: bool = "false_default",
    metadata_policy: MetadataPolicy = "strip"
});
route_options!(Mp4ToAviOptions {
    video_quality: u8 = "avi_quality",
    audio_bitrate_kbps: AviAudioBitrate = "avi_bitrate_192"
});
route_options!(VideoTranscodeOptions {
    crf: u8 = "gif_crf",
    preset: H264Preset = "H264Preset::default",
    audio_bitrate_kbps: Mp3Bitrate = "bitrate_160"
});
route_options!(MovToMp4Options {
    mode: MovMode = "MovMode::default",
    crf: u8 = "gif_crf",
    preset: H264Preset = "H264Preset::default",
    audio_bitrate_kbps: Mp3Bitrate = "bitrate_160"
});
route_options!(MkvToMp4Options {
    video_track: TrackRequired = "TrackRequired::default",
    audio_track: TrackOptional = "TrackOptional::default",
    subtitle_track: SubtitleSelection = "subtitle_none",
    crf: u8 = "gif_crf",
    preset: H264Preset = "H264Preset::default",
    audio_bitrate_kbps: Mp3Bitrate = "bitrate_160"
});
fn strip() -> MetadataPolicy {
    MetadataPolicy::Strip
}
fn preserve() -> MetadataPolicy {
    MetadataPolicy::PreserveCompatible
}
fn bitrate_160() -> Mp3Bitrate {
    Mp3Bitrate::K160
}
fn avi_bitrate_192() -> AviAudioBitrate {
    AviAudioBitrate::K192
}
fn flac_level() -> u8 {
    5
}
fn false_default() -> bool {
    false
}
fn avi_quality() -> u8 {
    4
}
fn subtitle_none() -> SubtitleSelection {
    SubtitleSelection::None
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MovMode {
    #[default]
    Auto,
    Transcode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "conversionId",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum MediaConversionRequest {
    GifToMp4 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: GifToMp4Options,
    },
    GifToWebp {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: GifToWebpOptions,
    },
    Mp3ToWav {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: Mp3ToWavOptions,
    },
    WavToMp3 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: WavToMp3Options,
    },
    FlacToMp3 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: FlacToMp3Options,
    },
    Mp3ToAac {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: Mp3ToAacOptions,
    },
    WavToFlac {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: WavToFlacOptions,
    },
    M4aToMp3 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: M4aToMp3Options,
    },
    OggToMp3 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: OggToMp3Options,
    },
    AiffToMp3 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: AiffToMp3Options,
    },
    Mp4ToAvi {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: Mp4ToAviOptions,
    },
    AviToMp4 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: VideoTranscodeOptions,
    },
    MovToMp4 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: MovToMp4Options,
    },
    MkvToMp4 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: MkvToMp4Options,
    },
    WebmToMp4 {
        asset: FileAsset,
        output_directory: String,
        collision: CollisionPolicy,
        options: VideoTranscodeOptions,
    },
}

impl MediaConversionRequest {
    pub fn route_id(&self) -> &'static str {
        match self {
            Self::GifToMp4 { .. } => "gif-to-mp4",
            Self::GifToWebp { .. } => "gif-to-webp",
            Self::Mp3ToWav { .. } => "mp3-to-wav",
            Self::WavToMp3 { .. } => "wav-to-mp3",
            Self::FlacToMp3 { .. } => "flac-to-mp3",
            Self::Mp3ToAac { .. } => "mp3-to-aac",
            Self::WavToFlac { .. } => "wav-to-flac",
            Self::M4aToMp3 { .. } => "m4a-to-mp3",
            Self::OggToMp3 { .. } => "ogg-to-mp3",
            Self::AiffToMp3 { .. } => "aiff-to-mp3",
            Self::Mp4ToAvi { .. } => "mp4-to-avi",
            Self::AviToMp4 { .. } => "avi-to-mp4",
            Self::MovToMp4 { .. } => "mov-to-mp4",
            Self::MkvToMp4 { .. } => "mkv-to-mp4",
            Self::WebmToMp4 { .. } => "webm-to-mp4",
        }
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        fn track(v: &TrackRequired) -> bool {
            matches!(v, TrackRequired::First)
                | matches!(v,TrackRequired::Index{index} if *index<=31)
        }
        fn optional(v: &TrackOptional) -> bool {
            matches!(v, TrackOptional::First | TrackOptional::None)
                | matches!(v,TrackOptional::Index{index} if *index<=31)
        }
        fn subtitle(v: &SubtitleSelection) -> bool {
            matches!(v, SubtitleSelection::None)
                | matches!(v, SubtitleSelection::Index { index } if *index <= 31)
        }
        fn rate_control(v: &Mp3RateControl) -> bool {
            matches!(v, Mp3RateControl::Cbr { .. })
                | matches!(v, Mp3RateControl::Vbr { quality } if *quality <= 6)
        }
        match self {
            Self::WavToMp3 { options, .. } if !rate_control(&options.rate_control) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::FlacToMp3 { options, .. } if !rate_control(&options.rate_control) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::M4aToMp3 { options, .. } if !rate_control(&options.rate_control) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::OggToMp3 { options, .. } if !rate_control(&options.rate_control) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::AiffToMp3 { options, .. } if !rate_control(&options.rate_control) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::GifToMp4 { options, .. } if !(18..=30).contains(&options.crf) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::GifToWebp { options, .. } if !(75..=100).contains(&options.quality) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::Mp3ToWav { options, .. }
                if !matches!(options.sample_rate_hz, 44100 | 48000)
                    || !matches!(options.channels, 1 | 2) =>
            {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::WavToFlac { options, .. } if options.compression_level > 12 => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::Mp4ToAvi { options, .. } if !(2..=10).contains(&options.video_quality) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::AviToMp4 { options, .. } | Self::WebmToMp4 { options, .. }
                if !(18..=30).contains(&options.crf) =>
            {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::MovToMp4 { options, .. } if !(18..=30).contains(&options.crf) => {
                Err("MEDIA_OPTIONS_INVALID")
            }
            Self::MkvToMp4 { options, .. }
                if !(18..=30).contains(&options.crf)
                    || !track(&options.video_track)
                    || !optional(&options.audio_track)
                    || !subtitle(&options.subtitle_track) =>
            {
                Err("MEDIA_OPTIONS_INVALID")
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CollisionPolicy, FileAsset};

    fn asset() -> FileAsset {
        FileAsset {
            id: "asset".into(),
            canonical_path: "C:\\a".into(),
            name: "a".into(),
            extension: "mp3".into(),
            detected_mime: "audio/mpeg".into(),
            size: 1,
            created_at: None,
            modified_at: "2026-01-01T00:00:00Z".into(),
            hash: "h".into(),
            safe_metadata: serde_json::Value::Null,
        }
    }

    #[test]
    fn tagged_abi_is_closed_and_canonical() {
        let json = serde_json::json!({
          "conversionId":"gif-to-webp", "asset": asset(), "outputDirectory":"C:\\out",
          "collision":"fail", "options": {"lossless":true,"quality":90}
        });
        let parsed: MediaConversionRequest = serde_json::from_value(json).unwrap();
        assert_eq!(parsed.route_id(), "gif-to-webp");
        let canonical = serde_json::to_value(parsed).unwrap();
        assert_eq!(canonical["conversionId"], "gif-to-webp");
        assert!(serde_json::from_value::<MediaConversionRequest>(serde_json::json!({
          "conversionId":"gif-to-webp", "asset":asset(), "outputDirectory":"x", "collision":"fail",
          "options":{"quality":90,"lossless":true,"argv":"-i"}
        })).is_err());
    }

    #[test]
    fn range_validation_is_closed() {
        let request = MediaConversionRequest::GifToMp4 {
            asset: asset(),
            output_directory: "C:\\out".into(),
            collision: CollisionPolicy::Fail,
            options: GifToMp4Options {
                background: Rgb24::default(),
                crf: 17,
                preset: H264Preset::Medium,
            },
        };
        assert_eq!(request.validate(), Err("MEDIA_OPTIONS_INVALID"));
        assert_eq!(
            Mp3RateControl::default(),
            Mp3RateControl::Vbr { quality: 2 }
        );
    }

    #[test]
    fn all_fifteen_routes_have_required_closed_options_with_defaults() {
        for id in [
            "gif-to-mp4",
            "gif-to-webp",
            "mp3-to-wav",
            "wav-to-mp3",
            "flac-to-mp3",
            "mp3-to-aac",
            "wav-to-flac",
            "m4a-to-mp3",
            "ogg-to-mp3",
            "aiff-to-mp3",
            "mp4-to-avi",
            "avi-to-mp4",
            "mov-to-mp4",
            "mkv-to-mp4",
            "webm-to-mp4",
        ] {
            let valid = serde_json::json!({"conversionId":id,"asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{}});
            let request: MediaConversionRequest =
                serde_json::from_value(valid).unwrap_or_else(|error| panic!("{id}: {error}"));
            assert_eq!(request.route_id(), id);
            assert!(request.validate().is_ok(), "{id}");
            let unknown = serde_json::json!({"conversionId":id,"asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"argv":"-i"}});
            assert!(
                serde_json::from_value::<MediaConversionRequest>(unknown).is_err(),
                "{id}"
            );
        }
    }

    #[test]
    fn every_route_serializes_its_literal_default_options() {
        for (id, expected_options) in [
            (
                "gif-to-mp4",
                serde_json::json!({"background":{"r":0,"g":0,"b":0},"crf":23,"preset":"medium"}),
            ),
            (
                "gif-to-webp",
                serde_json::json!({"lossless":true,"quality":90}),
            ),
            (
                "mp3-to-wav",
                serde_json::json!({"sampleRateHz":48000,"channels":2,"pcm":"s16le"}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":2},"metadataPolicy":"strip"}),
            ),
            (
                "flac-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":2},"metadataPolicy":"preserve_compatible"}),
            ),
            (
                "mp3-to-aac",
                serde_json::json!({"bitrateKbps":160,"metadataPolicy":"preserve_compatible"}),
            ),
            (
                "wav-to-flac",
                serde_json::json!({"compressionLevel":5,"metadataPolicy":"preserve_compatible"}),
            ),
            (
                "m4a-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":2},"metadataPolicy":"preserve_compatible"}),
            ),
            (
                "ogg-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":2},"metadataPolicy":"preserve_compatible"}),
            ),
            (
                "aiff-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":2},"normalize":false,"metadataPolicy":"strip"}),
            ),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":4,"audioBitrateKbps":192}),
            ),
            (
                "avi-to-mp4",
                serde_json::json!({"crf":23,"preset":"medium","audioBitrateKbps":160}),
            ),
            (
                "mov-to-mp4",
                serde_json::json!({"mode":"auto","crf":23,"preset":"medium","audioBitrateKbps":160}),
            ),
            (
                "mkv-to-mp4",
                serde_json::json!({"videoTrack":{"mode":"first"},"audioTrack":{"mode":"first"},"subtitleTrack":{"mode":"none"},"crf":23,"preset":"medium","audioBitrateKbps":160}),
            ),
            (
                "webm-to-mp4",
                serde_json::json!({"crf":23,"preset":"medium","audioBitrateKbps":160}),
            ),
        ] {
            let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({
                "conversionId":id,"asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{}
            })).unwrap_or_else(|error| panic!("{id}: {error}"));
            assert_eq!(
                serde_json::to_value(request).unwrap()["options"],
                expected_options,
                "{id}"
            );
        }
    }

    #[test]
    fn media_abi_rejects_missing_options_invalid_vbr_subtitle_first_and_asset_fields() {
        let base = serde_json::json!({"conversionId":"wav-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail"});
        assert!(serde_json::from_value::<MediaConversionRequest>(base).is_err());
        for quality in [0_u8, 6] {
            let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"wav-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"rateControl":{"mode":"vbr","quality":quality}}})).unwrap();
            assert!(request.validate().is_ok());
        }
        let too_high: MediaConversionRequest = serde_json::from_value(serde_json::json!({"conversionId":"wav-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"rateControl":{"mode":"vbr","quality":7}}})).unwrap();
        assert_eq!(too_high.validate(), Err("MEDIA_OPTIONS_INVALID"));
        assert!(serde_json::from_value::<MediaConversionRequest>(serde_json::json!({"conversionId":"mkv-to-mp4","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":{"subtitleTrack":{"mode":"first"}}})).is_err());
        let mut invalid_asset = serde_json::to_value(asset()).unwrap();
        invalid_asset["argv"] = serde_json::json!("-i");
        assert!(serde_json::from_value::<MediaConversionRequest>(serde_json::json!({"conversionId":"wav-to-mp3","asset":invalid_asset,"outputDirectory":"C:\\out","collision":"fail","options":{}})).is_err());
    }

    #[test]
    fn literal_serde_boundaries_accept_only_the_closed_media_options() {
        for (conversion_id, options) in [
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":0}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":6}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":96}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":128}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":160}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":192}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":256}}),
            ),
            (
                "mp3-to-wav",
                serde_json::json!({"pcm":"s16le","sampleRateHz":44100,"channels":1}),
            ),
            (
                "mp3-to-wav",
                serde_json::json!({"pcm":"s24le","sampleRateHz":48000,"channels":2}),
            ),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":2,"audioBitrateKbps":128}),
            ),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":10,"audioBitrateKbps":160}),
            ),
            (
                "avi-to-mp4",
                serde_json::json!({"crf":18,"preset":"veryfast","audioBitrateKbps":160}),
            ),
            (
                "avi-to-mp4",
                serde_json::json!({"crf":30,"preset":"slow","audioBitrateKbps":160}),
            ),
        ] {
            let request: MediaConversionRequest = serde_json::from_value(serde_json::json!({
                "conversionId":conversion_id,"asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":options.clone()
            }))
            .unwrap_or_else(|error| panic!("{conversion_id} {options}: {error}"));
            assert!(request.validate().is_ok(), "{conversion_id} {options}");
        }
        for (conversion_id, options) in [
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"vbr","quality":7}}),
            ),
            (
                "wav-to-mp3",
                serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":80}}),
            ),
            ("mp3-to-wav", serde_json::json!({"pcm":"f32le"})),
            ("mp3-to-wav", serde_json::json!({"sampleRateHz":44099})),
            ("mp3-to-wav", serde_json::json!({"channels":3})),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":1,"audioBitrateKbps":128}),
            ),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":11,"audioBitrateKbps":160}),
            ),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":4,"audioBitrateKbps":96}),
            ),
            (
                "mp4-to-avi",
                serde_json::json!({"videoQuality":4,"audioBitrateKbps":256}),
            ),
            (
                "avi-to-mp4",
                serde_json::json!({"crf":17,"preset":"medium"}),
            ),
            (
                "avi-to-mp4",
                serde_json::json!({"crf":31,"preset":"medium"}),
            ),
            (
                "avi-to-mp4",
                serde_json::json!({"crf":23,"preset":"ultrafast"}),
            ),
        ] {
            let parsed = serde_json::from_value::<MediaConversionRequest>(serde_json::json!({
                "conversionId":conversion_id,"asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":options.clone()
            }));
            assert!(
                parsed
                    .map(|request| request.validate().is_err())
                    .unwrap_or(true),
                "{conversion_id} {options}"
            );
        }
    }

    #[test]
    fn bitrate_wire_values_are_numeric_camel_case_and_closed() {
        for options in [
            serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":"160"}}),
            serde_json::json!({"rateControl":{"mode":"cbr","bitrate_kbps":160}}),
            serde_json::json!({"rateControl":{"mode":"cbr","bitrateKbps":161}}),
        ] {
            assert!(serde_json::from_value::<MediaConversionRequest>(serde_json::json!({"conversionId":"wav-to-mp3","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":options})).is_err());
        }
        for options in [
            serde_json::json!({"bitrateKbps":"160"}),
            serde_json::json!({"bitrate_kbps":160}),
        ] {
            assert!(serde_json::from_value::<MediaConversionRequest>(serde_json::json!({"conversionId":"mp3-to-aac","asset":asset(),"outputDirectory":"C:\\out","collision":"fail","options":options})).is_err());
        }
    }
}
