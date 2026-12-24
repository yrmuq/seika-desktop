use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerMeta {
    pub protocol_version: u32,
    pub version: String,
    pub registration_mode: String,
    pub max_file_size_mb: u64,
    pub file_ttl_days: u64,
    pub push_modes: Vec<String>,
    pub livekit_url: String,
    pub vote_min_membership_hours: i64,
    pub vote_duration_hours: i64,
    pub owner_transfer_active_days: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthChallenge {
    pub status: String,
    pub challenge_token: String,
    pub totp_secret: Option<String>,
    pub totp_uri: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UserInfo {
    pub gender: Option<String>,
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub is_root: bool,
    #[serde(default)]
    pub online: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthSession {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub user: UserInfo,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatMember {
    pub last_seen_at: Option<DateTime<Utc>>,
    pub last_seen_form: Option<String>,
    pub joined_at: Option<DateTime<Utc>>,
    pub last_read_at: Option<DateTime<Utc>>,
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub is_founder: bool,
    pub online: bool,
    pub eligible_owner_successor: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatBot {
    pub bot_id: Uuid,
    #[serde(default)]
    pub username: String,
    pub name: String,
    pub owner_id: Uuid,
    pub avatar_url: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatSummary {
    pub id: Uuid,
    pub kind: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub governance_mode: String,
    pub owner_id: Option<Uuid>,
    #[serde(default = "default_true")]
    pub is_private: bool,
    pub active_call_id: Option<Uuid>,
    #[serde(default)]
    pub is_bot_dm: bool,
    #[serde(default)]
    pub unread_count: i64,
    #[serde(default)]
    pub manual_unread: bool,
    #[serde(default)]
    pub muted_until: i64,
    #[serde(default)]
    pub cleared_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_message_preview: Option<String>,
    pub last_call_history: Option<CallHistory>,
    #[serde(default)]
    pub last_message_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_message_from_bot: bool,
    #[serde(default)]
    pub members: Vec<ChatMember>,
    #[serde(default)]
    pub bots: Vec<ChatBot>,
}

impl ChatSummary {
    pub fn muted(&self) -> bool {
        self.muted_until == -1 || self.muted_until > Utc::now().timestamp()
    }
    pub fn unread_total(&self) -> i64 {
        self.unread_count.max(i64::from(self.manual_unread))
    }
    pub fn has_unread(&self) -> bool {
        self.unread_total() > 0
    }
    pub fn shareable_by(&self, uid: Uuid) -> bool {
        self.kind == "group"
            && (!self.is_private
                || self.governance_mode == "communist"
                || self.owner_id == Some(uid))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DiscoverGroup {
    pub id: Uuid,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub governance_mode: String,
    pub owner_id: Option<Uuid>,
    #[serde(default = "default_true")]
    pub is_private: bool,
    #[serde(default)]
    pub member_count: i64,
    #[serde(default)]
    pub is_member: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ShareCard {
    pub kind: String,
    pub id: Uuid,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub member_count: i64,
    #[serde(default)]
    pub is_member: bool,
    #[serde(default = "default_true")]
    pub is_private: bool,
    #[serde(default = "default_true")]
    pub exists: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MessageAttachment {
    pub id: Uuid,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BotButton {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub payload: serde_json::Value,
    pub confirm: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub row: Option<u8>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub input_prompt: Option<String>,
    #[serde(default)]
    pub input_placeholder: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BotCardField {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BotCard {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, alias = "category")]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default, alias = "file_id")]
    pub image_file_id: Option<Uuid>,
    #[serde(default)]
    pub fields: Vec<BotCardField>,
    #[serde(default)]
    pub footer: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CallHistory {
    pub call_id: Option<Uuid>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub talking: bool,
    pub measured_at: Option<DateTime<Utc>>,
    pub started_at: DateTime<Utc>,
    pub initiator: Option<Uuid>,
    pub name: String,
    pub answered: bool,
    pub wait_seconds: i64,
    pub talk_seconds: i64,
    pub total_seconds: i64,
}

impl CallHistory {
    pub fn durations(&self, now: DateTime<Utc>) -> (i64, i64, i64) {
        let elapsed = if self.active {
            (now - self.measured_at.unwrap_or(self.started_at))
                .num_seconds()
                .max(0)
        } else {
            0
        };
        (
            self.wait_seconds + if self.answered { 0 } else { elapsed },
            self.talk_seconds + if self.talking { elapsed } else { 0 },
            self.total_seconds + elapsed,
        )
    }

    pub fn supersedes(&self, old: &Self) -> bool {
        self.call_id != old.call_id
            || (!self.active && old.active)
            || (self.active == old.active && self.measured_at >= old.measured_at)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Quote {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatMessage {
    pub reply_to: Option<Uuid>,
    pub quote: Option<Quote>,
    pub edited_at: Option<DateTime<Utc>>,
    pub call_history: Option<CallHistory>,
    pub id: Uuid,
    pub chat_id: Uuid,
    pub sender_user_id: Option<Uuid>,
    pub sender_bot_id: Option<Uuid>,
    pub sender_name: Option<String>,
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default)]
    pub buttons: Vec<BotButton>,
    #[serde(default)]
    pub card: Option<BotCard>,
    #[serde(default)]
    pub metadata: serde_json::Value,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub shares: Vec<ShareCard>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VoteOption {
    pub id: Uuid,
    pub label: String,
    pub value_text: Option<String>,
    pub has_avatar: bool,
    pub votes: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GroupVote {
    pub id: Uuid,
    pub chat_id: Uuid,
    pub kind: String,
    #[serde(default)]
    pub target_private: Option<bool>,
    pub status: String,
    pub yes_votes: i64,
    pub no_votes: i64,
    pub total_members: i64,
    pub required_yes: i64,
    pub expires_at: DateTime<Utc>,
    #[serde(default)]
    pub options: Vec<VoteOption>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BotInfo {
    pub id: Uuid,
    pub owner_id: Uuid,
    #[serde(default)]
    pub username: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub token_prefix: String,
    #[serde(default)]
    pub allow_critical_push: bool,
    pub webhook_path: String,
    pub outbound_webhook_url: Option<String>,
    pub api_token: Option<String>,
    #[serde(default = "default_true")]
    pub is_private: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CallJoinInfo {
    pub started_at: Option<DateTime<Utc>>,
    pub started_by: Option<Uuid>,
    pub call_id: Uuid,
    pub chat_id: Uuid,
    pub room_name: String,
    pub livekit_url: String,
    pub livekit_token: String,
    pub e2ee_key_b64: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WsEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub payload: serde_json::Value,
}

#[cfg(test)]
mod call_history_tests {
    use super::*;
    use chrono::Duration;

    fn history() -> CallHistory {
        serde_json::from_value(serde_json::json!({
            "name": "Alice", "started_at": "2026-01-01T10:00:00Z",
            "answered": false, "wait_seconds": 4, "talk_seconds": 0, "total_seconds": 4
        }))
        .unwrap()
    }

    #[test]
    fn only_running_intervals_advance() {
        let mut call = history();
        let sample = call.started_at + Duration::seconds(4);
        let now = sample + Duration::seconds(7);
        assert_eq!(call.durations(now), (4, 0, 4)); // Legacy completed call
        call.active = true;
        call.measured_at = Some(sample);
        assert_eq!(call.durations(call.started_at), (4, 0, 4));
        assert_eq!(call.durations(now), (11, 0, 11));
        call.answered = true;
        call.talking = true;
        assert_eq!(call.durations(now), (4, 7, 11));
        call.measured_at = Some(now);
        call.talk_seconds = 7;
        call.total_seconds = 11;
        call.talking = false;
        assert_eq!(call.durations(now + Duration::seconds(3)), (4, 7, 14));
        call.active = false;
        assert_eq!(call.durations(now + Duration::seconds(3)), (4, 7, 11));
    }

    #[test]
    fn delayed_events_cannot_reopen_or_rewind_a_call() {
        let mut first = history();
        first.active = true;
        first.measured_at = Some(first.started_at);
        let mut second = first.clone();
        second.measured_at = Some(first.started_at + Duration::seconds(2));
        assert!(second.supersedes(&first));
        assert!(!first.supersedes(&second));
        let mut ended = second.clone();
        ended.active = false;
        assert!(ended.supersedes(&second));
        assert!(!second.supersedes(&ended));
    }
}
