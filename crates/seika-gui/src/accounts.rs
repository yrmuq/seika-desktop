use super::*;

pub(super) type Pending = oneshot::Receiver<seika_core::errors::ClientResult<AuthSession>>;

// Wall-clock deadlines include time spent suspended on Linux.
#[derive(Default)]
pub(super) struct Renewal {
    next: Option<SystemTime>,
    expires: Option<SystemTime>,
    backoff: u64,
}

impl Renewal {
    pub(super) fn granted(expires_in: i64, now: SystemTime) -> Self {
        let seconds = expires_in.clamp(1, 86_400) as u64;
        Self {
            next: Some(now + Duration::from_secs((seconds * 3 / 4).max(1))),
            expires: Some(now + Duration::from_secs(seconds)),
            backoff: 0,
        }
    }

    pub(super) fn failed(&mut self, transient: bool, now: SystemTime) {
        self.next = transient.then(|| {
            self.backoff = (self.backoff * 2).clamp(2, 15);
            now + Duration::from_secs(self.backoff)
        });
    }

    pub(super) fn expired(&self, now: SystemTime) -> bool {
        self.expires.is_some_and(|at| now >= at)
    }

    pub(super) fn due(&self, now: SystemTime) -> bool {
        self.next.is_some_and(|at| now >= at)
    }
}
#[derive(Default)]
pub(crate) struct Idle {
    pending: Option<Pending>,
    client: Option<SeikaClient>,
    counts: Option<oneshot::Receiver<Option<u64>>>,
    recount: bool,
    recount_after: Option<Instant>,
    socket: Option<UnboundedReceiver<WsEvent>>,
    renewal: Renewal,
    pub unread: u64,
    pub ring: Option<(Instant, WsEvent, RingtoneHandle)>,
}

#[derive(Default)]
pub(super) struct AddingAccount {
    pub client: Option<SeikaClient>,
    pub meta: Option<ServerMeta>,
    pub error: Option<String>,
    pub verified: Option<(SeikaClient, AuthSession)>,
}

fn activate(config: &mut AppConfig, server: &str, session: &AuthSession) {
    config.park_active();
    config.set_server_url(server);
    config.accounts.retain(|a| {
        a.server != config.server_url
            || (a.user != session.user.id
                && !(a.user.is_nil() && a.username == session.user.username))
    });
    config.saved_username = session.user.username.clone();
    config.refresh_token = Some(session.refresh_token.clone());
    config.active_user = Some(session.user.id);
}

impl SeikaApp {
    fn switch_busy(&self) -> bool {
        self.refreshing.is_some()
            || self.bot_key_pending()
            || self.active_call.is_some()
            || self.is_connecting_call()
            || !self.chat.pending.is_empty()
            || self.chat.voice.recording()
            || self.pending_auth_rx.is_some()
    }

    fn begin_add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switch_busy() || self.session.is_none() {
            self.error_banner = Some(format!("[SEIKA-DESK-5014] {}", self.i18n.t(322)));
            return;
        }
        if self.prefs.open {
            self.focus_preferences(cx);
            return;
        }
        self.close_modal();
        self.reset_account_form();
        self.username_input.clear();
        self.auth_step = AuthStep::Login;
        self.show_account_window(window, cx);
    }

    pub(super) fn reset_account_form(&mut self) {
        self.pending_auth_rx = None;
        self.challenge = None;
        if let Some(old) = self.totp_qr_image.take() {
            self.retired_images.push(old);
        }
        self.server_url_input.clone_from(&self.config.server_url);
        self.username_input.clone_from(&self.config.saved_username);
        self.password_input.clear();
        self.password_visible = false;
        self.invite_input.clear();
        self.registration_gender = None;
        self.totp_input.clear();
        self.auth_step = AuthStep::Choose;
        self.active_field = ActiveField::None;
        for field in [
            ActiveField::ServerUrl,
            ActiveField::Username,
            ActiveField::Password,
            ActiveField::TotpCode,
            ActiveField::InviteCode,
        ] {
            self.input_selections.remove(&field);
        }
    }

    pub(super) fn auth_error(&self) -> Option<&String> {
        match &self.prefs.adding {
            Some(form) => form.error.as_ref(),
            None => self.error_banner.as_ref(),
        }
    }

    pub(super) fn set_auth_error(&mut self, error: Option<String>) {
        if let Some(form) = &mut self.prefs.adding {
            form.error = error;
        } else {
            self.error_banner = error;
            self.status_banner = None;
        }
    }

    // Only the result of a completed second login may replace the active session.
    pub(super) fn finish_switch(
        &mut self,
        client: SeikaClient,
        session: AuthSession,
        meta: Option<ServerMeta>,
    ) {
        if self.session.is_none() {
            return;
        }
        if self.switch_busy() {
            self.error_banner = Some(format!("[SEIKA-DESK-5014] {}", self.i18n.t(322)));
            return;
        }
        let mut next = self.config.clone();
        activate(&mut next, client.base_url(), &session);
        if !self.save_before_switch() {
            return;
        }
        // Persist both accounts together before releasing the working chat.
        if let Err(e) = next.save() {
            self.error_banner = Some(e.to_string());
            return;
        }
        self.detach(false);
        self.config = next;
        self.server_meta = meta;
        self.config_retry = None;
        self.start_session(client, session);
    }

    fn start_session(&mut self, mut client: SeikaClient, session: AuthSession) {
        client.set_access_token(Some(session.access_token.clone()));
        let ring = self
            .idle
            .remove(&(self.config.server_url.clone(), session.user.id))
            .and_then(|state| state.ring.map(|(_, ev, _)| ev));
        self.ws_rx = client.spawn_websocket(&self.rt).ok();
        self.client = Some(client);
        self.renewal = Renewal::granted(session.expires_in, SystemTime::now());
        self.session = Some(session);
        self.reset_account_form();
        self.error_banner = self.config_warning();
        self.active_field = ActiveField::MessageDraft;
        self.refresh_workspace();
        if let Some(ring) = ring {
            self.apply_ws_event(ring)
        }
    }

    pub(super) fn authenticated(&mut self, client: SeikaClient, session: AuthSession) {
        if let Some(form) = &mut self.prefs.adding {
            form.verified = Some((client, session));
            self.close_settings();
        } else if self.session.is_some() {
            // A saved account can rotate its token even if the current chat becomes busy.
            if let Some(saved) = self.config.accounts.iter_mut().find(|a| {
                a.server == client.base_url()
                    && (a.user == session.user.id
                        || (a.user.is_nil() && a.username == session.user.username))
            }) {
                saved.user = session.user.id;
                saved.token.clone_from(&session.refresh_token);
                self.persist_session();
            }
            self.finish_switch(client, session, None);
        } else {
            activate(&mut self.config, client.base_url(), &session);
            self.start_session(client, session);
            self.persist_session();
        }
    }

    fn switch_to(&mut self, index: usize) {
        if self.switch_busy() || self.prefs.adding.is_some() {
            self.error_banner = Some(format!("[SEIKA-DESK-5014] {}", self.i18n.t(322)));
            return;
        }
        let Some(account) = self.config.accounts.get(index).cloned() else {
            return;
        };
        if self
            .idle
            .get(&(account.server.clone(), account.user))
            .is_some_and(|a| a.pending.is_some())
        {
            self.error_banner = Some(format!("[SEIKA-DESK-5015] {}", self.i18n.t(323)));
            return;
        }
        let client = match SeikaClient::new(&account.server) {
            Ok(client) => client,
            Err(e) => {
                self.error_banner = Some(e.to_string());
                return;
            }
        };
        self.close_modal();
        if self.session.is_none() {
            self.renewal = Renewal::default();
        }
        self.restore_session(
            client,
            account.token,
            (!account.user.is_nil()).then_some(account.user),
            false,
        );
    }

    pub(super) fn tick_accounts(&mut self) -> bool {
        let mut changed = false;
        let mut save = false;
        let now = SystemTime::now();
        for a in &mut self.config.accounts {
            if a.user.is_nil() {
                continue;
            }
            let state = self
                .idle
                .entry((a.server.clone(), a.user))
                .or_insert_with(|| Idle {
                    renewal: Renewal {
                        next: Some(now),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            if state.renewal.expired(now) {
                state.socket = None;
                state.client = None;
            }
            if self.pending_auth_rx.is_none() && state.pending.is_none() && state.renewal.due(now) {
                let Ok(client) = SeikaClient::new(&a.server) else {
                    state.renewal.failed(false, now);
                    continue;
                };
                let token = a.token.clone();
                let (tx, rx) = oneshot::channel();
                state.pending = Some(rx);
                self.rt.spawn(async move {
                    let res = client.refresh(&token).await;
                    let _ = tx.send(res);
                });
            }
            if let Some(rx) = &mut state.pending {
                match rx.try_recv() {
                    Err(TryRecvError::Empty) => continue,
                    Ok(Ok(session)) if session.user.id == a.user => {
                        a.token = session.refresh_token;
                        save = true;
                        state.recount = true;
                        if let Ok(mut client) = SeikaClient::new(&a.server) {
                            client.set_access_token(Some(session.access_token));
                            state.socket = client.spawn_websocket(&self.rt).ok();
                            state.client = Some(client);
                        }
                        state.renewal = Renewal::granted(session.expires_in, now);
                    }
                    Ok(Err(err)) => state.renewal.failed(err.code == "SEIKA-DESK-1007", now),
                    _ => state.renewal.failed(false, now),
                }
                state.pending = None;
                changed = true;
            }
            if state
                .ring
                .as_ref()
                .is_some_and(|(t, _, _)| t.elapsed() > Duration::from_secs(45))
            {
                state.ring = None;
                changed = true;
            }
            if let Some(rx) = &mut state.socket {
                while let Ok(ev) = rx.try_recv() {
                    match ev.event_type.as_str() {
                        "message.created"
                            if ev.payload["call_history"].is_null()
                                && ev.payload["sender_user_id"] != a.user.to_string() =>
                        {
                            state.recount = true
                        }
                        "chat.read" if ev.payload["user_id"] == a.user.to_string() => {
                            state.recount = true
                        }
                        "sync.required" | "message.deleted" | "chat.member_left"
                        | "chat.updated" => state.recount = true,
                        "chat.preferences" => {
                            if (ev.payload["action"] == "delete"
                                || (ev.payload["action"] == "mute" && ev.payload["seconds"] != 0))
                                && state.ring.as_ref().is_some_and(|(_, r, _)| {
                                    ev.payload["chat_ids"]
                                        .as_array()
                                        .is_some_and(|ids| ids.contains(&r.payload["chat_id"]))
                                })
                            {
                                state.ring = None;
                            }
                            state.recount = true;
                        }
                        "call.ringing" => {
                            state.ring = Some((Instant::now(), ev, RingtoneHandle::start()))
                        }
                        "call.answered" | "call.ended"
                            if state.ring.as_ref().is_some_and(|(_, r, _)| {
                                r.payload["call_id"] == ev.payload["call_id"]
                            }) =>
                        {
                            state.ring = None
                        }
                        _ => continue,
                    }
                    changed = true;
                }
            }
            if let Some(rx) = &mut state.counts {
                match rx.try_recv() {
                    Ok(Some(count)) => {
                        state.unread = count;
                        state.counts = None;
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                    _ => {
                        state.counts = None;
                        state.recount = true;
                        state.recount_after = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
            }
            if !save
                && state.recount
                && state.counts.is_none()
                && state.recount_after.is_none_or(|t| Instant::now() >= t)
                && let Some(client) = state.client.clone()
            {
                let (tx, rx) = oneshot::channel();
                state.recount = false;
                state.recount_after = Some(Instant::now() + Duration::from_millis(300));
                state.counts = Some(rx);
                self.rt.spawn(async move {
                    let count = client
                        .list_chats()
                        .await
                        .ok()
                        .map(|chats| chats.iter().map(|c| c.unread_total() as u64).sum());
                    let _ = tx.send(count);
                });
            }
        }
        if save {
            self.persist_session();
        }
        changed
    }

    pub(crate) fn account_list(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
        profile: bool,
    ) -> gpui::Div {
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(pal.metrics.get(Metric::Menu)));
        for (i, account) in self.config.accounts.iter().enumerate() {
            let state = self.idle.get(&(account.server.clone(), account.user));
            let count = state.map_or(0, |s| s.unread);
            let ring = state.and_then(|s| s.ring.as_ref());
            if !profile && self.session.is_some() && count == 0 && ring.is_none() {
                continue;
            }
            let status = if let Some((_, ev, _)) = ring {
                format!(
                    "☎ {}",
                    ev.payload["caller_name"].as_str().unwrap_or_default()
                )
            } else if count > 0 {
                count.to_string()
            } else {
                String::new()
            };
            list = list.child(
                div()
                    .id(("switch-account", i))
                    .cursor_pointer()
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(pal.surface_alt)
                    .child(format!(
                        "@{} · {}  {}",
                        account.username,
                        account.server.trim_start_matches("https://"),
                        status
                    ))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.switch_to(i);
                        cx.notify();
                    })),
            );
        }
        if profile {
            list = list.child(
                div()
                    .id("add-account")
                    .p(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .min_h(px(50.))
                    .rounded(px(10.))
                    .hover(move |d| d.bg(pal.item_hover))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .cursor_pointer()
                    .text_color(pal.text)
                    .child(
                        gpui::svg()
                            .data(include_bytes!("../../../assets/icons/user-plus.svg"))
                            .size(px(19.))
                            .text_color(pal.muted),
                    )
                    .child(self.i18n.t(321).to_string())
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.begin_add_account(window, cx);
                        cx.notify();
                    })),
            );
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(n: u128, login: &str) -> AuthSession {
        AuthSession {
            access_token: "unused".into(),
            refresh_token: format!("initial-{login}"),
            expires_in: 3600,
            user: UserInfo {
                id: Uuid::from_u128(n),
                username: login.into(),
                display_name: login.into(),
                gender: None,
                avatar_url: None,
                online: true,
                is_root: false,
            },
        }
    }

    #[test]
    fn offline_start_preserves_legacy_account_when_switching_to_a_saved_one() {
        let a = session(1, "alice");
        let b = session(2, "bob");
        let mut cfg = AppConfig::default();
        activate(&mut cfg, "https://two.example", &b);
        activate(&mut cfg, "https://one.example", &a);
        cfg.active_user = None;
        let mut restarted: AppConfig =
            serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        activate(&mut restarted, "https://two.example", &b);
        assert_eq!(restarted.accounts.len(), 1);
        assert!(restarted.accounts[0].user.is_nil());
        assert_eq!(restarted.accounts[0].token, a.refresh_token);
        activate(&mut restarted, "https://one.example", &a);
        assert_eq!(restarted.accounts.len(), 1);
        assert_eq!(restarted.accounts[0].user, b.user.id);
        assert_eq!(restarted.active_user, Some(a.user.id));
    }

    #[test]
    fn expiry_and_retry_follow_session_lifetime_and_wall_time() {
        let now = SystemTime::UNIX_EPOCH;
        let mut state = Renewal::granted(80, now);
        assert!(!state.due(now + Duration::from_secs(59)));
        assert!(state.due(now + Duration::from_secs(60)));
        let after_sleep = now + Duration::from_secs(3600);
        assert!(state.expired(after_sleep));
        state.failed(true, after_sleep);
        assert!(!state.due(after_sleep + Duration::from_secs(1)));
        assert!(state.due(after_sleep + Duration::from_secs(2)));
        state.failed(true, after_sleep);
        assert!(!state.due(after_sleep + Duration::from_secs(3)));
        assert!(state.due(after_sleep + Duration::from_secs(4)));
        state.failed(false, after_sleep);
        assert!(!state.due(after_sleep + Duration::from_secs(600)));
    }

    #[test]
    fn second_login_preserves_the_latest_token_for_the_first_account() {
        let a = session(1, "alice");
        let b = session(2, "bob");
        let mut config = AppConfig::default();
        activate(&mut config, "https://first.example", &a);
        config.refresh_token = Some("renewed".into());
        let mut next = config.clone();
        activate(&mut next, "https://second.example", &b);
        assert_eq!(config.saved_username, "alice");
        assert!(config.accounts.is_empty());
        assert_eq!(next.saved_username, "bob");
        assert_eq!(next.accounts.len(), 1);
        assert_eq!(next.accounts[0].token, "renewed");
        assert_eq!(next.accounts[0].server, "https://first.example");
        activate(&mut next, "https://first.example", &a);
        assert_eq!(next.accounts.len(), 1);
        assert_eq!(next.accounts[0].user, b.user.id);
    }

    #[test]
    fn account_identity_includes_server_and_user_and_prevents_duplicates() {
        let a = session(1, "alice");
        let mut config = AppConfig::default();
        activate(&mut config, "https://one.example", &a);
        activate(&mut config, "https://two.example", &a);
        activate(&mut config, "https://two.example/", &a);
        assert_eq!(config.accounts.len(), 1);
        assert_eq!(config.accounts[0].server, "https://one.example");
    }
}
