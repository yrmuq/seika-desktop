use super::*;
use seika_media::{
    camera,
    devices::{self, Devices},
};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Input,
    Output,
    Camera,
}

#[derive(Default, PartialEq)]
struct Inventory {
    inputs: Devices,
    outputs: Devices,
    cameras: Vec<camera::Device>,
}
impl Inventory {
    fn scan() -> Self {
        let (inputs, outputs) = devices::audio();
        Self {
            inputs,
            outputs,
            cameras: camera::cameras(),
        }
    }
}
#[derive(Default)]
pub(crate) struct Hardware {
    list: Inventory,
    scan: Option<oneshot::Receiver<Inventory>>,
    last_scan: Option<Instant>,
    pub hold: Option<(Kind, Instant)>,
    pub testing: bool,
    pub editing: bool,
    pub settings: camera::Settings,
    selected: Option<camera::Device>,
    feed: Option<Arc<camera::Feed>>,
    pub preview: Option<Preview>,
    pub failed: bool,
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Option<Drag>,
    pub camera_rx: Option<oneshot::Receiver<Result<(), String>>>,
    audio_switch: Option<(Kind, String, oneshot::Receiver<bool>)>,
}
pub(crate) struct Preview {
    pub raw: Arc<RenderImage>,
    pub final_image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub seq: u64,
}
struct Drag {
    original: [f32; 4],
    start: [f32; 2],
    corner: Option<(bool, bool)>,
}
impl Hardware {
    pub fn has_camera(&self) -> bool {
        !self.list.cameras.is_empty()
    }
    pub fn options(&self, kind: Kind, default: &str) -> Devices {
        if kind == Kind::Camera {
            return self
                .list
                .cameras
                .iter()
                .map(|d| (d.id.clone(), d.name.clone()))
                .collect();
        }
        let mut options = vec![(String::new(), default.to_owned())];
        options.extend(if kind == Kind::Input {
            self.list.inputs.clone()
        } else {
            self.list.outputs.clone()
        });
        options
    }
    pub fn dimensions(&self) -> (u32, u32) {
        self.preview
            .as_ref()
            .map(|p| (p.width, p.height))
            .unwrap_or((1280, 720))
    }
    fn normalized(&self, point: Point<Pixels>) -> Option<[f32; 2]> {
        let b = self.bounds.get()?;
        Some([
            (point.x - b.origin.x) / b.size.width,
            (point.y - b.origin.y) / b.size.height,
        ])
    }
    pub fn begin_crop(&mut self, point: Point<Pixels>) {
        let Some([mx, my]) = self.normalized(point) else {
            return;
        };
        let (fw, fh) = self.dimensions();
        let original = self.settings.normalized(fw, fh);
        let [x, y, w, h] = original;
        let corner = if (mx - x).abs().min((mx - x - w).abs()) < 0.05
            && (my - y).abs().min((my - y - h).abs()) < 0.08
        {
            Some((mx < x + w / 2., my < y + h / 2.))
        } else if (x..=x + w).contains(&mx) && (y..=y + h).contains(&my) {
            None
        } else {
            return;
        };
        self.drag = Some(Drag {
            original,
            start: [mx, my],
            corner,
        });
    }
}
fn render_image(frame: &camera::Frame) -> Option<Arc<RenderImage>> {
    let rgba = RgbaImage::from_raw(frame.width, frame.height, frame.pixels.clone())?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba)])))
}

impl SeikaApp {
    pub(crate) fn picked(&self, kind: Kind) -> &str {
        match kind {
            Kind::Input => &self.config.input_device,
            Kind::Output => &self.config.output_device,
            Kind::Camera => self.hardware.selected.as_ref().map_or("", |d| &d.id),
        }
    }
    fn sync_camera(&mut self) {
        let next = self
            .hardware
            .list
            .cameras
            .iter()
            .find(|d| d.id == self.config.camera_id)
            .or_else(|| self.hardware.list.cameras.first())
            .cloned();
        if self.hardware.selected == next {
            return;
        }
        if let Some(device) = next.as_ref() {
            self.hardware.settings = self
                .config
                .camera_settings
                .get(&device.id)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            camera::select(&device.path, self.hardware.settings);
        } else {
            camera::select("", Default::default());
        }
        self.hardware.selected = next;
        self.clear_preview();
    }
    pub(crate) fn adjust_camera(&mut self, save: bool) {
        if let Some(dev) = &self.hardware.selected {
            let settings = self.hardware.settings;
            camera::select(&dev.path, settings);
            if let Ok(value) = serde_json::to_value(settings) {
                self.config.camera_settings.insert(dev.id.clone(), value);
            }
            if save {
                let _ = self.config.save();
            }
        }
    }
    pub(crate) fn pick_device(&mut self, kind: Kind, id: String) {
        self.menus.devices.close();
        self.hardware.hold = None;
        if kind == Kind::Camera {
            self.config.camera_id = id;
            self.sync_camera();
        } else {
            if self.hardware.audio_switch.is_some() {
                return;
            }
            let input = kind == Kind::Input;
            devices::select(input, &id);
            if let Some(session) = self.live_session.clone() {
                let (tx, rx) = oneshot::channel();
                self.hardware.audio_switch = Some((kind, id, rx));
                self.rt.spawn(async move {
                    let mut guard = session.lock().await;
                    if !tx.is_closed()
                        && let Some(call) = guard.as_mut()
                    {
                        let _ = tx.send(call.switch_audio(input).await.is_ok());
                    }
                });
                return;
            }
            self.apply_audio_device(kind, id);
        }
        let _ = self.config.save();
    }
    fn apply_audio_device(&mut self, kind: Kind, id: String) {
        if kind == Kind::Input {
            self.config.input_device = id;
        } else {
            self.config.output_device = id;
            if self.ringtone.is_some() {
                self.ringtone = Some(RingtoneHandle::start());
            }
        }
        if self.mic_test.take().is_some() {
            let _guard = self.rt.enter();
            self.mic_test = Some(seika_media::rtc::MicTest::start(
                &self.audio,
                self.config.test_delay,
            ));
        }
    }

    pub(crate) fn cancel_audio_switch(&mut self) {
        if let Some((kind, _, _)) = self.hardware.audio_switch.take() {
            devices::select(kind == Kind::Input, self.picked(kind));
        }
    }
    pub(crate) fn press_device(&mut self, kind: Kind) {
        self.menus.devices.close();
        if kind != Kind::Output {
            self.menus.call.close();
        }
        self.hardware.hold = Some((kind, Instant::now()));
    }
    pub(crate) fn release_device(&mut self, kind: Kind) {
        if let Some((button, start)) = self.hardware.hold.take()
            && button == kind
        {
            if start.elapsed() >= Duration::from_secs(1) {
                self.menus.call.close();
                self.menus.devices.show(kind);
                return;
            }
            match kind {
                Kind::Input => self.toggle_mic(),
                Kind::Camera => self.toggle_cam(),
                Kind::Output => {
                    self.menus.call.toggle(CallPopover::Volume);
                }
            }
        }
    }

    fn clear_preview(&mut self) {
        if let Some(old) = self.hardware.preview.take() {
            self.retired_images.extend([old.raw, old.final_image]);
        }
    }

    pub(super) fn tick_hardware(&mut self) -> bool {
        let mut dirty = false;
        if let Some(rx) = &mut self.hardware.camera_rx
            && let result = rx.try_recv()
            && !matches!(result, Err(TryRecvError::Empty))
        {
            self.hardware.camera_rx = None;
            if !matches!(result, Ok(Ok(()))) {
                self.error_banner = Some(format!("[SEIKA-DESK-4009] {}", self.i18n.t(276)));
                dirty = true;
            }
        }
        if let Some((_, _, rx)) = &mut self.hardware.audio_switch
            && let result = rx.try_recv()
            && !matches!(result, Err(TryRecvError::Empty))
        {
            if matches!(result, Ok(true)) {
                let (kind, id, _) = self.hardware.audio_switch.take().unwrap();
                self.apply_audio_device(kind, id);
                let _ = self.config.save();
            } else {
                self.cancel_audio_switch();
                self.error_banner = Some(format!("[SEIKA-DESK-4004] {}", self.i18n.t(277)));
            }
            dirty = true;
        }
        if let Some((kind, start)) = self.hardware.hold
            && start.elapsed() >= Duration::from_secs(1)
        {
            self.menus.call.close();
            self.menus.devices.show(kind);
            self.hardware.hold = None;
            dirty = true;
        }
        if let Some(rx) = &mut self.hardware.scan
            && let Ok(list) = rx.try_recv()
        {
            self.hardware.scan = None;
            if self.hardware.list != list {
                if self.call_snapshot.cam_enabled
                    && self
                        .hardware
                        .selected
                        .as_ref()
                        .is_some_and(|d| !list.cameras.iter().any(|c| c.id == d.id))
                {
                    self.toggle_cam();
                }
                self.hardware.list = list;
                self.sync_camera();
                dirty = true;
            }
        }
        let settings = self.prefs.open;
        if (settings || self.active_call.is_some() || self.phone.pending.is_some())
            && self.hardware.scan.is_none()
            && self
                .hardware
                .last_scan
                .is_none_or(|t| t.elapsed().as_secs() >= 2)
        {
            let (tx, rx) = oneshot::channel();
            self.hardware.scan = Some(rx);
            self.hardware.last_scan = Some(Instant::now());
            self.rt.spawn_blocking(move || {
                let _ = tx.send(Inventory::scan());
            });
        }
        if !settings || self.settings_tab != SettingsTab::Camera || !self.hardware.has_camera() {
            self.hardware.editing = false;
            self.hardware.testing = false;
        }
        if self.hardware.editing || self.hardware.testing {
            let feed = self.hardware.feed.get_or_insert_with(camera::subscribe);
            let error = feed.failed.load(Ordering::Relaxed);
            if error != self.hardware.failed {
                self.hardware.failed = error;
                dirty = true;
            }
            let view = feed.latest.lock().unwrap().clone();
            if let Some(view) = view
                && self
                    .hardware
                    .preview
                    .as_ref()
                    .is_none_or(|p| p.seq != view.seq)
                && let (Some(raw), Some(final_image)) =
                    (render_image(&view.raw), render_image(&view.output))
            {
                self.clear_preview();
                self.hardware.preview = Some(Preview {
                    raw,
                    final_image,
                    width: view.raw.width,
                    height: view.raw.height,
                    seq: view.seq,
                });
                dirty = true;
            }
        } else if self.hardware.feed.take().is_some() {
            self.hardware.drag = None;
            self.clear_preview();
            self.hardware.failed = false;
            dirty = true;
        }
        dirty
    }

    pub(super) fn end_crop(&mut self) {
        if self.hardware.drag.take().is_some() {
            self.adjust_camera(true);
        }
    }
    pub(super) fn drag_crop(&mut self, ev: &MouseMoveEvent) -> bool {
        let Some(drag) = &self.hardware.drag else {
            return false;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.end_crop();
            return false;
        }
        let Some([mx, my]) = self.hardware.normalized(ev.position) else {
            return false;
        };
        let [x, y, w, h] = drag.original;
        let (dx, dy) = (mx - drag.start[0], my - drag.start[1]);
        let crop = if let Some((left, top)) = drag.corner {
            let (ax, ay) = (if left { x + w } else { x }, if top { y + h } else { y });
            let maxw = if left { ax } else { 1. - ax };
            let maxh = if top { ay } else { 1. - ay };
            let mut width = (w + if left { -dx } else { dx }).max(0.08).min(maxw);
            let mut height = (h + if top { -dy } else { dy }).max(0.08).min(maxh);
            let (fw, fh) = self.hardware.dimensions();
            let ratio = self.hardware.settings.ratio(fw, fh);
            if ratio > 0. {
                if dy.abs() > dx.abs() {
                    width = height * ratio;
                }
                width = width.min(maxw).min(maxh * ratio);
                height = width / ratio;
            }
            [
                if left { ax - width } else { ax },
                if top { ay - height } else { ay },
                width,
                height,
            ]
        } else {
            [(x + dx).clamp(0., 1. - w), (y + dy).clamp(0., 1. - h), w, h]
        };
        self.hardware.settings.crop = crop;
        self.adjust_camera(false);
        true
    }
}
