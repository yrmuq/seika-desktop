use super::*;
use chrono::{DateTime, Utc};
use seika_core::models::ChatMember;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    User(Uuid),
    Group(Uuid),
}

#[derive(Default)]
pub(crate) struct Activity {
    pub read: Option<Uuid>,
    last_read: Option<oneshot::Receiver<bool>>,
    retry: Option<Instant>,
    pub typing: HashMap<(Uuid, Uuid), (&'static str, Instant)>,
    draft: Option<(Uuid, usize, &'static str, Instant)>,
    animation: usize,
    last_second: i64,
    pub hover: Option<Uuid>,
    pub avatars: HashMap<Uuid, AvatarImage>,
    pub group_avatars: HashMap<Uuid, AvatarImage>,
    fetching: HashMap<Face, oneshot::Receiver<Option<AvatarImage>>>,
    attempted: HashSet<Face>,
}
impl SeikaApp {
    pub(super) fn apply_call_message(&mut self, msg: ChatMessage) {
        let Some(history) = msg.call_history.as_ref() else {
            return;
        };
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == msg.chat_id) {
            if chat.last_message_at.is_none_or(|t| t <= msg.created_at)
                && chat
                    .last_call_history
                    .as_ref()
                    .is_none_or(|old| history.supersedes(old))
            {
                chat.last_message_at = Some(msg.created_at);
                chat.last_message_preview = None;
                chat.last_call_history = Some(history.clone());
                chat.last_message_from_bot = false;
                chat.last_message_is_mine = false;
            }
        } else {
            self.refresh_workspace();
        }
        if self.selected_chat_id != Some(msg.chat_id) {
            return;
        }
        self.chat.record_change(&msg, true);
        if let Some(existing) = self.messages.iter_mut().find(|m| m.id == msg.id) {
            if existing
                .call_history
                .as_ref()
                .is_none_or(|old| history.supersedes(old))
            {
                *existing = msg;
            }
        } else {
            let i = self.messages.partition_point(|m| m.id < msg.id);
            self.messages.insert(i, msg);
            if i + 1 == self.messages.len() && !self.chat.away {
                self.follow_bottom();
            }
        }
    }

    pub(super) fn activity_event(&mut self, ev: WsEvent) {
        let data = ev.payload;
        let (Ok(chat), Ok(user)) = (
            serde_json::from_value::<Uuid>(data["chat_id"].clone()),
            serde_json::from_value::<Uuid>(data["user_id"].clone()),
        ) else {
            return;
        };
        if ev.event_type == "chat.read" {
            if self.session.as_ref().is_some_and(|s| s.user.id == user) {
                self.refresh_chat_list()
            }
            if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat)
                && let Some(m) = chat.members.iter_mut().find(|m| m.user_id == user)
                && let Ok(at) = serde_json::from_value::<DateTime<Utc>>(data["at"].clone())
            {
                m.last_read_at = m.last_read_at.max(Some(at));
            }
        } else {
            let action = match data["action"].as_str() {
                Some("typing") => "typing",
                Some("erasing") => "erasing",
                _ => {
                    self.activity.typing.remove(&(chat, user));
                    return;
                }
            };
            self.activity
                .typing
                .insert((chat, user), (action, Instant::now()));
        }
    }

    pub(super) fn read_visible(&mut self) {
        let Some(end) = self.visible_end() else {
            return;
        };
        let (Some(chat), Some(msg), Some(client)) = (
            self.selected_chat_id,
            self.messages.get(end),
            self.client.as_ref(),
        ) else {
            return;
        };
        if msg.chat_id != chat
            || self.activity.read == Some(msg.id)
            || self.activity.last_read.is_some()
            || self.activity.retry.is_some()
        {
            return;
        }
        let me = self.session.as_ref().map(|s| s.user.id);
        let at = msg.created_at;
        let through = msg.id;
        self.activity.read = Some(through);
        let client = client.clone();
        let (tx, rx) = oneshot::channel();
        self.activity.last_read = Some(rx);
        self.rt.spawn(async move {
            let _ = tx.send(client.mark_chat_read(chat, through).await.is_ok());
        });
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat)
            && chat.unread_count > 0
        {
            chat.unread_count = chat.unread_count.min(
                self.messages[end + 1..]
                    .iter()
                    .filter(|m| {
                        m.created_at > at && m.sender_user_id != me && m.call_history.is_none()
                    })
                    .count() as i64,
            );
            self.lists.touch(chat.id);
            self.sync_taskbar_badge();
        }
    }

    pub(super) fn finish_typing(&mut self, chat: Uuid) {
        if let Some((id, _, action, _)) = self.activity.draft.take()
            && id == chat
            && action != "idle"
        {
            self.send_activity(chat, "idle");
        }
    }

    fn send_activity(&self, chat: Uuid, action: &'static str) {
        if let Some(client) = self.client.clone() {
            self.rt.spawn(async move {
                let _ = client.typing(chat, action).await;
            });
        }
    }

    pub(super) fn tick_activity(&mut self) -> bool {
        let mut changed = false;
        let second = Utc::now().timestamp();
        if self.activity.last_second != second {
            self.activity.last_second = second;
            changed = self
                .messages
                .iter()
                .any(|m| m.call_history.as_ref().is_some_and(|h| h.active));
        }
        if let Some(rx) = self.activity.last_read.as_mut()
            && let result = rx.try_recv()
            && !matches!(result, Err(TryRecvError::Empty))
        {
            if !matches!(result, Ok(true)) {
                self.activity.read = None;
                self.activity.retry = Some(Instant::now());
            }
            self.activity.last_read = None;
            changed = true;
        }
        if self
            .activity
            .retry
            .is_some_and(|t| t.elapsed().as_secs() >= 4)
        {
            self.activity.retry = None;
            changed = true;
        }
        if !self.activity.typing.is_empty() {
            let size = self.activity.typing.len();
            self.activity
                .typing
                .retain(|_, (_, t)| t.elapsed().as_secs() < 3);
            let phase = (Utc::now().timestamp_millis() / 350 % 3) as usize;
            changed |= size != self.activity.typing.len() || self.activity.animation != phase;
            self.activity.animation = phase;
        }
        if let Some(chat) = self.selected_chat_id {
            let len = self.message_draft.chars().count();
            let (old, n, action, t) =
                self.activity
                    .draft
                    .unwrap_or((chat, 0, "idle", Instant::now()));
            if old != chat {
                if action != "idle" {
                    self.send_activity(old, "idle");
                }
                self.activity.draft = Some((chat, len, "idle", Instant::now()));
            } else if n != len {
                let next = if len < n { "erasing" } else { "typing" };
                let send = next != action || t.elapsed().as_millis() > 900;
                if send {
                    self.send_activity(chat, next);
                }
                self.activity.draft =
                    Some((chat, len, next, if send { Instant::now() } else { t }));
            }
        }
        let act = &mut self.activity;
        act.fetching.retain(|id, rx| match rx.try_recv() {
            Ok(Some(image)) => {
                match *id {
                    Face::User(user) => act.avatars.insert(user, image),
                    Face::Group(chat) => act.group_avatars.insert(chat, image),
                };
                changed = true;
                false
            }
            Err(TryRecvError::Empty) => true,
            _ => false,
        });
        changed
    }

    pub(crate) fn load_faces(&mut self, ids: Vec<Uuid>) {
        self.load_avatars(ids.into_iter().map(Face::User));
    }

    pub(crate) fn invalidate_group_avatar(&mut self, id: Uuid) {
        self.activity.attempted.remove(&Face::Group(id));
        self.activity.fetching.remove(&Face::Group(id));
        if let Some(old) = self.activity.group_avatars.remove(&id) {
            old.retire(&mut self.retired_images);
        }
    }

    pub(crate) fn load_group_avatars(&mut self, ids: HashSet<Uuid>) {
        let keep = |key: &Face| !matches!(key, Face::Group(id) if !ids.contains(id));
        for (_, old) in self
            .activity
            .group_avatars
            .extract_if(|id, _| !ids.contains(id))
        {
            old.retire(&mut self.retired_images);
        }
        self.activity.attempted.retain(keep);
        self.activity.fetching.retain(|key, _| keep(key));
        self.load_avatars(ids.into_iter().map(Face::Group));
    }

    fn load_avatars(&mut self, ids: impl Iterator<Item = Face>) {
        let Some(client) = &self.client else { return };
        for id in ids {
            if !self.activity.attempted.insert(id) {
                continue;
            }
            let (tx, rx) = oneshot::channel();
            self.activity.fetching.insert(id, rx);
            let c = client.clone();
            let scope = self.cache_scope();
            self.rt.spawn(async move {
                static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
                let Ok(_permit) = LIMIT.acquire().await else {
                    return;
                };
                if tx.is_closed() {
                    return;
                }
                let id = match id {
                    Face::User(id) => id,
                    Face::Group(id) => {
                        // Group pictures are scoped to this session and never stored on disk.
                        let image = c
                            .fetch_chat_avatar(id)
                            .await
                            .ok()
                            .and_then(|b| build_avatar_image(&b));
                        let _ = tx.send(image);
                        return;
                    }
                };
                let cache_key = format!("{scope}/user-{id}");
                let ck_read = cache_key.clone();
                let cached = tokio::task::spawn_blocking(move || {
                    crate::cache::read_fresh(
                        "avatars",
                        &ck_read,
                        crate::cache::AVATAR_MAX_BYTES,
                        crate::cache::AVATAR_TTL,
                    )
                })
                .await
                .ok()
                .flatten();
                let bytes = match cached {
                    Some(b) => Some(b),
                    None => match c.fetch_user_avatar(id).await {
                        Ok(fresh) => {
                            let ck_write = cache_key.clone();
                            let copy = fresh.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                crate::cache::write("avatars", &ck_write, &copy);
                            })
                            .await;
                            Some(fresh)
                        }
                        Err(_) => {
                            let ck_stale = cache_key.clone();
                            tokio::task::spawn_blocking(move || {
                                crate::cache::read(
                                    "avatars",
                                    &ck_stale,
                                    crate::cache::AVATAR_MAX_BYTES,
                                )
                            })
                            .await
                            .ok()
                            .flatten()
                        }
                    },
                };
                let image = bytes.and_then(|b| build_avatar_image(&b));
                let _ = tx.send(image);
            });
        }
    }

    pub(crate) fn typing_status(&self, chat: &ChatSummary) -> Option<String> {
        let mut parts = vec![];
        for m in &chat.members {
            if let Some((action, _)) = self.activity.typing.get(&(chat.id, m.user_id)) {
                let label = self.i18n.t(if *action == "typing" { 242 } else { 243 });
                parts.push(if chat.kind == "group" {
                    format!("{} {label}", m.display_name)
                } else {
                    label.to_string()
                });
            }
        }
        (!parts.is_empty()).then(|| {
            format!(
                "{}{}",
                parts.join(", "),
                ".".repeat(1 + self.activity.animation)
            )
        })
    }
}

pub(crate) fn all_read(members: &[ChatMember], author: Uuid, at: DateTime<Utc>) -> bool {
    let mut recipients = members
        .iter()
        .filter(|m| m.user_id != author && m.joined_at.is_none_or(|t| t <= at))
        .peekable();
    recipients.peek().is_some() && recipients.all(|m| m.last_read_at.is_some_and(|t| t >= at))
}

pub(crate) fn readers<'a>(
    members: &'a [ChatMember],
    msg: &ChatMessage,
    group: bool,
) -> (&'static str, Vec<&'a ChatMember>) {
    let targets: Vec<_> = members
        .iter()
        .filter(|m| {
            Some(m.user_id) != msg.sender_user_id && m.joined_at.is_none_or(|t| t <= msg.created_at)
        })
        .collect();
    let total = targets.len();
    let read: Vec<_> = targets
        .into_iter()
        .filter(|m| m.last_read_at.is_some_and(|t| t >= msg.created_at))
        .collect();
    let mark = if read.is_empty() {
        "−"
    } else if group && read.len() == total {
        "✓✓"
    } else {
        "✓"
    };
    (mark, read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};
    #[test]
    fn read_receipts_exclude_author_and_newcomers() {
        let now = Utc::now();
        let author = Uuid::now_v7();
        let msg:ChatMessage=from_value(json!({"chat_id":Uuid::now_v7(),"id":Uuid::now_v7(),"sender_user_id":author,"body":"ok","created_at":now})).unwrap();
        let person = |id| {
            from_value::<ChatMember>(json!({"user_id":id,"username":"peer","display_name":"Peer","online":false,"is_founder":false,"eligible_owner_successor":false})).unwrap()
        };
        let mut members = vec![
            person(author),
            person(Uuid::now_v7()),
            person(Uuid::now_v7()),
            person(Uuid::now_v7()),
        ];
        members[0].last_read_at = Some(now);
        members[3].joined_at = Some(now + chrono::Duration::seconds(1));
        members[1].last_read_at = Some(now - chrono::Duration::seconds(1));
        assert_eq!(readers(&members, &msg, true).0, "−");
        members[1].last_read_at = Some(now);
        assert_eq!(readers(&members[..2], &msg, false).0, "✓");
        let (mark, read) = readers(&members, &msg, true);
        assert_eq!(mark, "✓");
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].user_id, members[1].user_id);
        assert!(!all_read(&members, msg.sender_user_id.unwrap(), now));
        members[2].last_read_at = Some(now);
        assert!(all_read(&members, msg.sender_user_id.unwrap(), now));
        assert!(!all_read(&[], msg.sender_user_id.unwrap(), now));
        assert_eq!(readers(&members, &msg, true).0, "✓✓");
    }
}
