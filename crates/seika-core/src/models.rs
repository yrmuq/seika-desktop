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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatSummary {
    pub id: Uuid,
    pub kind: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub governance_mode: String,
    pub owner_id: Option<Uuid>,
    pub active_call_id: Option<Uuid>,
    #[serde(default)]
    pub is_bot_dm: bool,
    #[serde(default)]
    pub unread_count: i64,
    #[serde(default)]
    pub last_message_preview: Option<String>,
    #[serde(default)]
    pub last_message_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_message_from_bot: bool,
    #[serde(default)]
    pub members: Vec<ChatMember>,
    #[serde(default)]
    pub bots: Vec<ChatBot>,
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
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CallHistory {
    pub started_at: DateTime<Utc>,
    pub initiator: Option<Uuid>,
    pub name: String,
    pub answered: bool,
    pub wait_seconds: i64,
    pub talk_seconds: i64,
    pub total_seconds: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatMessage {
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
    pub webhook_path: String,
    pub outbound_webhook_url: Option<String>,
    pub api_token: Option<String>,
    pub signing_secret: Option<String>,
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
