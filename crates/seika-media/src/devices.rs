use std::sync::Mutex;
static INPUT: Mutex<String> = Mutex::new(String::new());
static OUTPUT: Mutex<String> = Mutex::new(String::new());

pub fn select(input: bool, id: &str) {
    *(if input { &INPUT } else { &OUTPUT }).lock().unwrap() = id.to_owned();
}

#[cfg(feature = "livekit-rtc")]
pub(crate) fn target(input: bool) -> std::ffi::CString {
    let id = (if input { &INPUT } else { &OUTPUT }).lock().unwrap();
    std::ffi::CString::new(id.strip_prefix("pw:").unwrap_or("")).unwrap_or_default()
}

#[cfg(feature = "livekit-rtc")]
pub(crate) fn uses_alsa(input: bool) -> bool {
    (if input { &INPUT } else { &OUTPUT })
        .lock()
        .unwrap()
        .starts_with("alsa:")
}

#[cfg(feature = "livekit-rtc")]
pub(crate) fn fallback(host: &cpal::Host, input: bool) -> Option<cpal::Device> {
    use cpal::traits::HostTrait;
    let id = (if input { &INPUT } else { &OUTPUT }).lock().unwrap();
    if !id.is_empty() {
        return id
            .strip_prefix("alsa:")
            .and_then(|s| s.parse().ok())
            .and_then(|id| host.device_by_id(&id));
    }
    if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    }
}

pub type Devices = Vec<(String, String)>;
#[cfg(feature = "livekit-rtc")]
pub fn audio() -> (Devices, Devices) {
    use cpal::traits::{DeviceTrait, HostTrait};
    let (mut inputs, mut outputs) = (vec![], vec![]);
    for device in crate::pipewire::list_devices() {
        let list = if device.media_name.starts_with("Audio/Source") {
            &mut inputs
        } else {
            &mut outputs
        };
        list.push((format!("pw:{}", device.serial), device.app_name));
    }
    if inputs.is_empty() && outputs.is_empty() {
        let host = cpal::default_host();
        for (dir, list) in [(true, &mut inputs), (false, &mut outputs)] {
            let devices = if dir {
                host.input_devices()
            } else {
                host.output_devices()
            };
            for device in devices.into_iter().flatten() {
                if let (Ok(id), Ok(name)) = (device.id(), device.description()) {
                    list.push((format!("alsa:{id}"), name.name().to_owned()));
                }
            }
        }
    }
    (inputs, outputs)
}
#[cfg(not(feature = "livekit-rtc"))]
pub fn audio() -> (Devices, Devices) {
    Default::default()
}
