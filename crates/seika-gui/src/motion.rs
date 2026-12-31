use std::time::{Duration, Instant};

use gpui::{Pixels, Point, ScrollHandle, point, px};
use seika_core::models::{BotInfo, ChatSummary, DiscoverGroup};
use uuid::Uuid;

const MAX_SUBSTEP_SECS: f32 = 0.004;
const GESTURE_IDLE_GAP: Duration = Duration::from_millis(240);
const SEARCH_COOLDOWN: Duration = Duration::from_millis(380);
const SWIPE_COOLDOWN: Duration = Duration::from_millis(260);
const SEARCH_OPEN_THRESHOLD: f32 = 140.0;
// A single accelerated wheel event must never reveal search.
const SEARCH_MAX_STEP: f32 = 56.0;
const SEARCH_CLOSE_THRESHOLD: f32 = 12.0;
const SWIPE_THRESHOLD: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CreatePane {
    Group,
    Bot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchAction {
    None,
    Open,
    Close,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring {
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn active(&self) -> bool {
        (self.value - self.target).abs() > 0.002 || self.velocity.abs() > 0.02
    }

    pub fn active_px(&self) -> bool {
        (self.value - self.target).abs() > 0.08 || self.velocity.abs() > 0.8
    }

    fn integrate(&mut self, dt: f32, stiffness: f32, damping: f32) {
        let mut rem = dt.clamp(0.0, 0.05);
        while rem > 0.0 {
            let h = rem.min(MAX_SUBSTEP_SECS);
            let accel = (self.target - self.value) * stiffness - self.velocity * damping;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            rem -= h;
        }
    }

    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32) -> bool {
        if !self.active() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        self.integrate(dt, stiffness, damping);
        if !self.active() {
            self.value = self.target;
            self.velocity = 0.0;
        }
        true
    }

    pub fn step_px(&mut self, dt: f32, stiffness: f32, damping: f32) -> bool {
        if !self.active_px() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        self.integrate(dt, stiffness, damping);
        if !self.active_px() {
            self.value = self.target;
            self.velocity = 0.0;
        }
        true
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ScrollPhysics {
    pub bounce: Spring,
    pub scroll: Spring,
    scroll_active: bool,
    fraction: f32,
    scroll_stiffness: f32,
    scroll_damping: f32,
}

impl ScrollPhysics {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn snap_to(&mut self, y: f32) {
        self.scroll.snap(y);
        self.fraction = 0.;
        self.scroll_active = false;
    }

    pub fn scrolling(&self) -> bool {
        self.scroll_active
    }

    pub fn on_wheel_values(&mut self, delta_y: f32, is_lines: bool, cur_y: f32, max_y: f32) {
        let max = max_y.max(0.0);
        if !self.scroll_active {
            self.snap_to(cur_y.clamp(-max, 0.0));
        }
        let step = if is_lines { delta_y * 1.5 } else { delta_y };
        let raw_target = self.scroll.target + step;
        let clamped = raw_target.clamp(-max, 0.0);
        let overflow = raw_target - clamped;

        self.scroll.target = clamped;
        if is_lines {
            self.scroll_stiffness = 260.0;
            self.scroll_damping = 32.5;
        } else {
            self.scroll_stiffness = 520.0;
            self.scroll_damping = 45.6;
        }
        self.scroll_active = self.scroll.active_px();

        if overflow.abs() > 0.5 {
            let resist = 1.0 / (1.0 + self.bounce.value.abs() / 12.0);
            let gain = if is_lines { 3.6 } else { 5.8 };
            let impulse = (overflow * gain).clamp(-260.0, 260.0);
            self.bounce.target = 0.0;
            self.bounce.velocity = (self.bounce.velocity + impulse * resist).clamp(-320.0, 320.0);
        }
    }

    pub fn on_wheel(&mut self, delta_y: f32, is_lines: bool, handle: &ScrollHandle) {
        let cur_y: f32 = handle.offset().y.into();
        let max_y: f32 = handle.max_offset().y.into();
        self.on_wheel_values(delta_y, is_lines, cur_y, max_y);
    }

    pub fn active(&self) -> bool {
        self.bounce.active_px() || self.scroll_active
    }

    pub fn offset(&self) -> f32 {
        self.bounce.value
    }

    pub fn tick_values(&mut self, dt: f32, max_y: f32) -> (bool, Option<f32>) {
        let mut changed = self.bounce.step_px(dt, 240.0, 29.0);
        self.bounce.value = self.bounce.value.clamp(-20.0, 20.0);
        let mut next_scroll = None;
        if self.scroll_active {
            let max = max_y.max(0.0);
            self.scroll.target = self.scroll.target.clamp(-max, 0.0);
            self.scroll.value = self.scroll.value.clamp(-max, 0.0);
            let st = if self.scroll_stiffness > 0.0 {
                self.scroll_stiffness
            } else {
                260.0
            };
            let dp = if self.scroll_damping > 0.0 {
                self.scroll_damping
            } else {
                32.5
            };
            // Integrate near zero so a subpixel step is not lost far down a long history.
            let mut relative = Spring {
                value: (self.scroll.value - self.scroll.target) + self.fraction,
                target: 0.,
                velocity: self.scroll.velocity,
            };
            let moved = relative.step_px(dt, st, dp);
            let y = self.scroll.target + relative.value;
            self.scroll.value = y.clamp(-max, 0.);
            self.scroll.velocity = relative.velocity;
            self.fraction = relative.value - (y - self.scroll.target);
            self.scroll_active = relative.active_px();
            next_scroll = Some(self.scroll.value);
            changed |= moved;
        }
        (changed, next_scroll)
    }

    // Keep velocity and remaining distance when a row above the viewport changes height.
    fn rebase(&mut self, y: f32) {
        if self.scroll_active {
            self.scroll.target += y - self.scroll.value;
            self.scroll.value = y;
        }
    }

    pub fn tick_handle(&mut self, dt: f32, handle: &ScrollHandle) -> bool {
        let max_y: f32 = handle.max_offset().y.into();
        let (changed, next_scroll) = self.tick_values(dt, max_y);
        if let Some(y) = next_scroll {
            handle.set_offset(point(px(0.0), px(y)));
        }
        changed
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SearchPull {
    pull_accum: f32,
    close_accum: f32,
    last_scroll_at: Option<Instant>,
    cooldown_until: Option<Instant>,
    locked_until_idle: bool,
    started_at_top: bool,
}

impl SearchPull {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn on_scroll(&mut self, delta_y: f32, at_top: bool, search_open: bool) -> SearchAction {
        self.on_scroll_at(delta_y, at_top, search_open, Instant::now())
    }

    pub fn on_scroll_at(
        &mut self,
        delta_y: f32,
        at_top: bool,
        search_open: bool,
        now: Instant,
    ) -> SearchAction {
        let is_fresh = self
            .last_scroll_at
            .is_none_or(|t| now.saturating_duration_since(t) >= GESTURE_IDLE_GAP);
        self.last_scroll_at = Some(now);

        if is_fresh {
            self.pull_accum = 0.0;
            self.close_accum = 0.0;
            self.started_at_top = at_top;
            if self.locked_until_idle && self.cooldown_until.is_none_or(|until| now >= until) {
                self.locked_until_idle = false;
                self.cooldown_until = None;
            }
        }

        if self.locked_until_idle {
            return SearchAction::None;
        }

        if search_open {
            self.close_accum += delta_y.abs();
            if self.close_accum >= SEARCH_CLOSE_THRESHOLD {
                self.pull_accum = 0.0;
                self.close_accum = 0.0;
                self.locked_until_idle = true;
                self.cooldown_until = Some(now + SEARCH_COOLDOWN);
                return SearchAction::Close;
            }
        } else if delta_y > 0.0 && at_top && self.started_at_top {
            self.pull_accum += delta_y.min(SEARCH_MAX_STEP);
            if self.pull_accum >= SEARCH_OPEN_THRESHOLD {
                self.pull_accum = 0.0;
                self.close_accum = 0.0;
                self.locked_until_idle = true;
                self.cooldown_until = Some(now + SEARCH_COOLDOWN);
                return SearchAction::Open;
            }
        } else if delta_y < 0.0 {
            self.pull_accum = 0.0;
            self.started_at_top = false;
        }

        SearchAction::None
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SwipePager {
    accum: f32,
    last_at: Option<Instant>,
    cooldown_until: Option<Instant>,
    locked_until_idle: bool,
}

impl SwipePager {
    pub fn on_scroll(&mut self, delta_x: f32) -> i32 {
        self.on_scroll_at(delta_x, Instant::now())
    }

    pub fn on_scroll_at(&mut self, delta_x: f32, now: Instant) -> i32 {
        let is_fresh = self
            .last_at
            .is_none_or(|t| now.saturating_duration_since(t) >= GESTURE_IDLE_GAP);
        self.last_at = Some(now);

        if is_fresh {
            self.accum = 0.0;
            if self.locked_until_idle && self.cooldown_until.is_none_or(|until| now >= until) {
                self.locked_until_idle = false;
                self.cooldown_until = None;
            }
        }

        if self.locked_until_idle {
            return 0;
        }

        self.accum += delta_x;
        if self.accum <= -SWIPE_THRESHOLD {
            self.accum = 0.0;
            self.locked_until_idle = true;
            self.cooldown_until = Some(now + SWIPE_COOLDOWN);
            1
        } else if self.accum >= SWIPE_THRESHOLD {
            self.accum = 0.0;
            self.locked_until_idle = true;
            self.cooldown_until = Some(now + SWIPE_COOLDOWN);
            -1
        } else {
            0
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum FoldDialog {
    Directory,
    ShareGroup,
    ShareBot,
    DeleteChats,
}

// Keep the last menu available for painting until its exit finishes.
pub(crate) struct Menu<T = ()> {
    item: Option<T>,
    progress: f32,
    target: Option<T>,
}

impl<T> Default for Menu<T> {
    fn default() -> Self {
        Self {
            item: None,
            progress: 0.,
            target: None,
        }
    }
}

impl<T: Copy + PartialEq> Menu<T> {
    pub fn show(&mut self, value: T) {
        self.target = Some(value);
        if self.progress == 0. {
            self.item = self.target;
        }
    }

    pub fn toggle(&mut self, value: T) {
        if self.active() == Some(value) {
            self.close();
        } else {
            self.show(value);
        }
    }

    pub fn close(&mut self) -> bool {
        self.target.take().is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn visible(&self) -> Option<T> {
        self.item
    }

    pub fn active(&self) -> Option<T> {
        self.target
    }

    pub fn animating(&self) -> bool {
        self.item.is_some() && (self.item != self.target || self.progress < 1.)
    }

    pub fn step(&mut self, dt: f32) -> bool {
        if !self.animating() {
            return false;
        }
        if self.item != self.target {
            self.progress = (self.progress - dt / 0.105).max(0.);
            if self.progress == 0. {
                // Switch at zero opacity, even when the target changed mid-fade.
                self.item = self.target;
            }
        } else {
            self.progress = (self.progress + dt / 0.145).min(1.);
        }
        true
    }

    pub fn reveal(&self) -> f32 {
        let t = self.progress;
        t * t * (3. - 2. * t)
    }

    pub fn shift(&self) -> Pixels {
        px(6. * (1. - self.reveal()))
    }

    pub fn paint<E: gpui::Styled + gpui::InteractiveElement>(&self, surface: E) -> E {
        let surface = surface.opacity(self.reveal());
        if self.item != self.target {
            // Ignore further clicks on outgoing items, including their children.
            surface.capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
        } else {
            surface
        }
    }
}

#[derive(Default)]
pub(crate) struct Menus {
    pub chat: Menu<(Point<Pixels>, Uuid)>,
    pub mute: Menu,
    pub multi_mute: Menu,
    pub mute_height: std::rc::Rc<std::cell::Cell<Pixels>>,
    pub multi_mute_height: std::rc::Rc<std::cell::Cell<Pixels>>,
    pub message: Menu<super::chat::Popup>,
    pub attachments: Menu,
    pub emoji: Menu,
    pub create: Menu,
    pub settings: Menu<super::SettingsDropdown>,
    pub devices: Menu<super::hardware::Kind>,
    pub call: Menu<super::CallPopover>,
    pub sharing: Menu<super::CallPopover>,
    pub audio: Menu,
}

impl Menus {
    pub fn close_chat(&mut self) {
        self.chat.close();
        self.mute.close();
    }

    pub fn animating(&self) -> bool {
        self.chat.animating()
            || self.mute.animating()
            || self.multi_mute.animating()
            || self.message.animating()
            || self.attachments.animating()
            || self.emoji.animating()
            || self.create.animating()
            || self.settings.animating()
            || self.devices.animating()
            || self.call.animating()
            || self.sharing.animating()
            || self.audio.animating()
    }

    fn step(&mut self, dt: f32) -> bool {
        let mut changed = self.chat.step(dt);
        changed |= self.mute.step(dt);
        changed |= self.multi_mute.step(dt);
        changed |= self.message.step(dt);
        changed |= self.attachments.step(dt);
        changed |= self.emoji.step(dt);
        changed |= self.create.step(dt);
        changed |= self.settings.step(dt);
        changed |= self.devices.step(dt);
        changed |= self.call.step(dt);
        changed |= self.sharing.step(dt);
        changed |= self.audio.step(dt);
        changed
    }
}

pub(crate) struct FoldUi {
    pub category: &'static str,
    pub sidebar_scroll: ScrollHandle,
    pub settings_scroll: ScrollHandle,
    pub directory_scroll: ScrollHandle,
    pub sidebar_bounce: ScrollPhysics,
    pub messages_bounce: ScrollPhysics,
    pub settings_bounce: ScrollPhysics,
    pub directory_bounce: ScrollPhysics,
    pub search_pull: SearchPull,
    pub cat_swipe: SwipePager,
    pub dir_swipe: SwipePager,
    pub pill: Spring,
    pub page_x: Spring,
    pub dir_pill: Spring,
    pub dir_x: Spring,
    pub chat_x: Spring,
    pub search_h: Spring,
    pub msg_search_reveal: Spring,
    pub dialog: Option<FoldDialog>,
    pub dialog_motion: super::preferences::PopupMotion,
    pub directory_tab: usize,
    pub directory_search: String,
    pub discover_groups: Vec<DiscoverGroup>,
    pub discover_bots: Vec<BotInfo>,
    pub right_create: Option<CreatePane>,
    pub new_group_private: bool,
    pub new_group_members: Vec<Uuid>,
    pub new_group_bots: Vec<Uuid>,
    pub group_member_search: String,
    pub new_bot_private: bool,
    pub message_search_open: bool,
    pub message_search: String,
    pub selected_chats: Vec<Uuid>,
    pub emoji_category: usize,
    pub emoji_search: String,
    pub emoji_scroll: ScrollHandle,
    pub anim_loop_running: bool,
    last_tick: Option<Instant>,
}

impl Default for FoldUi {
    fn default() -> Self {
        Self {
            category: "All",
            sidebar_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            directory_scroll: ScrollHandle::new(),
            sidebar_bounce: ScrollPhysics::default(),
            messages_bounce: ScrollPhysics::default(),
            settings_bounce: ScrollPhysics::default(),
            directory_bounce: ScrollPhysics::default(),
            search_pull: SearchPull::default(),
            cat_swipe: SwipePager::default(),
            dir_swipe: SwipePager::default(),
            pill: Spring::default(),
            page_x: Spring::default(),
            dir_pill: Spring::default(),
            dir_x: Spring::default(),
            chat_x: Spring::default(),
            search_h: Spring::default(),
            msg_search_reveal: Spring::default(),
            dialog: None,
            dialog_motion: Default::default(),
            directory_tab: 0,
            directory_search: String::new(),
            discover_groups: Vec::new(),
            discover_bots: Vec::new(),
            right_create: None,
            new_group_private: true,
            new_group_members: Vec::new(),
            new_group_bots: Vec::new(),
            group_member_search: String::new(),
            new_bot_private: true,
            message_search_open: false,
            message_search: String::new(),
            selected_chats: Vec::new(),
            emoji_category: 0,
            emoji_search: String::new(),
            emoji_scroll: ScrollHandle::new(),
            anim_loop_running: false,
            last_tick: None,
        }
    }
}

impl FoldUi {
    pub fn show_dialog(&mut self, dialog: FoldDialog) {
        self.dialog = Some(dialog);
        self.dialog_motion.open();
    }

    pub fn close_dialog(&mut self) {
        if self.dialog.is_some() {
            self.dialog_motion.close();
        }
    }

    pub fn animating(&self) -> bool {
        self.dialog_motion.animating()
            || self.pill.active()
            || self.page_x.active_px()
            || self.dir_pill.active()
            || self.dir_x.active_px()
            || self.chat_x.active_px()
            || self.search_h.active()
            || self.msg_search_reveal.active()
            || self.sidebar_bounce.active()
            || self.messages_bounce.active()
            || self.settings_bounce.active()
            || self.directory_bounce.active()
    }

    pub fn mark_anim_start(&mut self) {
        if self.last_tick.is_none() {
            self.last_tick = Some(Instant::now());
        }
    }

    pub fn step_all(&mut self, messages_scroll: &ScrollHandle, menus: &mut Menus) -> bool {
        if !self.animating() && !menus.animating() {
            self.last_tick = None;
            return false;
        }
        let now = Instant::now();
        let dt = self
            .last_tick
            .map_or(0.008, |prev| now.duration_since(prev).as_secs_f32())
            .clamp(0.001, 0.033);
        self.last_tick = Some(now);

        let mut changed = false;
        if self.dialog_motion.animating() {
            if self.dialog_motion.finished_closing() {
                if self.dialog == Some(FoldDialog::Directory) {
                    self.directory_search.clear();
                    self.right_create = None;
                }
                self.dialog = None;
            }
            changed = true;
        }
        changed |= menus.step(dt);
        changed |= self.pill.step(dt, 320.0, 34.0);
        changed |= self.page_x.step_px(dt, 300.0, 34.0);
        changed |= self.dir_pill.step(dt, 320.0, 34.0);
        changed |= self.dir_x.step_px(dt, 300.0, 34.0);
        changed |= self.chat_x.step_px(dt, 320.0, 36.0);
        changed |= self.search_h.step(dt, 320.0, 36.0);
        changed |= self.msg_search_reveal.step(dt, 320.0, 36.0);
        changed |= self.sidebar_bounce.tick_handle(dt, &self.sidebar_scroll);
        self.messages_bounce
            .rebase(messages_scroll.offset().y.into());
        changed |= self.messages_bounce.tick_handle(dt, messages_scroll);
        changed |= self.settings_bounce.tick_handle(dt, &self.settings_scroll);
        changed |= self
            .directory_bounce
            .tick_handle(dt, &self.directory_scroll);
        if !self.animating() && !menus.animating() {
            self.last_tick = None;
        }
        changed
    }

    pub fn select_category(&mut self, categories: &[&'static str], index: usize) {
        let Some(&next) = categories.get(index) else {
            return;
        };
        let prev = categories
            .iter()
            .position(|&c| c == self.category)
            .unwrap_or(0);
        self.category = next;
        self.pill.target = index as f32;
        if index != prev {
            self.sidebar_bounce.snap_to(0.0);
            self.sidebar_scroll.set_offset(point(px(0.0), px(0.0)));
            self.page_x.value = if index > prev { 24.0 } else { -24.0 };
            self.page_x.target = 0.0;
            self.page_x.velocity = 0.0;
        }
    }

    pub fn select_directory_tab(&mut self, index: usize) {
        let prev = self.directory_tab;
        self.directory_tab = index.min(2);
        self.dir_pill.target = self.directory_tab as f32;
        if self.directory_tab != prev {
            self.directory_bounce.snap_to(0.0);
            self.directory_scroll.set_offset(point(px(0.0), px(0.0)));
            self.dir_x.value = if self.directory_tab > prev {
                24.0
            } else {
                -24.0
            };
            self.dir_x.target = 0.0;
            self.dir_x.velocity = 0.0;
        }
    }

    pub fn trigger_chat_slide(&mut self) {
        self.chat_x.value = 36.0;
        self.chat_x.target = 0.0;
        self.chat_x.velocity = 0.0;
    }
}

pub(crate) fn chat_categories(chats: &[ChatSummary]) -> Vec<&'static str> {
    let mut non_empty = Vec::new();
    if chats.iter().any(|c| c.kind == "group") {
        non_empty.push("Groups");
    }
    if chats.iter().any(|c| c.kind == "direct" && !c.is_bot_dm) {
        non_empty.push("People");
    }
    if chats.iter().any(|c| c.is_bot_dm) {
        non_empty.push("Bots");
    }
    if non_empty.len() < 2 {
        return vec!["All"];
    }
    let mut out = vec!["All"];
    out.extend(non_empty);
    out
}

pub(crate) fn chat_category(chat: &ChatSummary) -> &'static str {
    if chat.kind == "group" {
        "Groups"
    } else if chat.is_bot_dm {
        "Bots"
    } else {
        "People"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull_to_open(pull: &mut SearchPull, start: Instant) {
        for step in 0..5 {
            let time = start + Duration::from_millis(step * 24);
            let action = pull.on_scroll_at(28.0, true, false, time);
            if step < 4 {
                assert_eq!(action, SearchAction::None);
            } else {
                assert_eq!(action, SearchAction::Open);
            }
        }
    }

    #[test]
    fn search_pull_opens_once_and_locks_same_gesture() {
        let mut pull = SearchPull::default();
        let start = Instant::now();
        pull_to_open(&mut pull, start);
        for (ms, dy) in [(112, 84.0), (144, -84.0)] {
            let now = start + Duration::from_millis(ms);
            assert_eq!(pull.on_scroll_at(dy, true, true, now), SearchAction::None);
        }
    }

    #[test]
    fn search_pull_closes_on_fresh_scroll_up_or_down() {
        let mut pull = SearchPull::default();
        let start = Instant::now();
        for (ms, dy) in [(0, 28.0), (1200, -28.0)] {
            let t = start + Duration::from_millis(ms);
            pull_to_open(&mut pull, t);
            let close = t + Duration::from_millis(550);
            let action = pull.on_scroll_at(dy, dy > 0.0, true, close);
            assert_eq!(action, SearchAction::Close);
            for i in 1..=4 {
                let now = close + Duration::from_millis(i * 20);
                assert_eq!(
                    pull.on_scroll_at(84.0, true, false, now),
                    SearchAction::None
                );
            }
        }
    }

    #[test]
    fn search_pull_needs_sustained_input_at_the_top() {
        let mut pull = SearchPull::default();
        let start = Instant::now();
        for (ms, dy, top) in [
            (0, 500.0, true),
            (10, 500.0, true),
            (350, 60.0, true),
            (380, -1.0, true),
            (410, 84.0, true),
            (430, 84.0, true),
            (750, 84.0, false),
            (780, 84.0, true),
            (800, 84.0, true),
            (830, 84.0, true),
        ] {
            let now = start + Duration::from_millis(ms);
            assert_eq!(pull.on_scroll_at(dy, top, false, now), SearchAction::None);
        }
        let fresh = start + Duration::from_millis(1200);
        for i in 0..20 {
            let now = fresh + Duration::from_millis(i * 8);
            let action = pull.on_scroll_at(7.0, true, false, now);
            assert_eq!(action == SearchAction::Open, i == 19);
        }
    }

    #[test]
    fn smooth_scroll_interpolates_and_clamps_within_bounds() {
        let mut ph = ScrollPhysics::default();
        ph.on_wheel_values(-84.0, true, 0.0, 500.0);
        assert!(ph.scrolling());
        assert_eq!(ph.scroll.value, 0.0);
        assert_eq!(ph.scroll.target, -126.0);

        let mut last = 0.0_f32;
        for _ in 0..160 {
            let (_, y) = ph.tick_values(0.008, 500.0);
            if let Some(v) = y {
                assert!((-500.0..=0.0).contains(&v));
                last = v;
            }
        }
        assert!((last - (-126.0)).abs() < 0.2);

        // Overscrolling far past max must clamp strictly to -500 and trigger bounce.
        ph.on_wheel_values(-800.0, true, last, 500.0);
        assert_eq!(ph.scroll.target, -500.0);
        assert!(ph.bounce.velocity < 0.0);
    }

    #[test]
    fn long_scroll_settles_even_after_history_moves_the_viewport() {
        let mut ph = ScrollPhysics::default();
        ph.on_wheel_values(126., false, -660_000., 700_000.);
        ph.tick_values(0.008, 700_000.);
        let velocity = ph.scroll.velocity;
        ph.rebase(ph.scroll.value - 6600.);
        assert_eq!(ph.scroll.velocity, velocity);
        assert_eq!(ph.scroll.target, -666_474.);
        for _ in 0..180 {
            ph.tick_values(0.008, 706_600.);
        }
        assert!(!ph.active());
        assert_eq!(ph.scroll.value, -666_474.);
    }

    #[test]
    fn scroll_physics_bounces_without_teleport_and_settles() {
        let mut ph = ScrollPhysics::default();
        ph.on_wheel_values(84.0, true, 0.0, 200.0);
        assert_eq!(ph.offset(), 0.0);
        assert!(ph.bounce.velocity > 0.0);

        let mut peak = 0.0_f32;
        for _ in 0..180 {
            ph.tick_values(0.008, 200.0);
            peak = peak.max(ph.offset());
        }
        assert!(peak > 3.0 && peak <= 20.0);
        assert!(ph.offset().abs() < 0.1);
    }

    #[test]
    fn swipe_pager_switches_once_per_gesture() {
        let mut pager = SwipePager::default();
        let t0 = Instant::now();
        let s1 = pager.on_scroll_at(-50.0, t0);
        assert_eq!(s1, 1);
        let s2 = pager.on_scroll_at(-50.0, t0 + Duration::from_millis(20));
        assert_eq!(s2, 0);
        let s3 = pager.on_scroll_at(50.0, t0 + Duration::from_millis(350));
        assert_eq!(s3, -1);
    }

    #[test]
    fn chat_menu_fades_in_and_reverses_without_overshoot() {
        let mut ui = Menus::default();
        let id = Uuid::nil();
        ui.chat.show((point(px(10.), px(20.)), id));
        assert!(ui.animating());
        let mut prev = ui.chat.reveal();
        assert_eq!(prev, 0.);
        for _ in 0..10 {
            ui.step(0.016);
            let current = ui.chat.reveal();
            assert!(current >= prev && current <= 1.);
            prev = current;
        }
        assert_eq!(prev, 1.);
        assert!(!ui.animating());
        ui.close_chat();
        assert!(ui.step(0.03));
        assert!(ui.chat.visible().is_some());
        assert!((0.0..1.0).contains(&ui.chat.reveal()));
        ui.step(0.08);
        assert!(ui.chat.visible().is_none());
        assert!(!ui.animating());
        ui.chat.show((Point::default(), id));
        ui.step(0.04);
        let half_open = ui.chat.reveal();
        ui.close_chat();
        assert_eq!(half_open, ui.chat.reveal());
        ui.step(0.04);
        assert!(ui.chat.visible().is_none());
    }

    #[test]
    fn closing_menu_stops_accepting_actions_and_reopens_from_current_position() {
        let mut menu = Menu::default();
        menu.toggle(());
        menu.step(0.1);
        assert!(menu.close());
        assert!(!menu.close());
        assert_eq!(menu.visible(), Some(()));
        assert_eq!(menu.active(), None);
        menu.step(0.03);
        let before = (menu.reveal(), menu.shift());
        menu.toggle(());
        assert_eq!((menu.reveal(), menu.shift()), before);
        assert!(menu.step(0.02));
        assert!(menu.reveal() > before.0);
        menu.step(0.15);
        assert_eq!(menu.shift(), px(0.));
        assert!(!menu.animating());
    }

    #[test]
    fn replacing_a_message_menu_fades_out_before_showing_the_latest_choice() {
        use super::super::chat::Popup;
        let mut menus = Menus::default();
        let id = Uuid::nil();
        let message = Popup::Message(Point::default(), id);
        menus.message.show(message);
        menus.step(0.15);
        menus.message.show(Popup::Paste(Point::default()));
        menus.step(0.04);
        assert!(menus.message.visible() == Some(message));
        assert!(menus.message.reveal() < 1.);
        menus.message.show(Popup::Delete(id));
        menus.step(0.07);
        assert!(menus.message.visible() == Some(Popup::Delete(id)));
        assert_eq!(menus.message.reveal(), 0.);
        assert!(menus.animating());
        menus.step(0.15);
        assert!(!menus.animating());
        menus.message.show(message);
        menus.message.close();
        menus.step(0.11);
        assert!(menus.message.visible().is_none());
        assert!(!menus.animating());
    }

    #[test]
    fn open_menus_and_finished_exits_need_no_more_frames() {
        use super::super::{CallPopover, SettingsDropdown, hardware::Kind};
        let mut menus = Menus::default();
        menus.mute.show(());
        menus.multi_mute.show(());
        menus.attachments.show(());
        menus.emoji.show(());
        menus.create.show(());
        menus.settings.show(SettingsDropdown::Language);
        menus.devices.show(Kind::Input);
        menus.call.show(CallPopover::Volume);
        menus.sharing.show(CallPopover::Fps);
        menus.audio.show(());
        assert!(menus.animating());
        for _ in 0..16 {
            menus.step(0.01);
        }
        assert!(!menus.animating());
        assert!(!menus.step(0.01));
        menus.close_chat();
        menus.multi_mute.close();
        menus.attachments.close();
        menus.emoji.close();
        menus.create.close();
        menus.settings.close();
        menus.devices.close();
        menus.call.close();
        menus.sharing.close();
        menus.audio.close();
        assert!(menus.animating());
        for _ in 0..11 {
            menus.step(0.01);
        }
        assert!(!menus.step(0.01));
        assert!(!menus.animating());
        assert!(menus.devices.visible().is_none());
        assert!(menus.emoji.visible().is_none());
    }

    #[test]
    fn spring_converges_to_target() {
        let mut s = Spring {
            target: 2.0,
            ..Default::default()
        };
        for _ in 0..120 {
            s.step(0.016, 320.0, 34.0);
        }
        assert!((s.value - 2.0).abs() < 0.01);
    }
}
