#[cfg(seika_has_pipewire)]
mod imp {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::os::fd::{AsRawFd, OwnedFd};

    use crate::rtc::AudioAppInfo;

    #[repr(C)]
    struct SeikaPwVideo {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct SeikaPwAudio {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct SeikaPwMic {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct SeikaPwPlayout {
        _private: [u8; 0],
    }

    type VideoCb = unsafe extern "C" fn(u32, u32, u32, *const u8, *mut c_void);
    type AudioCb = unsafe extern "C" fn(*const f32, u32, u32, *mut c_void);
    type PlayoutCb = unsafe extern "C" fn(*mut f32, u32, *mut c_void) -> u32;
    type AppCb = unsafe extern "C" fn(
        u32,
        *const c_char,
        u32,
        *const c_char,
        *const c_char,
        *const c_char,
        *mut c_void,
    );

    unsafe extern "C" {
        fn seika_pw_available() -> c_int;
        fn seika_pw_start_video(
            pw_fd: c_int,
            node_id: u32,
            target_fps: u32,
            cb: VideoCb,
            userdata: *mut c_void,
        ) -> *mut SeikaPwVideo;
        fn seika_pw_video_get_title(v: *mut SeikaPwVideo, buf: *mut c_char, len: usize);
        fn seika_pw_stop_video(v: *mut SeikaPwVideo);

        fn seika_pw_list_audio_apps(
            exclude_pid: u32,
            devices: c_int,
            cb: AppCb,
            userdata: *mut c_void,
        ) -> c_int;

        fn seika_pw_start_audio(
            mode: c_int,
            target_pid: u32,
            target_serial: *const c_char,
            target_app_name: *const c_char,
            exclude_pid: u32,
            cb: AudioCb,
            userdata: *mut c_void,
        ) -> *mut SeikaPwAudio;
        fn seika_pw_stop_audio(a: *mut SeikaPwAudio);

        fn seika_pw_start_mic(
            target: *const c_char,
            cb: AudioCb,
            userdata: *mut c_void,
        ) -> *mut SeikaPwMic;
        fn seika_pw_stop_mic(m: *mut SeikaPwMic);

        fn seika_pw_start_playout(
            target: *const c_char,
            cb: PlayoutCb,
            userdata: *mut c_void,
        ) -> *mut SeikaPwPlayout;
        fn seika_pw_stop_playout(p: *mut SeikaPwPlayout);
    }

    pub fn is_available() -> bool {
        unsafe { seika_pw_available() != 0 }
    }

    type BoxedVideoHandler = Box<dyn FnMut(u32, u32, u32, &[u8]) + Send + 'static>;
    type BoxedAudioHandler = Box<dyn FnMut(&[f32], u32, u32) + Send + 'static>;
    type BoxedPlayoutHandler = Box<dyn FnMut(&mut [f32], u32) -> u32 + Send + 'static>;

    unsafe extern "C" fn video_trampoline(
        width: u32,
        height: u32,
        stride: u32,
        bgra: *const u8,
        userdata: *mut c_void,
    ) {
        if bgra.is_null() || userdata.is_null() || width == 0 || height == 0 || stride == 0 {
            return;
        }
        let byte_len = (stride as usize).saturating_mul(height as usize);
        let slice = unsafe { std::slice::from_raw_parts(bgra, byte_len) };
        let handler = unsafe { &mut *(userdata as *mut BoxedVideoHandler) };
        handler(width, height, stride, slice);
    }

    unsafe extern "C" fn audio_trampoline(
        samples: *const f32,
        frames: u32,
        channels: u32,
        userdata: *mut c_void,
    ) {
        if samples.is_null() || userdata.is_null() || frames == 0 || channels == 0 {
            return;
        }
        let len = (frames as usize).saturating_mul(channels as usize);
        let slice = unsafe { std::slice::from_raw_parts(samples, len) };
        let handler = unsafe { &mut *(userdata as *mut BoxedAudioHandler) };
        handler(slice, frames, channels);
    }

    unsafe extern "C" fn playout_trampoline(
        out: *mut f32,
        max_frames: u32,
        userdata: *mut c_void,
    ) -> u32 {
        if out.is_null() || userdata.is_null() || max_frames == 0 {
            return 0;
        }
        let len = (max_frames as usize).saturating_mul(2);
        let slice = unsafe { std::slice::from_raw_parts_mut(out, len) };
        let handler = unsafe { &mut *(userdata as *mut BoxedPlayoutHandler) };
        handler(slice, max_frames).min(max_frames)
    }

    unsafe extern "C" fn app_list_trampoline(
        node_id: u32,
        serial: *const c_char,
        pid: u32,
        app_name: *const c_char,
        binary: *const c_char,
        media_name: *const c_char,
        userdata: *mut c_void,
    ) {
        if userdata.is_null() {
            return;
        }
        let list = unsafe { &mut *(userdata as *mut Vec<AudioAppInfo>) };
        let to_string = |p: *const c_char| -> String {
            if p.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
            }
        };
        list.push(AudioAppInfo {
            node_id,
            serial: to_string(serial),
            pid,
            app_name: to_string(app_name),
            binary: to_string(binary),
            media_name: to_string(media_name),
        });
    }

    pub struct PwVideoStream {
        raw: *mut SeikaPwVideo,
        handler: *mut BoxedVideoHandler,
        _pw_fd: OwnedFd,
    }

    unsafe impl Send for PwVideoStream {}

    impl PwVideoStream {
        pub fn start<F>(
            pw_fd: OwnedFd,
            node_id: u32,
            target_fps: u32,
            handler: F,
        ) -> Result<Self, String>
        where
            F: FnMut(u32, u32, u32, &[u8]) + Send + 'static,
        {
            if !is_available() {
                return Err("libpipewire-0.3.so.0 is not available on this system".to_string());
            }
            let boxed: Box<BoxedVideoHandler> = Box::new(Box::new(handler));
            let handler_ptr = Box::into_raw(boxed);
            let raw = unsafe {
                seika_pw_start_video(
                    pw_fd.as_raw_fd(),
                    node_id,
                    target_fps,
                    video_trampoline,
                    handler_ptr as *mut c_void,
                )
            };
            if raw.is_null() {
                unsafe {
                    drop(Box::from_raw(handler_ptr));
                }
                return Err("Failed to connect PipeWire ScreenCast video stream".to_string());
            }
            Ok(Self {
                raw,
                handler: handler_ptr,
                _pw_fd: pw_fd,
            })
        }

        pub fn node_title(&self) -> Option<String> {
            let mut buf = [0u8; 256];
            unsafe {
                seika_pw_video_get_title(self.raw, buf.as_mut_ptr() as *mut c_char, buf.len());
                let cstr = CStr::from_ptr(buf.as_ptr() as *const c_char);
                let s = cstr.to_string_lossy().trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            }
        }
    }

    impl Drop for PwVideoStream {
        fn drop(&mut self) {
            unsafe {
                seika_pw_stop_video(self.raw);
                drop(Box::from_raw(self.handler));
            }
        }
    }

    pub struct PwAudioStream {
        raw: *mut SeikaPwAudio,
        handler: *mut BoxedAudioHandler,
    }

    unsafe impl Send for PwAudioStream {}

    impl PwAudioStream {
        pub fn start_system_excluding_self<F>(handler: F) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            Self::start_inner(0, 0, None, None, handler)
        }

        pub fn start_app<F>(
            pid: Option<u32>,
            serial: Option<&str>,
            app_name: Option<&str>,
            handler: F,
        ) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            Self::start_inner(1, pid.unwrap_or(0), serial, app_name, handler)
        }

        fn start_inner<F>(
            mode: c_int,
            target_pid: u32,
            target_serial: Option<&str>,
            target_app_name: Option<&str>,
            handler: F,
        ) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            if !is_available() {
                return Err("libpipewire-0.3.so.0 is not available on this system".to_string());
            }
            let c_serial = target_serial.and_then(|s| CString::new(s).ok());
            let c_app = target_app_name.and_then(|s| CString::new(s).ok());
            let boxed: Box<BoxedAudioHandler> = Box::new(Box::new(handler));
            let handler_ptr = Box::into_raw(boxed);

            let raw = unsafe {
                seika_pw_start_audio(
                    mode,
                    target_pid,
                    c_serial.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                    c_app.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                    std::process::id(),
                    audio_trampoline,
                    handler_ptr as *mut c_void,
                )
            };
            if raw.is_null() {
                unsafe {
                    drop(Box::from_raw(handler_ptr));
                }
                return Err("Failed to start PipeWire audio capture stream".to_string());
            }
            Ok(Self {
                raw,
                handler: handler_ptr,
            })
        }
    }

    impl Drop for PwAudioStream {
        fn drop(&mut self) {
            unsafe {
                seika_pw_stop_audio(self.raw);
                drop(Box::from_raw(self.handler));
            }
        }
    }

    pub struct PwMicStream {
        raw: *mut SeikaPwMic,
        handler: *mut BoxedAudioHandler,
    }

    unsafe impl Send for PwMicStream {}

    impl PwMicStream {
        pub fn start<F>(handler: F) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            if !is_available() {
                return Err("libpipewire-0.3.so.0 is not available on this system".to_string());
            }
            let boxed: Box<BoxedAudioHandler> = Box::new(Box::new(handler));
            let handler_ptr = Box::into_raw(boxed);
            let raw = unsafe {
                seika_pw_start_mic(
                    crate::devices::target(true).as_ptr(),
                    audio_trampoline,
                    handler_ptr as *mut c_void,
                )
            };
            if raw.is_null() {
                unsafe {
                    drop(Box::from_raw(handler_ptr));
                }
                return Err("Failed to start PipeWire microphone capture stream".to_string());
            }
            Ok(Self {
                raw,
                handler: handler_ptr,
            })
        }
    }

    impl Drop for PwMicStream {
        fn drop(&mut self) {
            unsafe {
                seika_pw_stop_mic(self.raw);
                drop(Box::from_raw(self.handler));
            }
        }
    }

    pub struct PwPlayoutStream {
        raw: *mut SeikaPwPlayout,
        handler: *mut BoxedPlayoutHandler,
    }

    unsafe impl Send for PwPlayoutStream {}

    impl PwPlayoutStream {
        pub fn start<F>(handler: F) -> Result<Self, String>
        where
            F: FnMut(&mut [f32], u32) -> u32 + Send + 'static,
        {
            if !is_available() {
                return Err("libpipewire-0.3.so.0 is not available on this system".to_string());
            }
            let boxed: Box<BoxedPlayoutHandler> = Box::new(Box::new(handler));
            let handler_ptr = Box::into_raw(boxed);
            let raw = unsafe {
                seika_pw_start_playout(
                    crate::devices::target(false).as_ptr(),
                    playout_trampoline,
                    handler_ptr as *mut c_void,
                )
            };
            if raw.is_null() {
                unsafe {
                    drop(Box::from_raw(handler_ptr));
                }
                return Err("Failed to start PipeWire audio playout stream".to_string());
            }
            Ok(Self {
                raw,
                handler: handler_ptr,
            })
        }
    }

    impl Drop for PwPlayoutStream {
        fn drop(&mut self) {
            unsafe {
                seika_pw_stop_playout(self.raw);
                drop(Box::from_raw(self.handler));
            }
        }
    }

    pub fn list_devices() -> Vec<AudioAppInfo> {
        let mut list = vec![];
        if is_available() {
            unsafe {
                seika_pw_list_audio_apps(
                    0,
                    1,
                    app_list_trampoline,
                    (&mut list as *mut Vec<AudioAppInfo>).cast(),
                );
            }
        }
        list
    }
    pub fn list_audio_apps() -> Vec<AudioAppInfo> {
        if !is_available() {
            return Vec::new();
        }
        let mut raw_list: Vec<AudioAppInfo> = Vec::new();
        unsafe {
            let _ = seika_pw_list_audio_apps(
                std::process::id(),
                0,
                app_list_trampoline,
                (&mut raw_list as *mut Vec<AudioAppInfo>) as *mut c_void,
            );
        }

        // Deduplicate multiple streams from the same application/PID so UI dropdown stays clean.
        let mut dedup: Vec<AudioAppInfo> = Vec::new();
        for item in raw_list {
            let dup = dedup.iter().any(|existing| {
                (item.pid != 0 && existing.pid == item.pid)
                    || (existing.app_name.eq_ignore_ascii_case(&item.app_name)
                        && !item.app_name.is_empty())
            });
            if !dup {
                dedup.push(item);
            }
        }
        dedup.sort_by(|a, b| {
            a.app_name
                .to_ascii_lowercase()
                .cmp(&b.app_name.to_ascii_lowercase())
        });
        dedup
    }
}

#[cfg(not(seika_has_pipewire))]
mod imp {
    use std::os::fd::OwnedFd;

    use crate::rtc::AudioAppInfo;

    pub fn is_available() -> bool {
        false
    }

    pub struct PwVideoStream;

    impl PwVideoStream {
        pub fn start<F>(
            _pw_fd: OwnedFd,
            _node_id: u32,
            _target_fps: u32,
            _handler: F,
        ) -> Result<Self, String>
        where
            F: FnMut(u32, u32, u32, &[u8]) + Send + 'static,
        {
            Err("PipeWire video capture is not compiled into this build".to_string())
        }

        pub fn node_title(&self) -> Option<String> {
            None
        }
    }

    pub struct PwAudioStream;

    impl PwAudioStream {
        pub fn start_system_excluding_self<F>(_handler: F) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            Err("PipeWire audio capture is not compiled into this build".to_string())
        }

        pub fn start_app<F>(
            _pid: Option<u32>,
            _serial: Option<&str>,
            _app_name: Option<&str>,
            _handler: F,
        ) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            Err("PipeWire audio capture is not compiled into this build".to_string())
        }
    }

    pub struct PwMicStream;

    impl PwMicStream {
        pub fn start<F>(_handler: F) -> Result<Self, String>
        where
            F: FnMut(&[f32], u32, u32) + Send + 'static,
        {
            Err("PipeWire mic capture is not compiled into this build".to_string())
        }
    }

    pub struct PwPlayoutStream;

    impl PwPlayoutStream {
        pub fn start<F>(_handler: F) -> Result<Self, String>
        where
            F: FnMut(&mut [f32], u32) -> u32 + Send + 'static,
        {
            Err("PipeWire audio playout is not compiled into this build".to_string())
        }
    }

    pub fn list_devices() -> Vec<AudioAppInfo> {
        vec![]
    }
    pub fn list_audio_apps() -> Vec<AudioAppInfo> {
        Vec::new()
    }
}

#[allow(unused_imports)]
pub use imp::{
    PwAudioStream, PwMicStream, PwPlayoutStream, PwVideoStream, is_available, list_audio_apps,
    list_devices,
};
