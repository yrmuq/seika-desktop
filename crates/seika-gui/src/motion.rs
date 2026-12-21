use std::time::{Duration, Instant};

use gpui::{Pixels, Point, ScrollHandle};
use seika_core::models::{BotInfo, ChatSummary, DiscoverGroup};
use uuid::Uuid;

const MAX_SUBSTEP_SECS: f32 = 0.004;
const GESTURE_IDLE_GAP: Duration = Duration::from_millis(180);
const SEARCH_COOLDOWN: Duration = Duration::from_millis(320);
const SWIPE_COOLDOWN: Duration = Duration::from_millis(260);
const SEARCH_OPEN_THRESHOLD: f32 = 60.0;
const SEARCH_CLOSE_THRESHOLD: f32 = 18.0;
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
    pub smooth_y: Spring,
    last_offset_y: Option<f32>,
    line_scroll_pending: bool,
}

impl ScrollPhysics {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn reset_smooth(&mut self) {
        self.smooth_y.snap(0.0);
        self.last_offset_y = None;
        self.line_scroll_pending = false;
    }

    pub fn clear_pending_smooth(&mut self) {
        self.line_scroll_pending = false;
    }

    pub fn on_wheel(&mut self, delta_y: f32, is_lines: bool, at_top: bool, at_bottom: bool) {
        if is_lines {
            self.line_scroll_pending = true;
        }
        if (delta_y > 0.0 && at_top) || (delta_y < 0.0 && at_bottom) {
            let resist = 1.0 / (1.0 + self.bounce.value.abs() / 14.0);
            let gain = if is_lines { 4.8 } else { 7.2 };
            let impulse = (delta_y * gain).clamp(-340.0, 340.0);
            self.bounce.target = 0.0;
            self.bounce.velocity = (self.bounce.velocity + impulse * resist).clamp(-420.0, 420.0);
        }
    }

    pub fn sync_offset(&mut self, offset_y: f32) {
        if self.line_scroll_pending {
            if let Some(prev) = self.last_offset_y {
                let jumped = offset_y - prev;
                if jumped.abs() > 1.0 {
                    self.smooth_y.target = 0.0;
                    self.smooth_y.value = (self.smooth_y.value - jumped).clamp(-160.0, 160.0);
                }
            }
            self.line_scroll_pending = false;
        }
        self.last_offset_y = Some(offset_y);
    }

    pub fn active(&self) -> bool {
        self.bounce.active_px() || self.smooth_y.active_px() || self.line_scroll_pending
    }

    pub fn visual_offset(&self) -> f32 {
        self.bounce.value + self.smooth_y.value
    }

    pub fn tick(&mut self, dt: f32) -> bool {
        let mut changed = false;
        changed |= self.bounce.step_px(dt, 240.0, 29.0);
        self.bounce.value = self.bounce.value.clamp(-26.0, 26.0);
        changed |= self.smooth_y.step_px(dt, 340.0, 37.0);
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
    pub search_h: Spring,
    pub msg_search_h: Spring,
    pub directory_open: bool,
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
    pub select_confirm_delete: bool,
    pub chat_context_menu: Option<(Point<Pixels>, Uuid, bool)>,
    pub composer_plus_menu: bool,
    pub share_picker: Option<&'static str>,
    last_tick: Option<Instant>,
    last_settings_tick: Option<Instant>,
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
            search_h: Spring::default(),
            msg_search_h: Spring::default(),
            directory_open: false,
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
            select_confirm_delete: false,
            chat_context_menu: None,
            composer_plus_menu: false,
            share_picker: None,
            last_tick: None,
            last_settings_tick: None,
        }
    }
}

impl FoldUi {
    pub fn animating(&self) -> bool {
        self.pill.active()
            || self.page_x.active_px()
            || self.dir_pill.active()
            || self.dir_x.active_px()
            || self.search_h.active()
            || self.msg_search_h.active()
            || self.sidebar_bounce.active()
            || self.messages_bounce.active()
            || self.directory_bounce.active()
    }

    pub fn settings_animating(&self) -> bool {
        self.settings_bounce.active()
    }

    pub fn tick_frame(&mut self) -> bool {
        let sidebar_y: f32 = self.sidebar_scroll.offset().y.into();
        self.sidebar_bounce.sync_offset(sidebar_y);
        let dir_y: f32 = self.directory_scroll.offset().y.into();
        self.directory_bounce.sync_offset(dir_y);

        if !self.animating() {
            self.last_tick = None;
            return false;
        }
        let now = Instant::now();
        let Some(prev) = self.last_tick else {
            self.last_tick = Some(now);
            return true;
        };
        let dt = now.duration_since(prev).as_secs_f32().clamp(0.001, 0.033);
        self.last_tick = Some(now);

        let mut changed = false;
        changed |= self.pill.step(dt, 320.0, 34.0);
        changed |= self.page_x.step_px(dt, 300.0, 34.0);
        changed |= self.dir_pill.step(dt, 320.0, 34.0);
        changed |= self.dir_x.step_px(dt, 300.0, 34.0);
        changed |= self.search_h.step(dt, 320.0, 36.0);
        changed |= self.msg_search_h.step(dt, 320.0, 36.0);
        changed |= self.sidebar_bounce.tick(dt);
        changed |= self.messages_bounce.tick(dt);
        changed |= self.directory_bounce.tick(dt);
        if !self.animating() {
            self.last_tick = None;
        }
        changed
    }

    pub fn tick_settings_frame(&mut self) -> bool {
        let settings_y: f32 = self.settings_scroll.offset().y.into();
        self.settings_bounce.sync_offset(settings_y);

        if !self.settings_animating() {
            self.last_settings_tick = None;
            return false;
        }
        let now = Instant::now();
        let Some(prev) = self.last_settings_tick else {
            self.last_settings_tick = Some(now);
            return true;
        };
        let dt = now.duration_since(prev).as_secs_f32().clamp(0.001, 0.033);
        self.last_settings_tick = Some(now);

        let changed = self.settings_bounce.tick(dt);
        if !self.settings_animating() {
            self.last_settings_tick = None;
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
            self.sidebar_bounce.reset_smooth();
            self.page_x.value = if index > prev { 28.0 } else { -28.0 };
            self.page_x.target = 0.0;
            self.page_x.velocity = 0.0;
        }
    }

    pub fn select_directory_tab(&mut self, index: usize) {
        let prev = self.directory_tab;
        self.directory_tab = index.min(2);
        self.dir_pill.target = self.directory_tab as f32;
        if self.directory_tab != prev {
            self.directory_bounce.reset_smooth();
            self.dir_x.value = if self.directory_tab > prev {
                26.0
            } else {
                -26.0
            };
            self.dir_x.target = 0.0;
            self.dir_x.velocity = 0.0;
        }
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
        assert_eq!(pull.on_scroll_at(32.0, true, false, t0), SearchAction::None);
        assert_eq!(
            pull.on_scroll_at(32.0, true, false, t0 + Duration::from_millis(16)),
            SearchAction::Open
        );
        // Remaining momentum in the same gesture must never immediately close search.
        assert_eq!(
            pull.on_scroll_at(84.0, true, true, t0 + Duration::from_millis(32)),
            SearchAction::None
        );
        assert_eq!(
            pull.on_scroll_at(-84.0, true, true, t0 + Duration::from_millis(64)),
            SearchAction::None
        );
    }

    #[test]
    fn search_pull_closes_on_fresh_scroll_up_or_down() {
        let mut pull = SearchPull::default();
        let t0 = Instant::now();
        assert_eq!(pull.on_scroll_at(84.0, true, false, t0), SearchAction::Open);

        // Fresh upward scroll after idle + cooldown closes search and locks.
        let t1 = t0 + Duration::from_millis(400);
        assert_eq!(pull.on_scroll_at(28.0, true, true, t1), SearchAction::Close);
        assert_eq!(
            pull.on_scroll_at(84.0, true, false, t1 + Duration::from_millis(20)),
            SearchAction::None
        );

        // Re-open, then close with downward scroll.
        let t2 = t1 + Duration::from_millis(400);
        assert_eq!(pull.on_scroll_at(84.0, true, false, t2), SearchAction::Open);
        let t3 = t2 + Duration::from_millis(400);
        assert_eq!(
            pull.on_scroll_at(-28.0, false, true, t3),
            SearchAction::Close
        );
    }

    #[test]
    fn search_pull_ignores_momentum_hitting_top_from_mid_list() {
        let mut pull = SearchPull::default();
        let t0 = Instant::now();
        assert_eq!(
            pull.on_scroll_at(84.0, false, false, t0),
            SearchAction::None
        );
        assert_eq!(
            pull.on_scroll_at(84.0, true, false, t0 + Duration::from_millis(30)),
            SearchAction::None
        );
    }

    #[test]
    fn scroll_physics_bounces_without_teleport_and_settles() {
        let mut ph = ScrollPhysics::default();
        ph.on_wheel(84.0, true, true, false);
        assert_eq!(ph.bounce.value, 0.0);
        assert!(ph.bounce.velocity > 0.0);

        let mut peak = 0.0_f32;
        for _ in 0..180 {
            ph.tick(0.008);
            peak = peak.max(ph.bounce.value);
        }
        assert!(peak > 4.0 && peak <= 26.0);
        assert!(ph.bounce.value.abs() < 0.1);
    }

    #[test]
    fn swipe_pager_switches_once_per_gesture() {
        let mut pager = SwipePager::default();
        let t0 = Instant::now();
        assert_eq!(pager.on_scroll_at(-50.0, t0), 1);
        assert_eq!(pager.on_scroll_at(-50.0, t0 + Duration::from_millis(20)), 0);
        assert_eq!(
            pager.on_scroll_at(50.0, t0 + Duration::from_millis(350)),
            -1
        );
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
