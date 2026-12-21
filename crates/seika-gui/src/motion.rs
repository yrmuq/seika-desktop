use std::time::{Duration, Instant};

use gpui::{Pixels, Point, ScrollHandle};
use seika_core::models::{BotInfo, ChatSummary, DiscoverGroup};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CreatePane {
    Group,
    Bot,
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
        (self.value - self.target).abs() > 0.002 || self.velocity.abs() > 0.01
    }

    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32) -> bool {
        if !self.active() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let accel = (self.target - self.value) * stiffness - self.velocity * damping;
        self.velocity += accel * dt;
        self.value += self.velocity * dt;
        if !self.active() {
            self.value = self.target;
            self.velocity = 0.0;
        }
        true
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Overscroll {
    pub spring: Spring,
    pub pull_accum: f32,
    pub last_wheel: Option<Instant>,
}

impl Overscroll {
    pub fn kick(&mut self, delta_y: f32, at_top: bool, at_bottom: bool, search_open: bool) -> bool {
        let mut toggled = false;
        if (delta_y > 0.0 && at_top) || (delta_y < 0.0 && at_bottom) {
            self.last_wheel = Some(Instant::now());
            let next = (self.spring.value + delta_y * 0.28).clamp(-32.0, 32.0);
            self.spring.value = next;
            self.spring.target = 0.0;
            self.spring.velocity = delta_y * 0.8;
            if delta_y > 0.0 && at_top {
                self.pull_accum += delta_y;
                let threshold = if search_open { 42.0 } else { 78.0 };
                if self.pull_accum >= threshold {
                    self.pull_accum = 0.0;
                    toggled = true;
                }
            } else {
                self.pull_accum = 0.0;
            }
        } else if delta_y < 0.0 && search_open && at_top {
            self.pull_accum = 0.0;
        }
        toggled
    }

    pub fn active(&self) -> bool {
        self.spring.active() || self.last_wheel.is_some()
    }

    pub fn tick(&mut self, dt: f32) -> bool {
        if let Some(last) = self.last_wheel
            && last.elapsed() < Duration::from_millis(55)
        {
            return true;
        }
        self.last_wheel = None;
        self.pull_accum *= 0.82;
        if self.pull_accum < 1.0 {
            self.pull_accum = 0.0;
        }
        self.spring.step(dt, 290.0, 24.0)
    }
}

pub(crate) struct FoldUi {
    pub category: &'static str,
    pub sidebar_scroll: ScrollHandle,
    pub settings_scroll: ScrollHandle,
    pub directory_scroll: ScrollHandle,
    pub sidebar_bounce: Overscroll,
    pub messages_bounce: Overscroll,
    pub settings_bounce: Overscroll,
    pub directory_bounce: Overscroll,
    pub pill: Spring,
    pub page_x: Spring,
    pub dir_pill: Spring,
    pub dir_x: Spring,
    pub search_h: Spring,
    pub msg_search_h: Spring,
    pub horiz_accum: f32,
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
    pub last_tick: Instant,
}

impl Default for FoldUi {
    fn default() -> Self {
        Self {
            category: "All",
            sidebar_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            directory_scroll: ScrollHandle::new(),
            sidebar_bounce: Overscroll::default(),
            messages_bounce: Overscroll::default(),
            settings_bounce: Overscroll::default(),
            directory_bounce: Overscroll::default(),
            pill: Spring::default(),
            page_x: Spring::default(),
            dir_pill: Spring::default(),
            dir_x: Spring::default(),
            search_h: Spring::default(),
            msg_search_h: Spring::default(),
            horiz_accum: 0.0,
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
            last_tick: Instant::now(),
        }
    }
}

impl FoldUi {
    pub fn animating(&self) -> bool {
        self.pill.active()
            || self.page_x.active()
            || self.dir_pill.active()
            || self.dir_x.active()
            || self.search_h.active()
            || self.msg_search_h.active()
            || self.sidebar_bounce.active()
            || self.messages_bounce.active()
            || self.settings_bounce.active()
            || self.directory_bounce.active()
    }

    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.004, 0.04);
        self.last_tick = now;
        let mut changed = false;
        changed |= self.pill.step(dt, 360.0, 30.0);
        changed |= self.page_x.step(dt, 340.0, 29.0);
        changed |= self.dir_pill.step(dt, 360.0, 30.0);
        changed |= self.dir_x.step(dt, 340.0, 29.0);
        changed |= self.search_h.step(dt, 380.0, 32.0);
        changed |= self.msg_search_h.step(dt, 380.0, 32.0);
        changed |= self.sidebar_bounce.tick(dt);
        changed |= self.messages_bounce.tick(dt);
        changed |= self.settings_bounce.tick(dt);
        changed |= self.directory_bounce.tick(dt);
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
            self.page_x.value = if index > prev { 36.0 } else { -36.0 };
            self.page_x.target = 0.0;
            self.page_x.velocity = 0.0;
        }
    }

    pub fn select_directory_tab(&mut self, index: usize) {
        let prev = self.directory_tab;
        self.directory_tab = index.min(2);
        self.dir_pill.target = self.directory_tab as f32;
        if self.directory_tab != prev {
            self.dir_x.value = if self.directory_tab > prev {
                32.0
            } else {
                -32.0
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
    fn overscroll_triggers_search_only_at_top_threshold() {
        let mut ov = Overscroll::default();
        assert!(!ov.kick(30.0, true, false, false));
        assert!(!ov.kick(30.0, true, false, false));
        assert!(ov.kick(30.0, true, false, false));
        assert!(!ov.kick(-90.0, false, true, false));
    }

    #[test]
    fn spring_converges_to_target() {
        let mut s = Spring {
            target: 2.0,
            ..Default::default()
        };
        for _ in 0..120 {
            s.step(0.016, 360.0, 30.0);
        }
        assert!((s.value - 2.0).abs() < 0.01);
    }
}
