pub mod audio_dsp;
pub mod camera;
pub mod devices;
pub mod gst_hw_enc;
pub mod pipewire;
pub mod rtc;
pub mod sound_cues;

use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayBackend {
    Wayland,
    X11,
    Headless,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuVendor {
    Amd,
    Nvidia,
    Intel,
    Software,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HardwareEncoder {
    VaApiAv1,
    VaApiHevc,
    VaApiH264,
    NvencAv1,
    NvencHevc,
    NvencH264,
    QsvAv1,
    QsvHevc,
    QsvH264,
    SoftwareSvtAv1,
    SoftwareX264,
}

impl HardwareEncoder {
    pub fn gst_element(&self) -> &'static str {
        match self {
            Self::VaApiAv1 => "vaav1enc",
            Self::VaApiHevc => "vah265enc",
            Self::VaApiH264 => "vah264enc",
            Self::NvencAv1 => "nvav1enc",
            Self::NvencHevc => "nvh265enc",
            Self::NvencH264 => "nvh264enc",
            Self::QsvAv1 => "qsvav1enc",
            Self::QsvHevc => "qsvh265enc",
            Self::QsvH264 => "qsvh264enc",
            Self::SoftwareSvtAv1 => "svtav1enc",
            Self::SoftwareX264 => "x264enc",
        }
    }

    pub fn codec_name(&self) -> &'static str {
        match self {
            Self::VaApiAv1 | Self::NvencAv1 | Self::QsvAv1 | Self::SoftwareSvtAv1 => "AV1",
            Self::VaApiHevc | Self::NvencHevc | Self::QsvHevc => "HEVC",
            Self::VaApiH264 | Self::NvencH264 | Self::QsvH264 | Self::SoftwareX264 => "H.264",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::VaApiAv1 => "VA-API AV1 (Zero-Copy DMA-BUF)",
            Self::VaApiHevc => "VA-API HEVC (Zero-Copy DMA-BUF)",
            Self::VaApiH264 => "VA-API H.264 (Zero-Copy DMA-BUF)",
            Self::NvencAv1 => "NVIDIA NVENC AV1",
            Self::NvencHevc => "NVIDIA NVENC HEVC",
            Self::NvencH264 => "NVIDIA NVENC H.264",
            Self::QsvAv1 => "Intel QSV AV1",
            Self::QsvHevc => "Intel QSV HEVC",
            Self::QsvH264 => "Intel QSV H.264",
            Self::SoftwareSvtAv1 => "SVT-AV1 (CPU fallback)",
            Self::SoftwareX264 => "x264 low-latency (CPU fallback)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenQualityPreset {
    Low,
    Medium,
    High,
    Original,
}

impl ScreenQualityPreset {
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "medium" => Self::Medium,
            "original" => Self::Original,
            _ => Self::High,
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Original => "original",
        }
    }

    pub fn spec(&self) -> PresetSpec {
        match self {
            Self::Low => PresetSpec {
                id: "low".to_string(),
                width: Some(1280),
                height: Some(720),
                fps: Some(30),
                bitrate_kbps: 2_500,
            },
            Self::Medium => PresetSpec {
                id: "medium".to_string(),
                width: Some(1920),
                height: Some(1080),
                fps: Some(60),
                bitrate_kbps: 8_000,
            },
            Self::High => PresetSpec {
                id: "high".to_string(),
                width: Some(2560),
                height: Some(1440),
                fps: Some(120),
                bitrate_kbps: 20_000,
            },
            Self::Original => PresetSpec {
                id: "original".to_string(),
                width: None,
                height: None,
                fps: None,
                bitrate_kbps: 50_000,
            },
        }
    }

    pub fn all() -> [Self; 4] {
        [Self::Low, Self::Medium, Self::High, Self::Original]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetSpec {
    pub id: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub bitrate_kbps: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioSettings {
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub bitrate_kbps: u32,
    pub noise_suppression: bool,
    #[serde(default)]
    pub noise_suppression_level: u8,
    #[serde(default)]
    pub click_suppression: u8,
    #[serde(default = "default_mic_volume_percent")]
    pub mic_volume_percent: u8,
    #[serde(default = "default_call_volume_percent")]
    pub call_volume_percent: u16,
    pub pipewire_app_audio_capture: bool,
}

fn default_mic_volume_percent() -> u8 {
    100
}

fn default_call_volume_percent() -> u16 {
    100
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sample_rate_hz: 48_000,
            channels: 2,
            bitrate_kbps: 510,
            noise_suppression: false,
            noise_suppression_level: 0,
            click_suppression: 0,
            mic_volume_percent: 100,
            call_volume_percent: 100,
            pipewire_app_audio_capture: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaCapabilities {
    pub display: DisplayBackend,
    pub gpu_vendor: GpuVendor,
    pub preferred_encoder: HardwareEncoder,
    pub available_encoders: Vec<HardwareEncoder>,
    pub pipewire_available: bool,
    pub gstreamer_available: bool,
    pub presets: Vec<PresetSpec>,
}

pub fn detect_display_backend() -> DisplayBackend {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        DisplayBackend::Wayland
    } else if std::env::var_os("DISPLAY").is_some() {
        DisplayBackend::X11
    } else {
        DisplayBackend::Headless
    }
}

pub fn detect_gpu_vendor() -> GpuVendor {
    if Path::new("/dev/nvidia0").exists() {
        return GpuVendor::Nvidia;
    }
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let vendor_path = entry.path().join("device/vendor");
            if let Ok(raw) = fs::read_to_string(vendor_path) {
                match raw.trim().to_ascii_lowercase().as_str() {
                    "0x1002" => return GpuVendor::Amd,
                    "0x10de" => return GpuVendor::Nvidia,
                    "0x8086" => return GpuVendor::Intel,
                    _ => {}
                }
            }
        }
    }
    GpuVendor::Software
}

pub fn probe_capabilities() -> MediaCapabilities {
    let display = detect_display_backend();
    let gpu_vendor = detect_gpu_vendor();
    let pipewire_available = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| Path::new(&d).join("pipewire-0").exists())
        .unwrap_or(false)
        || Command::new("pw-cli").arg("--version").output().is_ok();
    let gstreamer_available = Command::new("gst-inspect-1.0")
        .arg("--version")
        .output()
        .is_ok();

    let candidates: Vec<HardwareEncoder> = match gpu_vendor {
        GpuVendor::Amd => vec![
            HardwareEncoder::VaApiAv1,
            HardwareEncoder::VaApiHevc,
            HardwareEncoder::VaApiH264,
            HardwareEncoder::SoftwareSvtAv1,
            HardwareEncoder::SoftwareX264,
        ],
        GpuVendor::Nvidia => vec![
            HardwareEncoder::NvencAv1,
            HardwareEncoder::NvencHevc,
            HardwareEncoder::NvencH264,
            HardwareEncoder::SoftwareSvtAv1,
            HardwareEncoder::SoftwareX264,
        ],
        GpuVendor::Intel => vec![
            HardwareEncoder::VaApiAv1,
            HardwareEncoder::QsvAv1,
            HardwareEncoder::VaApiHevc,
            HardwareEncoder::QsvHevc,
            HardwareEncoder::VaApiH264,
            HardwareEncoder::QsvH264,
            HardwareEncoder::SoftwareSvtAv1,
            HardwareEncoder::SoftwareX264,
        ],
        GpuVendor::Software => vec![
            HardwareEncoder::SoftwareSvtAv1,
            HardwareEncoder::SoftwareX264,
        ],
    };

    let mut available = Vec::new();
    if gstreamer_available {
        for enc in &candidates {
            if gst_has_element(enc.gst_element()) {
                available.push(*enc);
            }
        }
    }
    if available.is_empty() {
        available.push(candidates[0]);
    }
    let preferred_encoder = available[0];

    MediaCapabilities {
        display,
        gpu_vendor,
        preferred_encoder,
        available_encoders: available,
        pipewire_available,
        gstreamer_available,
        presets: ScreenQualityPreset::all()
            .iter()
            .map(ScreenQualityPreset::spec)
            .collect(),
    }
}

fn gst_has_element(name: &str) -> bool {
    Command::new("gst-inspect-1.0")
        .arg("--exists")
        .arg(name)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Builds a low-latency zero-copy screen-share GStreamer pipeline description for the active
/// Linux session (Wayland PipeWire DMA-BUF or X11) and GPU hardware encoder.
pub fn build_screen_share_pipeline(
    display: DisplayBackend,
    encoder: HardwareEncoder,
    preset: ScreenQualityPreset,
    pipewire_node_id: Option<u32>,
) -> String {
    let spec = preset.spec();
    let source = match display {
        DisplayBackend::Wayland => {
            let node = pipewire_node_id
                .map(|id| format!(" path={id}"))
                .unwrap_or_default();
            format!(
                "pipewiresrc do-timestamp=true keepalive-time=1000{node} ! video/x-raw(memory:DMABuf)"
            )
        }
        DisplayBackend::X11 | DisplayBackend::Headless => {
            "ximagesrc use-damage=false show-pointer=true ! video/x-raw".to_string()
        }
    };

    let scale_caps = match (spec.width, spec.height, spec.fps) {
        (Some(w), Some(h), Some(fps)) => {
            format!(
                " ! videoscale ! videorate ! video/x-raw,width={w},height={h},framerate={fps}/1"
            )
        }
        _ => String::new(), // Original: native resolution and native monitor FPS
    };

    let enc_stage = match encoder {
        HardwareEncoder::VaApiAv1 | HardwareEncoder::VaApiHevc | HardwareEncoder::VaApiH264 => {
            format!(
                "{} rate-control=cbr bitrate={} target-usage=7 key-int-max=60",
                encoder.gst_element(),
                spec.bitrate_kbps
            )
        }
        HardwareEncoder::NvencAv1 | HardwareEncoder::NvencHevc | HardwareEncoder::NvencH264 => {
            format!(
                "{} preset=low-latency-hq rc-mode=cbr bitrate={} zerolatency=true gop-size=60",
                encoder.gst_element(),
                spec.bitrate_kbps
            )
        }
        HardwareEncoder::QsvAv1 | HardwareEncoder::QsvHevc | HardwareEncoder::QsvH264 => {
            format!(
                "{} rate-control=cbr bitrate={} low-latency=true gop-size=60",
                encoder.gst_element(),
                spec.bitrate_kbps
            )
        }
        HardwareEncoder::SoftwareSvtAv1 => {
            format!(
                "svtav1enc preset=10 target-bitrate={} intra-period-length=60",
                spec.bitrate_kbps
            )
        }
        HardwareEncoder::SoftwareX264 => {
            format!(
                "x264enc tune=zerolatency speed-preset=ultrafast bitrate={} key-int-max=60 bframes=0",
                spec.bitrate_kbps
            )
        }
    };

    format!("{source}{scale_caps} ! {enc_stage}")
}

/// Builds a 48 kHz stereo high-bitrate Opus PipeWire audio capture pipeline.
pub fn build_audio_pipeline(settings: &AudioSettings) -> String {
    let bps = settings.bitrate_kbps * 1000;
    let frame_size = 10; // 10ms Opus frames for minimal voice latency
    let audio_type = if settings.noise_suppression {
        "voice"
    } else {
        "restricted-lowdelay"
    };
    format!(
        "pipewiresrc ! audio/x-raw,rate={},channels={} ! opusenc bitrate={bps} frame-size={frame_size} audio-type={audio_type} inband-fec=true packet-loss-percentage=5",
        settings.sample_rate_hz, settings.channels
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_presets_cover_all_four_levels() {
        let low = ScreenQualityPreset::Low.spec();
        let med = ScreenQualityPreset::Medium.spec();
        let high = ScreenQualityPreset::High.spec();
        let orig = ScreenQualityPreset::Original.spec();
        assert_eq!((low.height, low.fps), (Some(720), Some(30)));
        assert_eq!((med.height, med.fps), (Some(1080), Some(60)));
        assert_eq!((high.height, high.fps), (Some(1440), Some(120)));
        assert_eq!((orig.width, orig.height, orig.fps), (None, None, None));
        assert_eq!(orig.bitrate_kbps, 50_000);
    }

    #[test]
    fn wayland_and_x11_pipelines_use_zero_copy_and_hardware_encoders() {
        let wayland_amd = build_screen_share_pipeline(
            DisplayBackend::Wayland,
            HardwareEncoder::VaApiAv1,
            ScreenQualityPreset::Original,
            Some(42),
        );
        assert!(wayland_amd.contains("pipewiresrc"));
        assert!(wayland_amd.contains("memory:DMABuf"));
        assert!(wayland_amd.contains("vaav1enc"));
        assert!(wayland_amd.contains("bitrate=50000"));
        assert!(!wayland_amd.contains("videoscale"));

        let x11_nv = build_screen_share_pipeline(
            DisplayBackend::X11,
            HardwareEncoder::NvencHevc,
            ScreenQualityPreset::Medium,
            None,
        );
        assert!(x11_nv.contains("ximagesrc"));
        assert!(x11_nv.contains("nvh265enc"));
        assert!(x11_nv.contains("width=1920,height=1080,framerate=60/1"));
    }

    #[test]
    fn opus_audio_pipeline_supports_510kbps_studio_mode() {
        let pipe = build_audio_pipeline(&AudioSettings::default());
        assert!(pipe.contains("rate=48000,channels=2"));
        assert!(pipe.contains("bitrate=510000"));
        assert!(pipe.contains("inband-fec=true"));
    }
}
