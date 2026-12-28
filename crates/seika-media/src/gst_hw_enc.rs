//! Runtime-loaded (`dlopen`) GStreamer 1.0 hardware GPU video encoder bridge for LiveKit
//! `VideoEncoderBackend::PreEncoded` passthrough.
//!
//! Zero compile-time GStreamer headers and zero hard `DT_NEEDED` shared-library dependencies:
//! if GStreamer or a working GPU encoder plugin is unavailable on the host, `open_best` returns
//! `None` and the caller seamlessly falls back to LiveKit's multi-threaded VP9 encoder.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwCodec {
    Av1,
    H264,
}

impl HwCodec {
    // WebRTC a6e4448 encrypts AV1 OBU headers before the RTP packetizer can read them.
    pub fn supports_screen_share(self, encrypted: bool) -> bool {
        !encrypted || self == Self::H264
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Av1 => "AV1",
            Self::H264 => "H.264",
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
}

/// Caches the most recent H.264 SPS (NAL 7) and PPS (NAL 8) units from Annex-B streams and
/// ensures every IDR keyframe (NAL 5) begins with SPS + PPS so late subscribers and decoders
/// after packet loss can always initialize immediately.
#[derive(Debug, Default, Clone)]
pub struct H264ParamCache {
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl H264ParamCache {
    pub fn process_access_unit(&mut self, data: Vec<u8>) -> (Vec<u8>, bool) {
        let nals = scan_h264_nals(&data);
        let mut is_idr = false;
        let mut rebuild = false;
        let mut params = (false, false);
        for &(start, end, kind) in &nals {
            let nal = &data[start..end];
            rebuild |= nal.starts_with(&[0, 0, 1]) || matches!(kind, 6 | 9);
            match kind {
                7 => {
                    params.0 = true;
                    self.sps.clear();
                    append_annex_b(&mut self.sps, nal);
                }
                8 => {
                    params.1 = true;
                    self.pps.clear();
                    append_annex_b(&mut self.pps, nal);
                }
                5 => is_idr = true,
                _ => {}
            }
        }
        let restore =
            is_idr && !(params.0 && params.1) && !self.sps.is_empty() && !self.pps.is_empty();
        if !rebuild && !restore {
            return (data, is_idr);
        }

        // Match WebRTC's four-byte Annex B reconstruction for AES-GCM authenticated headers.
        let mut out = Vec::with_capacity(data.len() + self.sps.len() + self.pps.len() + nals.len());
        if restore {
            out.extend_from_slice(&self.sps);
            out.extend_from_slice(&self.pps);
        }
        for (start, end, kind) in nals {
            // Omit AUD and SEI so encoder metadata cannot overflow WebRTC's u8 header length.
            if matches!(kind, 6 | 9) || (restore && matches!(kind, 7 | 8)) {
                continue;
            }
            append_annex_b(&mut out, &data[start..end]);
        }
        (out, is_idr)
    }
}

fn append_annex_b(out: &mut Vec<u8>, nal: &[u8]) {
    if nal.starts_with(&[0, 0, 1]) {
        out.push(0);
    }
    out.extend_from_slice(nal);
}

/// Scans an Annex-B H.264 buffer and yields `(start_code_offset, nal_end_offset, nal_unit_type)`.
pub fn scan_h264_nals(data: &[u8]) -> Vec<(usize, usize, u8)> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                starts.push((i, i + 3));
                i += 3;
                continue;
            }
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push((i, i + 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }

    let mut out = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let (sc_start, payload_start) = starts[idx];
        let nal_end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            data.len()
        };
        if payload_start < nal_end {
            let nal_type = data[payload_start] & 0x1F;
            out.push((sc_start, nal_end, nal_type));
        }
    }
    out
}

/// Detects whether an AV1 low-overhead OBU temporal unit is a keyframe.
///
/// Inspects `OBU_FRAME_HEADER` (3) / `OBU_FRAME` (6) uncompressed header bits
/// (`show_existing_frame == 0` and `frame_type == KEY_FRAME (0)`) and falls back to
/// `OBU_SEQUENCE_HEADER` (1) presence if no frame header OBU is parseable.
pub fn is_av1_keyframe(data: &[u8]) -> bool {
    let mut offset = 0usize;
    let mut saw_seq_header = false;
    let mut saw_frame_obu = false;

    while offset < data.len() {
        let header = data[offset];
        offset += 1;

        let obu_type = (header >> 3) & 0x0F;
        let has_ext = (header & 0x04) != 0;
        let has_size = (header & 0x02) != 0;

        if has_ext {
            if offset >= data.len() {
                break;
            }
            offset += 1;
        }

        let payload_len = if has_size {
            match read_leb128(data, &mut offset) {
                Some(v) if v <= (data.len() - offset) as u64 => v as usize,
                _ => break,
            }
        } else {
            data.len() - offset
        };

        let payload_start = offset;
        offset += payload_len;

        match obu_type {
            1 => {
                saw_seq_header = true;
            }
            3 | 6 => {
                saw_frame_obu = true;
                if payload_len > 0 {
                    let first = data[payload_start];
                    let show_existing_frame = (first & 0x80) != 0;
                    let frame_type = (first >> 5) & 0x03;
                    if !show_existing_frame && frame_type == 0 {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }

    !saw_frame_obu && saw_seq_header
}

fn read_leb128(data: &[u8], offset: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while *offset < data.len() {
        let b = data[*offset];
        *offset += 1;
        val |= u64::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift += 7;
        if shift > 56 {
            return None;
        }
    }
    None
}

#[cfg(all(target_os = "linux", feature = "livekit-rtc"))]
mod linux_gst {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::sync::OnceLock;

    use super::{EncodedPacket, H264ParamCache, HwCodec, is_av1_keyframe};
    use crate::{GpuVendor, detect_gpu_vendor};

    const RTLD_LAZY: c_int = 0x00001;
    const RTLD_LOCAL: c_int = 0x00000;

    const GST_STATE_NULL: c_int = 1;
    const GST_STATE_PLAYING: c_int = 4;
    const GST_STATE_CHANGE_FAILURE: c_int = 0;
    const GST_FLOW_OK: c_int = 0;
    const GST_CLOCK_TIME_NONE: u64 = u64::MAX;

    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    struct GstApi {
        gst_init_check:
            unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char, *mut *mut c_void) -> c_int,
        gst_parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> *mut c_void,
        gst_bin_get_by_name: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
        gst_element_set_state: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
        gst_element_get_state:
            unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, u64) -> c_int,
        gst_element_send_event: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
        gst_element_factory_find: unsafe extern "C" fn(*const c_char) -> *mut c_void,
        gst_object_unref: unsafe extern "C" fn(*mut c_void),
        gst_mini_object_unref: unsafe extern "C" fn(*mut c_void),
        gst_buffer_new_allocate:
            unsafe extern "C" fn(*mut c_void, usize, *mut c_void) -> *mut c_void,
        gst_buffer_fill: unsafe extern "C" fn(*mut c_void, usize, *const c_void, usize) -> usize,
        gst_buffer_get_size: unsafe extern "C" fn(*mut c_void) -> usize,
        gst_buffer_extract: unsafe extern "C" fn(*mut c_void, usize, *mut c_void, usize) -> usize,
        gst_sample_get_buffer: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        gst_util_set_object_arg: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
        gst_app_src_push_buffer: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
        gst_app_src_end_of_stream: unsafe extern "C" fn(*mut c_void) -> c_int,
        gst_app_sink_try_pull_sample: unsafe extern "C" fn(*mut c_void, u64) -> *mut c_void,
        gst_video_event_new_upstream_force_key_unit:
            unsafe extern "C" fn(u64, c_int, u32) -> *mut c_void,
        g_error_free: Option<unsafe extern "C" fn(*mut c_void)>,
    }

    unsafe impl Send for GstApi {}
    unsafe impl Sync for GstApi {}

    static GST_API: OnceLock<Option<GstApi>> = OnceLock::new();

    unsafe fn load_sym<T>(lib: *mut c_void, name: &[u8]) -> Option<T> {
        let ptr = unsafe { dlsym(lib, name.as_ptr() as *const c_char) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) })
        }
    }

    fn gst_api() -> Option<&'static GstApi> {
        GST_API
            .get_or_init(|| unsafe {
                let gst = dlopen(c"libgstreamer-1.0.so.0".as_ptr(), RTLD_LAZY | RTLD_LOCAL);
                let app = dlopen(c"libgstapp-1.0.so.0".as_ptr(), RTLD_LAZY | RTLD_LOCAL);
                let vid = dlopen(c"libgstvideo-1.0.so.0".as_ptr(), RTLD_LAZY | RTLD_LOCAL);
                let glib = dlopen(c"libglib-2.0.so.0".as_ptr(), RTLD_LAZY | RTLD_LOCAL);
                if gst.is_null() || app.is_null() || vid.is_null() {
                    return None;
                }

                let api = GstApi {
                    gst_init_check: load_sym(gst, b"gst_init_check\0")?,
                    gst_parse_launch: load_sym(gst, b"gst_parse_launch\0")?,
                    gst_bin_get_by_name: load_sym(gst, b"gst_bin_get_by_name\0")?,
                    gst_element_set_state: load_sym(gst, b"gst_element_set_state\0")?,
                    gst_element_get_state: load_sym(gst, b"gst_element_get_state\0")?,
                    gst_element_send_event: load_sym(gst, b"gst_element_send_event\0")?,
                    gst_element_factory_find: load_sym(gst, b"gst_element_factory_find\0")?,
                    gst_object_unref: load_sym(gst, b"gst_object_unref\0")?,
                    gst_mini_object_unref: load_sym(gst, b"gst_mini_object_unref\0")?,
                    gst_buffer_new_allocate: load_sym(gst, b"gst_buffer_new_allocate\0")?,
                    gst_buffer_fill: load_sym(gst, b"gst_buffer_fill\0")?,
                    gst_buffer_get_size: load_sym(gst, b"gst_buffer_get_size\0")?,
                    gst_buffer_extract: load_sym(gst, b"gst_buffer_extract\0")?,
                    gst_sample_get_buffer: load_sym(gst, b"gst_sample_get_buffer\0")?,
                    gst_util_set_object_arg: load_sym(gst, b"gst_util_set_object_arg\0")?,
                    gst_app_src_push_buffer: load_sym(app, b"gst_app_src_push_buffer\0")?,
                    gst_app_src_end_of_stream: load_sym(app, b"gst_app_src_end_of_stream\0")?,
                    gst_app_sink_try_pull_sample: load_sym(app, b"gst_app_sink_try_pull_sample\0")?,
                    gst_video_event_new_upstream_force_key_unit: load_sym(
                        vid,
                        b"gst_video_event_new_upstream_force_key_unit\0",
                    )?,
                    g_error_free: if glib.is_null() {
                        None
                    } else {
                        load_sym(glib, b"g_error_free\0")
                    },
                };

                let mut err: *mut c_void = std::ptr::null_mut();
                let ok = (api.gst_init_check)(std::ptr::null_mut(), std::ptr::null_mut(), &mut err);
                if !err.is_null()
                    && let Some(free_fn) = api.g_error_free
                {
                    free_fn(err);
                }
                if ok == 0 {
                    return None;
                }
                Some(api)
            })
            .as_ref()
    }

    fn has_factory(api: &GstApi, name: &str) -> bool {
        let Ok(c) = CString::new(name) else {
            return false;
        };
        let f = unsafe { (api.gst_element_factory_find)(c.as_ptr()) };
        if f.is_null() {
            false
        } else {
            unsafe { (api.gst_object_unref)(f) };
            true
        }
    }

    #[derive(Debug, Clone, Copy)]
    pub struct HwEncoderCandidate {
        pub element: &'static str,
        pub codec: HwCodec,
        pub use_vapostproc: bool,
        pub rate_control: &'static str,
    }

    fn candidate_list() -> Vec<HwEncoderCandidate> {
        let va = |element: &'static str, codec: HwCodec| {
            vec![
                HwEncoderCandidate {
                    element,
                    codec,
                    use_vapostproc: true,
                    rate_control: "cbr",
                },
                HwEncoderCandidate {
                    element,
                    codec,
                    use_vapostproc: true,
                    rate_control: "vbr",
                },
                HwEncoderCandidate {
                    element,
                    codec,
                    use_vapostproc: false,
                    rate_control: "cbr",
                },
                HwEncoderCandidate {
                    element,
                    codec,
                    use_vapostproc: false,
                    rate_control: "vbr",
                },
            ]
        };
        let simple = |element: &'static str, codec: HwCodec| HwEncoderCandidate {
            element,
            codec,
            use_vapostproc: false,
            rate_control: "cbr",
        };

        let mut list = Vec::new();
        match detect_gpu_vendor() {
            GpuVendor::Amd => {
                list.extend(va("vaav1enc", HwCodec::Av1));
                list.extend(va("vah264enc", HwCodec::H264));
                list.push(simple("vaapih264enc", HwCodec::H264));
            }
            GpuVendor::Nvidia => {
                list.push(simple("nvav1enc", HwCodec::Av1));
                list.push(simple("nvh264enc", HwCodec::H264));
            }
            GpuVendor::Intel => {
                list.extend(va("vaav1enc", HwCodec::Av1));
                list.push(simple("qsvav1enc", HwCodec::Av1));
                list.extend(va("vah264enc", HwCodec::H264));
                list.push(simple("qsvh264enc", HwCodec::H264));
                list.push(simple("vaapih264enc", HwCodec::H264));
            }
            GpuVendor::Software => {
                list.extend(va("vaav1enc", HwCodec::Av1));
                list.push(simple("nvav1enc", HwCodec::Av1));
                list.extend(va("vah264enc", HwCodec::H264));
                list.push(simple("nvh264enc", HwCodec::H264));
                list.push(simple("qsvav1enc", HwCodec::Av1));
                list.push(simple("qsvh264enc", HwCodec::H264));
                list.push(simple("vaapih264enc", HwCodec::H264));
            }
        }
        list
    }

    #[allow(clippy::too_many_arguments)]
    fn build_pipeline_desc(
        api: &GstApi,
        cand: HwEncoderCandidate,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        fps: u32,
        bitrate_kbps: u32,
    ) -> String {
        let fps = fps.clamp(15, 144);
        let gop = (fps * 2).clamp(60, 120);
        let kbps = bitrate_kbps.clamp(500, 80_000);
        let rc = cand.rate_control;

        let convert_scale = if cand.use_vapostproc && has_factory(api, "vapostproc") {
            format!(
                "vapostproc ! video/x-raw(memory:VAMemory),format=NV12,width={dst_w},height={dst_h}"
            )
        } else if src_w != dst_w || src_h != dst_h {
            format!(
                "videoconvert n-threads=4 ! videoscale n-threads=4 ! video/x-raw,format=NV12,width={dst_w},height={dst_h}"
            )
        } else {
            format!(
                "videoconvert n-threads=4 ! video/x-raw,format=NV12,width={dst_w},height={dst_h}"
            )
        };

        let av1_tail = if has_factory(api, "av1parse") {
            "av1parse ! video/x-av1,stream-format=obu-stream,alignment=tu"
        } else {
            "video/x-av1,stream-format=obu-stream,alignment=tu"
        };
        let h264_tail = if has_factory(api, "h264parse") {
            "h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au"
        } else {
            "video/x-h264,stream-format=byte-stream,alignment=au"
        };

        let enc_and_tail = match cand.element {
            "vaav1enc" => format!(
                "vaav1enc name=enc rate-control={rc} bitrate={kbps} target-usage=6 key-int-max={gop} gf-group-size=1 hierarchical-level=1 ! {av1_tail}"
            ),
            "vah264enc" => format!(
                "vah264enc name=enc rate-control={rc} bitrate={kbps} target-usage=7 b-frames=0 key-int-max={gop} ! {h264_tail}"
            ),
            "nvav1enc" => format!(
                "nvav1enc name=enc preset=low-latency-hq rc-mode={rc} bitrate={kbps} zerolatency=true gop-size={gop} ! {av1_tail}"
            ),
            "nvh264enc" => format!(
                "nvh264enc name=enc preset=low-latency-hq rc-mode={rc} bitrate={kbps} zerolatency=true gop-size={gop} ! {h264_tail}"
            ),
            "qsvav1enc" => format!(
                "qsvav1enc name=enc rate-control={rc} bitrate={kbps} low-latency=true gop-size={gop} ! {av1_tail}"
            ),
            "qsvh264enc" => format!(
                "qsvh264enc name=enc rate-control={rc} bitrate={kbps} low-latency=true gop-size={gop} ! {h264_tail}"
            ),
            _ => format!(
                "vaapih264enc name=enc rate-control={rc} bitrate={kbps} keyframe-period={gop} max-bframes=0 ! {h264_tail}"
            ),
        };

        format!(
            "appsrc name=src is-live=true format=time do-timestamp=true block=false leaky-type=downstream max-buffers=1 max-bytes=0 caps=\"video/x-raw,format=BGRx,width={src_w},height={src_h},framerate={fps}/1\" ! {convert_scale} ! {enc_and_tail} ! appsink name=sink sync=false drop=false max-buffers=4"
        )
    }

    pub struct HwEncoderSession {
        api: &'static GstApi,
        pipeline: *mut c_void,
        appsrc: *mut c_void,
        appsink: *mut c_void,
        encoder: *mut c_void,
        candidate: HwEncoderCandidate,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        fps: u32,
        bitrate_kbps: u32,
        packed_scratch: Vec<u8>,
        h264_cache: H264ParamCache,
    }

    unsafe impl Send for HwEncoderSession {}

    impl HwEncoderSession {
        /// Probes the best available GPU hardware encoder on this host by launching a pipeline
        /// and verifying that it actually encodes a test keyframe (preventing broken driver/codec
        /// combinations from publishing an empty `PreEncoded` track).
        pub fn probe_best(
            dst_w: u32,
            dst_h: u32,
            fps: u32,
            bitrate_kbps: u32,
            encrypted: bool,
        ) -> Option<HwEncoderCandidate> {
            let w = (dst_w & !1).max(64);
            let h = (dst_h & !1).max(64);
            let api = gst_api()?;
            if !has_factory(api, "appsrc") || !has_factory(api, "appsink") {
                return None;
            }
            let dummy = vec![0u8; (w as usize) * (h as usize) * 4];
            for cand in candidate_list() {
                if !cand.codec.supports_screen_share(encrypted) || !has_factory(api, cand.element) {
                    continue;
                }
                if cand.use_vapostproc && !has_factory(api, "vapostproc") {
                    continue;
                }
                if let Some(mut sess) = Self::open_candidate(cand, w, h, w, h, fps, bitrate_kbps) {
                    // Verify true zero-latency 1-in -> 1-out operation (no 32-frame lookahead
                    // pyramid buffering): Frame 1 must yield a keyframe and Frame 2 must return
                    // a packet immediately.
                    let pkts1 = sess.encode_bgrx(&dummy, w * 4, true);
                    let got_kf = pkts1.iter().any(|p| p.is_keyframe);
                    let pkts2 = if got_kf {
                        sess.encode_bgrx(&dummy, w * 4, true)
                    } else {
                        Vec::new()
                    };
                    if got_kf && !pkts2.is_empty() {
                        tracing::info!(
                            encoder = cand.element,
                            codec = cand.codec.name(),
                            vapostproc = cand.use_vapostproc,
                            rate_control = cand.rate_control,
                            width = w,
                            height = h,
                            fps,
                            bitrate_kbps,
                            "hardware GPU screen encoder verified (zero-latency 1:1)"
                        );
                        return Some(cand);
                    }
                    tracing::info!(
                        encoder = cand.element,
                        vapostproc = cand.use_vapostproc,
                        rate_control = cand.rate_control,
                        got_kf,
                        frame2_pkts = pkts2.len(),
                        "hardware GPU encoder failed low-latency self-test; trying next candidate"
                    );
                }
            }
            None
        }

        pub fn open_candidate(
            cand: HwEncoderCandidate,
            src_w: u32,
            src_h: u32,
            dst_w: u32,
            dst_h: u32,
            fps: u32,
            bitrate_kbps: u32,
        ) -> Option<Self> {
            let api = gst_api()?;
            let dst_w = (dst_w & !1).max(64);
            let dst_h = (dst_h & !1).max(64);
            if src_w < 2 || src_h < 2 {
                return None;
            }

            let desc =
                build_pipeline_desc(api, cand, src_w, src_h, dst_w, dst_h, fps, bitrate_kbps);
            Self::launch_desc(
                api,
                cand,
                &desc,
                src_w,
                src_h,
                dst_w,
                dst_h,
                fps,
                bitrate_kbps,
            )
        }

        #[allow(clippy::too_many_arguments)]
        fn launch_desc(
            api: &'static GstApi,
            candidate: HwEncoderCandidate,
            desc: &str,
            src_w: u32,
            src_h: u32,
            dst_w: u32,
            dst_h: u32,
            fps: u32,
            bitrate_kbps: u32,
        ) -> Option<Self> {
            let c_desc = CString::new(desc).ok()?;
            let mut err: *mut c_void = std::ptr::null_mut();
            let pipeline = unsafe { (api.gst_parse_launch)(c_desc.as_ptr(), &mut err) };
            if !err.is_null() {
                if let Some(free_fn) = api.g_error_free {
                    unsafe { free_fn(err) };
                }
                if !pipeline.is_null() {
                    unsafe { (api.gst_object_unref)(pipeline) };
                }
                return None;
            }
            if pipeline.is_null() {
                return None;
            }

            let appsrc = unsafe { (api.gst_bin_get_by_name)(pipeline, c"src".as_ptr()) };
            let appsink = unsafe { (api.gst_bin_get_by_name)(pipeline, c"sink".as_ptr()) };
            let encoder = unsafe { (api.gst_bin_get_by_name)(pipeline, c"enc".as_ptr()) };
            if appsrc.is_null() || appsink.is_null() || encoder.is_null() {
                unsafe {
                    if !appsrc.is_null() {
                        (api.gst_object_unref)(appsrc);
                    }
                    if !appsink.is_null() {
                        (api.gst_object_unref)(appsink);
                    }
                    if !encoder.is_null() {
                        (api.gst_object_unref)(encoder);
                    }
                    (api.gst_object_unref)(pipeline);
                }
                return None;
            }

            let ret = unsafe { (api.gst_element_set_state)(pipeline, GST_STATE_PLAYING) };
            if ret == GST_STATE_CHANGE_FAILURE {
                unsafe {
                    (api.gst_element_set_state)(pipeline, GST_STATE_NULL);
                    (api.gst_object_unref)(appsrc);
                    (api.gst_object_unref)(appsink);
                    (api.gst_object_unref)(encoder);
                    (api.gst_object_unref)(pipeline);
                }
                return None;
            }

            let mut cur_state: c_int = 0;
            let mut pending: c_int = 0;
            let wait_ret = unsafe {
                (api.gst_element_get_state)(
                    pipeline,
                    &mut cur_state,
                    &mut pending,
                    1_000_000_000, // 1 second
                )
            };
            if wait_ret == GST_STATE_CHANGE_FAILURE {
                unsafe {
                    (api.gst_element_set_state)(pipeline, GST_STATE_NULL);
                    (api.gst_object_unref)(appsrc);
                    (api.gst_object_unref)(appsink);
                    (api.gst_object_unref)(encoder);
                    (api.gst_object_unref)(pipeline);
                }
                return None;
            }

            Some(Self {
                api,
                pipeline,
                appsrc,
                appsink,
                encoder,
                candidate,
                src_w,
                src_h,
                dst_w,
                dst_h,
                fps,
                bitrate_kbps,
                packed_scratch: Vec::new(),
                h264_cache: H264ParamCache::default(),
            })
        }

        pub fn src_dims(&self) -> (u32, u32) {
            (self.src_w, self.src_h)
        }

        pub fn dst_dims(&self) -> (u32, u32) {
            (self.dst_w, self.dst_h)
        }

        pub fn fps(&self) -> u32 {
            self.fps
        }

        pub fn bitrate_kbps(&self) -> u32 {
            self.bitrate_kbps
        }

        pub fn force_keyframe(&self) -> bool {
            unsafe {
                let ev = (self.api.gst_video_event_new_upstream_force_key_unit)(
                    GST_CLOCK_TIME_NONE,
                    1,
                    0,
                );
                if ev.is_null() {
                    return false;
                }
                if (self.api.gst_element_send_event)(self.appsink, ev) != 0 {
                    return true;
                }
                let ev2 = (self.api.gst_video_event_new_upstream_force_key_unit)(
                    GST_CLOCK_TIME_NONE,
                    1,
                    0,
                );
                if ev2.is_null() {
                    return false;
                }
                (self.api.gst_element_send_event)(self.pipeline, ev2) != 0
            }
        }

        pub fn set_bitrate_kbps(&mut self, kbps: u32) {
            let clamped = kbps.clamp(500, 80_000);
            if let Ok(val) = CString::new(clamped.to_string()) {
                unsafe {
                    (self.api.gst_util_set_object_arg)(
                        self.encoder,
                        c"bitrate".as_ptr(),
                        val.as_ptr(),
                    );
                }
                self.bitrate_kbps = clamped;
            }
        }

        fn pull_one(&mut self, timeout_ns: u64) -> Option<EncodedPacket> {
            let sample =
                unsafe { (self.api.gst_app_sink_try_pull_sample)(self.appsink, timeout_ns) };
            if sample.is_null() {
                return None;
            }

            let out_buf = unsafe { (self.api.gst_sample_get_buffer)(sample) };
            if out_buf.is_null() {
                unsafe { (self.api.gst_mini_object_unref)(sample) };
                return None;
            }
            let sz = unsafe { (self.api.gst_buffer_get_size)(out_buf) };
            if sz == 0 {
                unsafe { (self.api.gst_mini_object_unref)(sample) };
                return None;
            }

            let mut raw = vec![0u8; sz];
            unsafe {
                (self.api.gst_buffer_extract)(out_buf, 0, raw.as_mut_ptr() as *mut c_void, sz);
                (self.api.gst_mini_object_unref)(sample);
            }

            let (data, is_keyframe) = match self.candidate.codec {
                HwCodec::H264 => self.h264_cache.process_access_unit(raw),
                HwCodec::Av1 => {
                    let kf = is_av1_keyframe(&raw);
                    (raw, kf)
                }
            };

            (!data.is_empty()).then_some(EncodedPacket { data, is_keyframe })
        }

        /// Encodes one BGRx/BGRA frame on the GPU and returns any resulting encoded packets.
        pub fn encode_bgrx(
            &mut self,
            bgra: &[u8],
            stride: u32,
            first_probe: bool,
        ) -> Vec<EncodedPacket> {
            let row_bytes = (self.src_w as usize) * 4;
            let total_bytes = row_bytes * (self.src_h as usize);
            let stride_usize = stride as usize;
            if stride_usize < row_bytes || bgra.len() < stride_usize * (self.src_h as usize) {
                return Vec::new();
            }

            let src_slice: &[u8] = if stride_usize == row_bytes {
                &bgra[..total_bytes]
            } else {
                self.packed_scratch.resize(total_bytes, 0);
                for y in 0..(self.src_h as usize) {
                    let s = y * stride_usize;
                    let d = y * row_bytes;
                    self.packed_scratch[d..d + row_bytes].copy_from_slice(&bgra[s..s + row_bytes]);
                }
                &self.packed_scratch
            };

            let gst_buf = unsafe {
                (self.api.gst_buffer_new_allocate)(
                    std::ptr::null_mut(),
                    total_bytes,
                    std::ptr::null_mut(),
                )
            };
            if gst_buf.is_null() {
                return Vec::new();
            }
            unsafe {
                (self.api.gst_buffer_fill)(
                    gst_buf,
                    0,
                    src_slice.as_ptr() as *const c_void,
                    total_bytes,
                );
            }

            let flow = unsafe { (self.api.gst_app_src_push_buffer)(self.appsrc, gst_buf) };
            if flow != GST_FLOW_OK {
                return Vec::new();
            }

            let timeout_ns: u64 = if first_probe {
                450_000_000 // 450 ms per warmup frame during probe
            } else {
                80_000_000 // 80 ms steady-state encode budget
            };

            let mut out = Vec::new();
            if let Some(pkt) = self.pull_one(timeout_ns) {
                out.push(pkt);
                while let Some(extra) = self.pull_one(0) {
                    out.push(extra);
                }
            }
            out
        }
    }

    impl Drop for HwEncoderSession {
        fn drop(&mut self) {
            unsafe {
                let _ = (self.api.gst_app_src_end_of_stream)(self.appsrc);
                (self.api.gst_element_set_state)(self.pipeline, GST_STATE_NULL);
                (self.api.gst_object_unref)(self.appsrc);
                (self.api.gst_object_unref)(self.appsink);
                (self.api.gst_object_unref)(self.encoder);
                (self.api.gst_object_unref)(self.pipeline);
            }
        }
    }
}

#[cfg(all(target_os = "linux", feature = "livekit-rtc"))]
pub use linux_gst::{HwEncoderCandidate, HwEncoderSession};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_screen_share_uses_packetizable_codecs() {
        assert!(!HwCodec::Av1.supports_screen_share(true));
        assert!(HwCodec::H264.supports_screen_share(true));
        assert!(HwCodec::Av1.supports_screen_share(false));
        assert!(HwCodec::H264.supports_screen_share(false));
    }

    #[test]
    fn h264_param_cache_prepends_sps_pps_on_idr() {
        let mut cache = H264ParamCache::default();
        // First AU has SPS (7), PPS (8), IDR (5)
        let first = vec![
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x34, // SPS
            0, 0, 0, 1, 0x68, 0xEE, 0x3C, 0x80, // PPS
            0, 0, 0, 1, 0x65, 0x88, 0x84, // IDR
        ];
        let (out1, kf1) = cache.process_access_unit(first.clone());
        assert!(kf1);
        assert_eq!(out1, first);

        // Delta frame (NAL 1)
        let delta = vec![0, 0, 0, 1, 0x41, 0x9A, 0x22];
        let (out2, kf2) = cache.process_access_unit(delta.clone());
        assert!(!kf2);
        assert_eq!(out2, delta);

        // Later IDR without SPS/PPS -> cache must prepend them
        let bare_idr = vec![0, 0, 0, 1, 0x65, 0xAA, 0xBB];
        let (out3, kf3) = cache.process_access_unit(bare_idr);
        assert!(kf3);
        let nals: Vec<u8> = scan_h264_nals(&out3).into_iter().map(|t| t.2).collect();
        assert_eq!(nals, vec![7, 8, 5]);
    }

    #[test]
    fn encrypted_h264_headers_survive_rtp_reassembly() {
        let mut cache = H264ParamCache::default();
        let mixed = vec![
            0, 0, 1, 9, 16, 0, 0, 0, 1, 0x67, 42, 0, 0, 1, 0x68, 10, 0, 0, 1, 6, 5, 0, 0, 1, 0x65,
            88,
        ];
        let expected = vec![
            0, 0, 0, 1, 0x67, 42, 0, 0, 0, 1, 0x68, 10, 0, 0, 0, 1, 0x65, 88,
        ];
        assert_eq!(cache.process_access_unit(mixed), (expected.clone(), true));
        let pps_only = vec![0, 0, 0, 1, 0x68, 10, 0, 0, 1, 0x65, 88];
        assert_eq!(cache.process_access_unit(pps_only), (expected, true));
        assert_eq!(
            cache.process_access_unit(vec![0, 0, 1, 0x41, 77]),
            (vec![0, 0, 0, 1, 0x41, 77], false)
        );
    }

    #[test]
    fn av1_keyframe_detector_distinguishes_key_and_inter() {
        // OBU_SEQUENCE_HEADER (type 1, has_size=1) + OBU_FRAME (type 6, has_size=1, show_existing=0, frame_type=0 KEY)
        let key_obu = vec![
            (1 << 3) | 0x02,
            2,
            0x00,
            0x00,
            (6 << 3) | 0x02,
            2,
            0x00, // show_existing=0, frame_type=00 (KEY_FRAME)
            0x10,
        ];
        assert!(is_av1_keyframe(&key_obu));

        // OBU_FRAME (type 6, has_size=1, show_existing=0, frame_type=01 INTER_FRAME -> 0x20)
        let inter_obu = vec![(6 << 3) | 0x02, 2, 0x20, 0x10];
        assert!(!is_av1_keyframe(&inter_obu));
    }
}
