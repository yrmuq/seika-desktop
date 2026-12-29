use std::time::{Duration, Instant};

use gpui::{Pixels, Point, ScrollHandle, point, px};
use seika_core::models::{BotInfo, ChatSummary, DiscoverGroup};
use uuid::Uuid;

const MAX_SUBSTEP_SECS: f32 = 0.004;
const GESTURE_IDLE_GAP: Duration = Duration::from_millis(240);
const SEARCH_COOLDOWN: Duration = Duration::from_millis(380);
const SWIPE_COOLDOWN: Duration = Duration::from_millis(260);
const SEARCH_OPEN_THRESHOLD: f32 = 45.0;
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
    scroll_stiffness: f32,
    scroll_damping: f32,
}

impl ScrollPhysics {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn snap_to(&mut self, y: f32) {
        self.scroll.snap(y);
        self.scroll_active = false;
    }

    pub fn scrolling(&self) -> bool {
        self.scroll_active
    }

    pub fn on_wheel_values(&mut self, delta_y: f32, is_lines: bool, cur_y: f32, max_y: f32) {
        let max = max_y.max(0.0);
        if !self.scroll_active {
            self.scroll.snap(cur_y.clamp(-max, 0.0));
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
            let moved = self.scroll.step_px(dt, st, dp);
            self.scroll.value = self.scroll.value.clamp(-max, 0.0);
            self.scroll_active = self.scroll.active_px();
            next_scroll = Some(self.scroll.value);
            changed |= moved;
        }
        (changed, next_scroll)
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
            self.pull_accum += delta_y;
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
    pub select_mute_menu: bool,
    menu_progress: f32,
    pub menu_closing: bool,
    pub chat_context_menu: Option<(Point<Pixels>, Uuid, bool)>,
    pub composer_plus_menu: bool,
    pub emoji_picker: bool,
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
            select_mute_menu: false,
            menu_progress: 0.,
            menu_closing: false,
            chat_context_menu: None,
            composer_plus_menu: false,
            emoji_picker: false,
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

    pub fn open_chat_menu(&mut self, pos: Point<Pixels>, id: Uuid) {
        self.chat_context_menu = Some((pos, id, false));
        self.menu_progress = 0.;
        self.menu_closing = false;
    }

    pub fn close_chat_menu(&mut self) {
        self.menu_closing = self.chat_context_menu.is_some();
    }

    pub fn menu_reveal(&self) -> f32 {
        let t = self.menu_progress;
        t * t * (3. - 2. * t)
    }

    fn step_chat_menu(&mut self, dt: f32) -> bool {
        if self.chat_context_menu.is_none() || (!self.menu_closing && self.menu_progress >= 1.) {
            return false;
        }
        if self.menu_closing {
            self.menu_progress = (self.menu_progress - dt / 0.105).max(0.);
            if self.menu_progress == 0. {
                self.chat_context_menu = None;
                self.menu_closing = false;
            }
        } else {
            self.menu_progress = (self.menu_progress + dt / 0.145).min(1.);
        }
        true
    }

    pub fn animating(&self) -> bool {
        self.dialog_motion.animating()
            || (self.chat_context_menu.is_some() && (self.menu_closing || self.menu_progress < 1.))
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

    pub fn step_all(&mut self, messages_scroll: &ScrollHandle) -> bool {
        if !self.animating() {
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
        changed |= self.step_chat_menu(dt);
        changed |= self.pill.step(dt, 320.0, 34.0);
        changed |= self.page_x.step_px(dt, 300.0, 34.0);
        changed |= self.dir_pill.step(dt, 320.0, 34.0);
        changed |= self.dir_x.step_px(dt, 300.0, 34.0);
        changed |= self.chat_x.step_px(dt, 320.0, 36.0);
        changed |= self.search_h.step(dt, 320.0, 36.0);
        changed |= self.msg_search_reveal.step(dt, 320.0, 36.0);
        changed |= self.sidebar_bounce.tick_handle(dt, &self.sidebar_scroll);
        changed |= self.messages_bounce.tick_handle(dt, messages_scroll);
        changed |= self.settings_bounce.tick_handle(dt, &self.settings_scroll);
        changed |= self
            .directory_bounce
            .tick_handle(dt, &self.directory_scroll);
        if !self.animating() {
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

    #[test]
    fn search_pull_opens_once_and_locks_same_gesture() {
        let mut pull = SearchPull::default();
        let t0 = Instant::now();
        let r0 = pull.on_scroll_at(28.0, true, false, t0);
        assert_eq!(r0, SearchAction::None);
        let r1 = pull.on_scroll_at(28.0, true, false, t0 + Duration::from_millis(16));
        assert_eq!(r1, SearchAction::Open);
        let r2 = pull.on_scroll_at(84.0, true, true, t0 + Duration::from_millis(32));
        assert_eq!(r2, SearchAction::None);
        let r3 = pull.on_scroll_at(-84.0, true, true, t0 + Duration::from_millis(64));
        assert_eq!(r3, SearchAction::None);
    }

    #[test]
    fn search_pull_closes_on_fresh_scroll_up_or_down() {
        let mut pull = SearchPull::default();
        let t0 = Instant::now();
        let open1 = pull.on_scroll_at(56.0, true, false, t0);
        assert_eq!(open1, SearchAction::Open);

        let t1 = t0 + Duration::from_millis(450);
        let close_up = pull.on_scroll_at(28.0, true, true, t1);
        assert_eq!(close_up, SearchAction::Close);
        let tail = pull.on_scroll_at(84.0, true, false, t1 + Duration::from_millis(20));
        assert_eq!(tail, SearchAction::None);

        let t2 = t1 + Duration::from_millis(450);
        let open2 = pull.on_scroll_at(56.0, true, false, t2);
        assert_eq!(open2, SearchAction::Open);
        let t3 = t2 + Duration::from_millis(450);
        let close_down = pull.on_scroll_at(-28.0, false, true, t3);
        assert_eq!(close_down, SearchAction::Close);
    }

    #[test]
    fn search_pull_ignores_momentum_hitting_top_from_mid_list() {
        let mut pull = SearchPull::default();
        let t0 = Instant::now();
        let mid = pull.on_scroll_at(84.0, false, false, t0);
        assert_eq!(mid, SearchAction::None);
        let hit = pull.on_scroll_at(84.0, true, false, t0 + Duration::from_millis(30));
        assert_eq!(hit, SearchAction::None);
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
        let mut ui = FoldUi::default();
        let id = Uuid::nil();
        ui.open_chat_menu(point(px(10.), px(20.)), id);
        assert!(ui.animating());
        let mut prev = ui.menu_reveal();
        assert_eq!(prev, 0.);
        for _ in 0..10 {
            ui.step_chat_menu(0.016);
            let current = ui.menu_reveal();
            assert!(current >= prev && current <= 1.);
            prev = current;
        }
        assert_eq!(prev, 1.);
        assert!(!ui.animating());
        ui.close_chat_menu();
        assert!(ui.step_chat_menu(0.03));
        assert!(ui.chat_context_menu.is_some());
        assert!((0.0..1.0).contains(&ui.menu_reveal()));
        ui.step_chat_menu(0.08);
        assert!(ui.chat_context_menu.is_none());
        assert!(!ui.animating());
        ui.open_chat_menu(Point::default(), id);
        ui.step_chat_menu(0.04);
        let half_open = ui.menu_reveal();
        ui.close_chat_menu();
        assert_eq!(half_open, ui.menu_reveal());
        ui.step_chat_menu(0.04);
        assert!(ui.chat_context_menu.is_none());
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
