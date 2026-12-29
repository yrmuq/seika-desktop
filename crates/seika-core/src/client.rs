use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use reqwest::multipart::{Form, Part};
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use url::Url;
use uuid::Uuid;

use crate::errors::{ClientError, ClientResult};
use crate::models::{
    AuthChallenge, AuthSession, BotInfo, CallJoinInfo, ChatMessage, ChatSummary, DiscoverGroup,
    GroupVote, MessageAttachment, ServerMeta, UserInfo, WsEvent,
};

pub fn normalize_server_url(raw: &str) -> ClientResult<String> {
    let invalid = || ClientError::new("SEIKA-DESK-1001", "Invalid server URL");
    let raw = raw.trim();
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !raw
            .split_once("://")
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(url.scheme()))
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn livekit_base_url(raw: &str) -> ClientResult<String> {
    let invalid = || ClientError::new("SEIKA-DESK-4001", "Invalid LiveKit URL");
    let mut url = Url::parse(raw.trim()).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "ws" | "wss" | "http" | "https") || !url.has_host() {
        return Err(invalid());
    }
    // The Rust SDK appends its own /rtc signaling path.
    let path = url.path().trim_end_matches('/');
    let base = path
        .strip_suffix("/rtc")
        .unwrap_or(path)
        .trim_end_matches('/')
        .to_owned();
    url.set_path(&base);
    Ok(url.into())
}

pub enum MessageWrite {
    Send {
        client_id: Uuid,
        reply: Option<Uuid>,
    },
    Edit(Uuid),
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum MessageReceipt {
    Delivered(Box<ChatMessage>),
    Removed {
        id: Uuid,
        chat_id: Uuid,
        removed: bool,
    },
}

#[derive(Clone)]
pub struct SeikaClient {
    base_url: String,
    access_token: Option<String>,
    http: Client,
}

impl SeikaClient {
    pub fn new(base_url: &str) -> ClientResult<Self> {
        let base_url = normalize_server_url(base_url)?;
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::custom(|redirect| {
                if redirect.previous().len() < 10
                    && redirect
                        .previous()
                        .first()
                        .is_some_and(|from| from.origin() == redirect.url().origin())
                {
                    redirect.follow()
                } else {
                    redirect.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| ClientError::new("SEIKA-DESK-1001", e.to_string()))?;
        Ok(Self {
            base_url,
            access_token: None,
            http,
        })
    }

    pub fn set_access_token(&mut self, token: Option<String>) {
        self.access_token = token;
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    async fn decode_response<T: DeserializeOwned>(
        &self,
        resp: reqwest::Response,
        err_code: &'static str,
    ) -> ClientResult<T> {
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ClientError::new(err_code, format!("response read failed: {e}")))?;
        if !status.is_success() {
            let msg = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| {
                    let c = v.get("code").and_then(|x| x.as_str()).unwrap_or("");
                    let m = v.get("message").and_then(|x| x.as_str()).unwrap_or("");
                    if !c.is_empty() {
                        Some(format!("{c}: {m}"))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| format!("HTTP {status}: {text}"));
            let code = if msg.starts_with("SEIKA-SRV-5004:") {
                "SEIKA-SRV-5004"
            } else if msg.starts_with("SEIKA-SRV-2008:") {
                "SEIKA-SRV-2008"
            } else {
                err_code
            };
            return Err(ClientError::new(code, msg));
        }
        serde_json::from_str(&text)
            .map_err(|e| ClientError::new(err_code, format!("invalid JSON: {e}")))
    }

    fn auth_header(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.access_token {
            Some(tok) => req.bearer_auth(tok),
            None => req,
        }
    }

    pub async fn fetch_meta(&self) -> ClientResult<ServerMeta> {
        let resp = self
            .http
            .get(self.url("/api/v1/meta"))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1001", format!("server unreachable: {e}")))?;
        self.decode_response(resp, "SEIKA-DESK-1001").await
    }

    pub async fn register(
        &self,
        username: &str,
        display_name: Option<&str>,
        password: &str,
        invite_code: Option<&str>,
        gender: &str,
    ) -> ClientResult<AuthChallenge> {
        let resp = self
            .http
            .post(self.url("/api/v1/auth/register"))
            .json(&serde_json::json!({
                "username": username,
                "display_name": display_name,
                "password": password,
                "invite_code": invite_code,
                "gender":gender,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-1002").await
    }

    pub async fn login(&self, username: &str, password: &str) -> ClientResult<AuthChallenge> {
        let resp = self
            .http
            .post(self.url("/api/v1/auth/login"))
            .json(&serde_json::json!({
                "username": username,
                "password": password,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-1002").await
    }

    pub async fn verify_totp(
        &self,
        challenge_token: &str,
        code: &str,
    ) -> ClientResult<AuthSession> {
        let resp = self
            .http
            .post(self.url("/api/v1/auth/totp/verify"))
            .json(&serde_json::json!({
                "challenge_token": challenge_token,
                "code": code,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1003", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-1003").await
    }

    pub async fn refresh(&self, refresh_token: &str) -> ClientResult<AuthSession> {
        let resp = self
            .http
            .post(self.url("/api/v1/auth/refresh"))
            .json(&serde_json::json!({ "refresh_token": refresh_token }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1007", e.to_string()))?;
        if resp.status().is_server_error() || matches!(resp.status().as_u16(), 408 | 429) {
            return Err(ClientError::new(
                "SEIKA-DESK-1007",
                resp.status().to_string(),
            ));
        }
        if !resp.status().is_success() {
            return self.decode_response(resp, "SEIKA-DESK-1002").await;
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1007", e.to_string()))?;
        serde_json::from_slice(&body)
            .map_err(|e| ClientError::new("SEIKA-DESK-1002", e.to_string()))
    }

    pub async fn logout(&self, refresh_token: &str) -> ClientResult<()> {
        let response = self
            .http
            .post(self.url("/api/v1/auth/logout"))
            .json(&serde_json::json!({ "refresh_token": refresh_token }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-1006", e.to_string()))?;
        if response.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(());
        }
        let result: serde_json::Value = self.decode_response(response, "SEIKA-DESK-1006").await?;
        if result.get("status").and_then(|v| v.as_str()) != Some("logged_out") {
            return Err(ClientError::new(
                "SEIKA-DESK-1006",
                "Server did not confirm sign-out",
            ));
        }
        Ok(())
    }

    pub async fn list_users(&self, q: &str) -> ClientResult<Vec<UserInfo>> {
        let resp = self
            .auth_header(self.http.get(self.url("/api/v1/users")).query(&[("q", q)]))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn update_me(
        &self,
        display_name: Option<&str>,
        username: Option<&str>,
        gender: Option<&str>,
    ) -> ClientResult<UserInfo> {
        let resp = self
            .auth_header(self.http.patch(self.url("/api/v1/users/me")))
            .json(&serde_json::json!({
                "display_name": display_name,
                "username": username,
                "gender": gender,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn fetch_user_avatar(&self, user_id: Uuid) -> ClientResult<Vec<u8>> {
        self.fetch_avatar(&format!("/api/v1/users/{user_id}/avatar"))
            .await
    }

    pub async fn fetch_chat_avatar(&self, chat_id: Uuid) -> ClientResult<Vec<u8>> {
        self.fetch_avatar(&format!("/api/v1/chats/{chat_id}/avatar"))
            .await
    }

    async fn fetch_avatar(&self, path: &str) -> ClientResult<Vec<u8>> {
        let resp = self
            .auth_header(self.http.get(self.url(path)))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        if !resp.status().is_success() {
            return Err(ClientError::new("SEIKA-DESK-2001", "avatar unavailable"));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))
    }

    pub async fn upload_my_avatar(&self, path: &Path) -> ClientResult<serde_json::Value> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", format!("read avatar failed: {e}")))?;
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("avatar.png")
            .to_string();
        let part = Part::bytes(bytes).file_name(filename);
        let form = Form::new().part("avatar", part);
        let resp = self
            .auth_header(
                self.http
                    .post(self.url("/api/v1/users/me/avatar"))
                    .multipart(form),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    /// Only authenticated Seika file IDs may reach this client.
    pub async fn preview_file(&self, id: Uuid) -> reqwest::Result<reqwest::Response> {
        self.auth_header(self.http.get(self.url(&format!("/api/v1/files/{id}"))))
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()
    }

    pub async fn download_file(&self, id: Uuid, size: i64, path: &Path) -> ClientResult<()> {
        use tokio::io::AsyncWriteExt;
        let network = |e: reqwest::Error| ClientError::new("SEIKA-DESK-2004", e.to_string());
        let storage = |e: std::io::Error| ClientError::new("SEIKA-DESK-2005", e.to_string());
        let mismatch = || ClientError::new("SEIKA-DESK-2006", "Attachment size mismatch");
        let mut remaining = u64::try_from(size).map_err(|_| mismatch())?;
        let mut response = self
            .auth_header(self.http.get(self.url(&format!("/api/v1/files/{id}"))))
            .timeout(Duration::from_secs(1800))
            .send()
            .await
            .map_err(network)?
            .error_for_status()
            .map_err(network)?;
        // Commit only a complete download, even when replacing an existing file.
        let (file, temp) = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
            .map_err(storage)?
            .into_parts();
        let mut file = tokio::fs::File::from_std(file);
        while let Some(bytes) = response.chunk().await.map_err(network)? {
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or_else(mismatch)?;
            file.write_all(&bytes).await.map_err(storage)?;
        }
        if remaining != 0 {
            return Err(mismatch());
        }
        file.flush().await.map_err(storage)?;
        drop(file);
        temp.persist(path).map_err(|e| storage(e.error))?;
        Ok(())
    }

    pub async fn upload_file(&self, chat_id: Uuid, path: &Path) -> ClientResult<MessageAttachment> {
        let size = tokio::fs::metadata(path)
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?
            .len();
        let limit = self
            .fetch_meta()
            .await?
            .max_file_size_mb
            .saturating_mul(1024 * 1024);
        if size > limit {
            return Err(ClientError::new(
                "SEIKA-DESK-2001",
                "File exceeds server limit",
            ));
        }
        let part = Part::file(path)
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        let form = Form::new()
            .text("chat_id", chat_id.to_string())
            .part("file", part);
        let resp = self
            .auth_header(
                self.http
                    .post(self.url("/api/v1/files"))
                    .timeout(Duration::from_secs(1800))
                    .multipart(form),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn list_chats(&self) -> ClientResult<Vec<ChatSummary>> {
        let resp = self
            .auth_header(self.http.get(self.url("/api/v1/chats")))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn create_direct_chat(&self, peer_user_id: Uuid) -> ClientResult<ChatSummary> {
        let resp = self
            .auth_header(self.http.post(self.url("/api/v1/chats/direct")))
            .json(&serde_json::json!({ "peer_user_id": peer_user_id }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn create_group(
        &self,
        name: &str,
        governance_mode: &str,
        member_ids: &[Uuid],
        bot_ids: &[Uuid],
        is_private: bool,
    ) -> ClientResult<ChatSummary> {
        let resp = self
            .auth_header(self.http.post(self.url("/api/v1/chats/group")))
            .json(&serde_json::json!({
                "name": name,
                "governance_mode": governance_mode,
                "member_ids": member_ids,
                "bot_ids": bot_ids,
                "is_private": is_private,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn update_group(
        &self,
        chat_id: Uuid,
        name: Option<&str>,
        is_private: Option<bool>,
    ) -> ClientResult<ChatSummary> {
        let resp = self
            .auth_header(
                self.http
                    .patch(self.url(&format!("/api/v1/chats/{chat_id}"))),
            )
            .json(&serde_json::json!({
                "name": name,
                "is_private": is_private,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn discover_groups(&self, q: &str) -> ClientResult<Vec<DiscoverGroup>> {
        let resp = self
            .auth_header(
                self.http
                    .get(self.url("/api/v1/chats/discover"))
                    .query(&[("q", q)]),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn join_group(
        &self,
        chat_id: Uuid,
        from_message_id: Option<Uuid>,
    ) -> ClientResult<ChatSummary> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/join"))),
            )
            .json(&serde_json::json!({ "from_message_id": from_message_id }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn chat_actions(
        &self,
        chat_ids: &[Uuid],
        action: &str,
        seconds: Option<i64>,
    ) -> ClientResult<()> {
        let mut body = serde_json::json!({ "action": action, "chat_ids": chat_ids });
        if let Some(secs) = seconds {
            body["seconds"] = serde_json::json!(secs);
        }
        let resp = self
            .auth_header(self.http.post(self.url("/api/v1/chats/actions")))
            .json(&body)
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2003", e.to_string()))?;
        let _: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-2003").await?;
        Ok(())
    }

    pub async fn add_member(
        &self,
        chat_id: Uuid,
        user_id: Uuid,
    ) -> ClientResult<serde_json::Value> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/members"))),
            )
            .json(&serde_json::json!({ "user_id": user_id }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn add_bot(&self, chat_id: Uuid, bot_id: Uuid) -> ClientResult<serde_json::Value> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/bots"))),
            )
            .json(&serde_json::json!({ "bot_id": bot_id }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn leave_group(
        &self,
        chat_id: Uuid,
        action: Option<&str>,
        new_owner_id: Option<Uuid>,
    ) -> ClientResult<serde_json::Value> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/leave"))),
            )
            .json(&serde_json::json!({
                "action": action,
                "new_owner_id": new_owner_id,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2003", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2003").await
    }

    pub async fn clear_unread_marker(&self, chat_id: Uuid) -> ClientResult<()> {
        let resp = self
            .auth_header(self.http.post(self.url("/api/v1/chats/actions")))
            .json(&serde_json::json!({"action":"open","chat_ids":[chat_id]}))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2003", e.to_string()))?;
        let _: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-2003").await?;
        Ok(())
    }

    pub async fn mark_chat_read(&self, chat_id: Uuid, through: Uuid) -> ClientResult<()> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/read?through={through}"))),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2003", e.to_string()))?;
        let _: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-2003").await?;
        Ok(())
    }

    pub async fn list_messages(&self, chat: Uuid) -> ClientResult<Vec<ChatMessage>> {
        self.messages_before(chat, None).await
    }

    pub async fn send_message(&self, chat: Uuid, body: &str) -> ClientResult<ChatMessage> {
        self.send_message_with_attachments(chat, body, &[]).await
    }
    pub async fn send_message_with_attachments(
        &self,
        chat: Uuid,
        body: &str,
        ids: &[Uuid],
    ) -> ClientResult<ChatMessage> {
        self.write_message(chat, body, ids, &[], None, None).await
    }

    pub async fn messages_before(
        &self,
        chat_id: Uuid,
        before: Option<Uuid>,
    ) -> ClientResult<Vec<ChatMessage>> {
        self.message_page(chat_id, before, 100).await
    }

    pub async fn message_page(
        &self,
        chat_id: Uuid,
        before: Option<Uuid>,
        limit: u16,
    ) -> ClientResult<Vec<ChatMessage>> {
        let path = format!("/api/v1/chats/{chat_id}/messages");
        let mut req = self.http.get(self.url(&path)).query(&[("limit", limit)]);
        if let Some(id) = before {
            req = req.query(&[("before", id)]);
        }
        let resp = self
            .auth_header(req)
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2001").await
    }

    pub async fn write_message(
        &self,
        chat_id: Uuid,
        body: &str,
        attachments: &[Uuid],
        shares: &[(String, Uuid)],
        reply: Option<Uuid>,
        edit: Option<Uuid>,
    ) -> ClientResult<ChatMessage> {
        let operation = edit.map_or_else(
            || MessageWrite::Send {
                client_id: Uuid::now_v7(),
                reply,
            },
            MessageWrite::Edit,
        );
        self.write_draft(chat_id, body, attachments, shares, operation)
            .await?
            .ok_or_else(|| ClientError::new("SEIKA-DESK-2001", "Message no longer available"))
    }

    pub async fn write_draft(
        &self,
        chat_id: Uuid,
        body: &str,
        attachments: &[Uuid],
        shares: &[(String, Uuid)],
        operation: MessageWrite,
    ) -> ClientResult<Option<ChatMessage>> {
        self.write_draft_checked(chat_id, body, attachments, shares, operation, None)
            .await
    }

    pub async fn write_draft_checked(
        &self,
        chat_id: Uuid,
        body: &str,
        attachments: &[Uuid],
        shares: &[(String, Uuid)],
        operation: MessageWrite,
        expected_cleared_at: Option<&str>,
    ) -> ClientResult<Option<ChatMessage>> {
        let path = format!("/api/v1/chats/{chat_id}/messages");
        let (req, client_id, reply) = match operation {
            MessageWrite::Edit(id) => (
                self.http.patch(self.url(&format!("{path}/{id}"))),
                None,
                None,
            ),
            MessageWrite::Send { client_id, reply } => {
                (self.http.post(self.url(&path)), Some(client_id), reply)
            }
        };
        let share_json: Vec<serde_json::Value> = shares
            .iter()
            .map(|(kind, id)| serde_json::json!({ "kind": kind, "id": id }))
            .collect();
        let resp = self
            .auth_header(req)
            .json(&serde_json::json!({
                "body": body,
                "attachments": attachments,
                "shares": share_json,
                "client_id": client_id,
                "reply": reply,
                "expected_cleared_at": expected_cleared_at,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        match self.decode_response(resp, "SEIKA-DESK-2001").await? {
            MessageReceipt::Delivered(message) => Ok(Some(*message)),
            MessageReceipt::Removed {
                id,
                chat_id: chat,
                removed: true,
            } if client_id.is_some() && chat == chat_id && !id.is_nil() => Ok(None),
            _ => Err(ClientError::new(
                "SEIKA-DESK-2001",
                "Invalid message receipt",
            )),
        }
    }
    pub async fn delete_message(&self, chat: Uuid, id: Uuid) -> ClientResult<()> {
        let resp = self
            .auth_header(
                self.http
                    .delete(self.url(&format!("/api/v1/chats/{chat}/messages/{id}"))),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        let _: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-2001").await?;
        Ok(())
    }

    pub async fn stop_screen(&self, chat: Uuid, call: Uuid, user: Uuid) -> ClientResult<()> {
        self.activity(
            &format!("/api/v1/chats/{chat}/call/stop-screen/{user}?call={call}"),
            serde_json::json!({}),
        )
        .await
    }

    pub async fn list_votes(&self, chat_id: Uuid) -> ClientResult<Vec<GroupVote>> {
        let resp = self
            .auth_header(
                self.http
                    .get(self.url(&format!("/api/v1/chats/{chat_id}/votes"))),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2002").await
    }

    pub async fn create_name_vote(
        &self,
        chat_id: Uuid,
        initial_name: &str,
    ) -> ClientResult<GroupVote> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/votes"))),
            )
            .json(&serde_json::json!({
                "kind": "change_name",
                "initial_name": initial_name,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2002").await
    }

    pub async fn add_vote_name_option(
        &self,
        vote_id: Uuid,
        value_text: &str,
    ) -> ClientResult<GroupVote> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/votes/{vote_id}/options"))),
            )
            .json(&serde_json::json!({ "value_text": value_text }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2002").await
    }

    pub async fn cast_binary_vote(&self, vote_id: Uuid, approve: bool) -> ClientResult<GroupVote> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/votes/{vote_id}/cast"))),
            )
            .json(&serde_json::json!({ "approve": approve }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2002").await
    }

    pub async fn cast_option_vote(
        &self,
        vote_id: Uuid,
        option_id: Uuid,
    ) -> ClientResult<GroupVote> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/votes/{vote_id}/cast"))),
            )
            .json(&serde_json::json!({ "option_id": option_id }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2002").await
    }

    pub async fn create_privacy_vote(
        &self,
        chat_id: Uuid,
        target_private: bool,
    ) -> ClientResult<GroupVote> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/chats/{chat_id}/votes"))),
            )
            .json(&serde_json::json!({
                "kind": "change_privacy",
                "target_private": target_private,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2002", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-2002").await
    }

    pub async fn list_bots(&self) -> ClientResult<Vec<BotInfo>> {
        self.list_bots_query("", false).await
    }

    pub async fn list_bots_query(
        &self,
        q: &str,
        include_public: bool,
    ) -> ClientResult<Vec<BotInfo>> {
        let mut req = self.http.get(self.url("/api/v1/bots"));
        if !q.is_empty() {
            req = req.query(&[("q", q)]);
        }
        if include_public {
            req = req.query(&[("include_public", "true")]);
        }
        let resp = self
            .auth_header(req)
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn create_bot(
        &self,
        username: &str,
        name: &str,
        is_private: bool,
    ) -> ClientResult<BotInfo> {
        let resp = self
            .auth_header(self.http.post(self.url("/api/v1/bots")))
            .json(&serde_json::json!({
                "username": username,
                "name": name,
                "is_private": is_private,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn open_bot_chat(
        &self,
        bot_id: Uuid,
        from_message_id: Option<Uuid>,
    ) -> ClientResult<Uuid> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/bots/{bot_id}/open"))),
            )
            .json(&serde_json::json!({ "from_message_id": from_message_id }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        let val: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-3001").await?;
        val.get("id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| ClientError::new("SEIKA-DESK-3001", "Missing chat ID"))
    }

    pub async fn get_bot(&self, bot_id: Uuid) -> ClientResult<BotInfo> {
        let resp = self
            .auth_header(self.http.get(self.url(&format!("/api/v1/bots/{bot_id}"))))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn update_bot(
        &self,
        bot_id: Uuid,
        username: Option<&str>,
        name: Option<&str>,
        is_private: Option<bool>,
    ) -> ClientResult<BotInfo> {
        let resp = self
            .auth_header(self.http.patch(self.url(&format!("/api/v1/bots/{bot_id}"))))
            .json(&serde_json::json!({
                "username": username,
                "name": name,
                "is_private": is_private,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn update_bot_critical_push(
        &self,
        bot_id: Uuid,
        critical_push: bool,
    ) -> ClientResult<BotInfo> {
        let resp = self
            .auth_header(self.http.patch(self.url(&format!("/api/v1/bots/{bot_id}"))))
            .json(&serde_json::json!({
                "critical_push": critical_push,
            }))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn delete_bot(&self, bot_id: Uuid) -> ClientResult<serde_json::Value> {
        let resp = self
            .auth_header(
                self.http
                    .delete(self.url(&format!("/api/v1/bots/{bot_id}"))),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn upload_bot_avatar(
        &self,
        bot_id: Uuid,
        path: &Path,
    ) -> ClientResult<serde_json::Value> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", format!("read avatar failed: {e}")))?;
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("avatar.png")
            .to_string();
        let part = Part::bytes(bytes).file_name(filename);
        let form = Form::new().part("avatar", part);
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/bots/{bot_id}/avatar")))
                    .multipart(form),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    pub async fn fetch_bot_avatar(&self, bot_id: Uuid) -> ClientResult<Vec<u8>> {
        let resp = self
            .auth_header(
                self.http
                    .get(self.url(&format!("/api/v1/bots/{bot_id}/avatar"))),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        if !resp.status().is_success() {
            return Err(ClientError::new("SEIKA-DESK-3001", "avatar unavailable"));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))
    }

    pub async fn reroll_bot_token(&self, bot_id: Uuid) -> ClientResult<serde_json::Value> {
        let resp = self
            .auth_header(
                self.http
                    .post(self.url(&format!("/api/v1/bots/{bot_id}/reroll-token"))),
            )
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-3001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-3001").await
    }

    async fn activity(&self, path: &str, data: serde_json::Value) -> ClientResult<()> {
        let resp = self
            .auth_header(self.http.post(self.url(path)))
            .json(&data)
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-2001", e.to_string()))?;
        let _: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-2001").await?;
        Ok(())
    }
    pub async fn typing(&self, chat: Uuid, action: &str) -> ClientResult<()> {
        self.activity(
            &format!("/api/v1/chats/{chat}/typing"),
            serde_json::json!({"action":action}),
        )
        .await
    }
    pub async fn ring(&self, chat: Uuid, call: Uuid, user: Uuid) -> ClientResult<()> {
        self.activity(
            &format!("/api/v1/chats/{chat}/call/ring/{user}?call={call}"),
            serde_json::json!({}),
        )
        .await
    }
    pub async fn connected(&self, chat: Uuid, connection: Uuid) -> ClientResult<()> {
        let url = self.url(&format!(
            "/api/v1/chats/{chat}/call/connected?connection={connection}"
        ));
        let mut retry = true;
        loop {
            let result = self
                .auth_header(self.http.post(&url))
                .timeout(Duration::from_secs(8))
                .send()
                .await;
            let transient = match &result {
                Err(e) => e.is_timeout() || e.is_connect() || e.is_request(),
                Ok(r) => matches!(r.status().as_u16(), 408 | 500 | 502 | 503 | 504),
            };
            if retry && transient {
                retry = false;
                drop(result);
                tokio::time::sleep(Duration::from_millis(300)).await;
                continue;
            }
            let resp = result
                .map_err(|e| ClientError::new("SEIKA-DESK-4011", e.without_url().to_string()))?;
            let _: serde_json::Value = self.decode_response(resp, "SEIKA-DESK-4011").await?;
            return Ok(());
        }
    }
    pub async fn start_or_join_call(
        &self,
        chat_id: Uuid,
        connection: Uuid,
        expected: Option<Uuid>,
    ) -> ClientResult<CallJoinInfo> {
        let suffix = expected.map(|id| format!("&call={id}")).unwrap_or_default();
        let resp = self
            .auth_header(self.http.post(self.url(&format!(
                "/api/v1/chats/{chat_id}/call/start?connection={connection}{suffix}"
            ))))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-4001", e.to_string()))?;
        let mut call: CallJoinInfo = self.decode_response(resp, "SEIKA-DESK-4001").await?;
        if call.chat_id != chat_id || expected.is_some_and(|id| id != call.call_id) {
            return Err(ClientError::new("SEIKA-SRV-5004", "Call no longer active"));
        }
        call.livekit_url = livekit_base_url(&call.livekit_url)?;
        Ok(call)
    }

    pub async fn leave_call(
        &self,
        chat_id: Uuid,
        connection: Uuid,
    ) -> ClientResult<serde_json::Value> {
        let resp = self
            .auth_header(self.http.post(self.url(&format!(
                "/api/v1/chats/{chat_id}/call/leave?connection={connection}"
            ))))
            .send()
            .await
            .map_err(|e| ClientError::new("SEIKA-DESK-4001", e.to_string()))?;
        self.decode_response(resp, "SEIKA-DESK-4001").await
    }

    pub fn spawn_websocket(
        &self,
        rt: &tokio::runtime::Handle,
    ) -> ClientResult<mpsc::UnboundedReceiver<WsEvent>> {
        let token = self
            .access_token
            .clone()
            .ok_or_else(|| ClientError::new("SEIKA-DESK-1004", "Missing access token"))?;
        let ws_base = if let Some(rest) = self.base_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            return Err(ClientError::new(
                "SEIKA-DESK-1004",
                "Unsupported URL scheme",
            ));
        };
        let ws_url = format!("{ws_base}/api/v1/ws?token={token}");
        let (tx, rx) = mpsc::unbounded_channel();

        rt.spawn(async move {
            loop {
                if tx.is_closed() {
                    break;
                }
                use tokio_tungstenite::tungstenite::Message;
                use tokio::time::{interval,timeout,Instant};
                let limit=Duration::from_secs(15);
                if let Ok(Ok((mut stream,_)))=timeout(limit,connect_async(&ws_url)).await{
                    if tx.send(WsEvent{event_type:"sync.required".into(),payload:serde_json::json!({})}).is_err(){return}
                    let mut heartbeat=interval(Duration::from_secs(25));
                    let mut last=Instant::now();
                    loop {
                        let msg = tokio::select! {
                            _=tx.closed()=>return,
                            _=heartbeat.tick()=>{
                                if last.elapsed()>Duration::from_secs(65) || !matches!(timeout(limit,stream.send(Message::Ping(Default::default()))).await,Ok(Ok(()))){break}
                                continue
                            }
                            packet=stream.next()=>match packet{Some(Ok(msg))=>msg,_=>break}
                        };
                        last=Instant::now();
                        match msg {
                            Message::Close(_)=>break,
                            Message::Text(text)=>{
                                if let Ok(ev)=serde_json::from_str::<WsEvent>(&text) && tx.send(ev).is_err(){return}
                            }
                            _=>{}
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        });

        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn server_scheme_and_host_are_normalized_without_changing_path_case() {
        for raw in [
            "HTTPS://Example.test/Proxy",
            "https://example.test/Proxy/",
            " Https://example.test:443/Proxy ",
        ] {
            let client = SeikaClient::new(raw).unwrap();
            assert_eq!(client.base_url(), "https://example.test/Proxy");
        }
        for raw in [
            "https:example.test",
            "https://user@example.test",
            "file:///tmp",
            "https://example.test/?p=1",
        ] {
            assert!(SeikaClient::new(raw).is_err());
        }
    }

    #[tokio::test]
    async fn logout_needs_confirmation_and_invalid_credentials_are_not_retryable() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client =
            SeikaClient::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            for (status, body) in [
                ("503 Unavailable", ""),
                ("200 OK", "{}"),
                ("200 OK", r#"{"status":"logged_out"}"#),
                ("503 Unavailable", ""),
                ("401 Unauthorized", "{}"),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&socket);
                let mut length = 0;
                for line in reader
                    .by_ref()
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                {
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length: ") {
                        length = size.parse().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        for _ in 0..2 {
            assert_eq!(
                client.logout("dummy").await.unwrap_err().code,
                "SEIKA-DESK-1006"
            );
        }
        client.logout("dummy").await.unwrap();
        assert_eq!(
            client.refresh("dummy").await.unwrap_err().code,
            "SEIKA-DESK-1007"
        );
        assert_eq!(
            client.refresh("dummy").await.unwrap_err().code,
            "SEIKA-DESK-1002"
        );
        server.join().unwrap();
    }

    #[test]
    fn livekit_signaling_path_is_appended_once_after_the_proxy_prefix() {
        for (path, expected) in [
            ("", "/rtc"),
            ("/rtc/", "/rtc"),
            ("/proxy/rtc", "/proxy/rtc"),
            ("/proxy/", "/proxy/rtc"),
            ("/myrtc", "/myrtc/rtc"),
            ("/rtc/proxy", "/rtc/proxy/rtc"),
        ] {
            let base = livekit_base_url(&format!("wss://example.test:7443{path}?a=b")).unwrap();
            let mut url = Url::parse(&base).unwrap();
            url.path_segments_mut().unwrap().push("rtc");
            assert_eq!(
                url.as_str(),
                format!("wss://example.test:7443{expected}?a=b")
            );
        }
        assert!(livekit_base_url("file:///rtc").is_err());
    }

    #[tokio::test]
    async fn call_confirmation_retries_the_same_connection_but_stops_on_conflict() {
        let chat = Uuid::now_v7();
        let conn = Uuid::now_v7();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client =
            SeikaClient::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            for (status, body) in [
                ("503 Unavailable", ""),
                ("200 OK", r#"{"ok":true}"#),
                ("409 Conflict", r#"{"code":"SEIKA-SRV-5004"}"#),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
                assert_eq!(
                    lines.next().unwrap(),
                    format!("POST /api/v1/chats/{chat}/call/connected?connection={conn} HTTP/1.1")
                );
                assert!(lines.any(|line| line.is_empty()));
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        client.connected(chat, conn).await.unwrap();
        assert_eq!(
            client.connected(chat, conn).await.unwrap_err().code,
            "SEIKA-SRV-5004"
        );
        server.join().unwrap();
    }

    #[tokio::test]
    async fn attachment_replaces_destination_only_after_complete_authenticated_download() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("отчёт.txt");
        std::fs::write(&path, "original").unwrap();
        let id = Uuid::now_v7();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client =
            SeikaClient::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        client.set_access_token(Some("test-token".into()));
        let server = std::thread::spawn(move || {
            for body in ["short", "complete"] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
                assert_eq!(
                    lines.next().unwrap(),
                    format!("GET /api/v1/files/{id} HTTP/1.1")
                );
                assert!(
                    lines
                        .take_while(|line| !line.is_empty())
                        .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-token"))
                );
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        assert_eq!(
            client.download_file(id, 8, &path).await.unwrap_err().code,
            "SEIKA-DESK-2006"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        client.download_file(id, 8, &path).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        server.join().unwrap();
    }
}
