use super::*;
use seika_core::config::SavedAccount;

type Pending = oneshot::Receiver<Option<(AuthSession, u64)>>;
#[derive(Default)]
pub(crate) struct Idle {
    pending: Option<Pending>,
    socket: Option<UnboundedReceiver<WsEvent>>,
    retry: Option<Instant>,
    pub unread: u64,
    pub ring: Option<(Instant, WsEvent, RingtoneHandle)>,
}

impl SeikaApp {
    pub(super) fn activated(&mut self, session: &AuthSession) {
        self.config
            .accounts
            .retain(|a| a.server != self.config.server_url || a.user != session.user.id);
        self.idle
            .remove(&(self.config.server_url.clone(), session.user.id));
        self.config.saved_username = session.user.username.clone();
        self.config.refresh_token = Some(session.refresh_token.clone());
    }
    fn switch_to(&mut self, index: Option<usize>) {
        if self.active_call.is_some()
            || self.is_connecting_call()
            || !self.chat.pending.is_empty()
            || self.chat.voice.recording()
            || self.pending_auth_rx.is_some()
        {
            self.error_banner = Some(format!("[SEIKA-DESK-5014] {}", self.i18n.t(322)));
            return;
        }
        let target = index.and_then(|i| self.config.accounts.get(i)).cloned();
        if let Some(t) = &target
            && self
                .idle
                .get(&(t.server.clone(), t.user))
                .is_some_and(|a| a.pending.is_some())
        {
            self.error_banner = Some(format!("[SEIKA-DESK-5015] {}", self.i18n.t(323)));
            return;
        }
        if let (Some(s), Some(token)) = (&self.session, &self.config.refresh_token) {
            self.config.accounts.push(SavedAccount {
                server: self.config.server_url.clone(),
                user: s.user.id,
                username: s.user.username.clone(),
                token: token.clone(),
            });
        }
        self.detach(false);
        self.username_input.clear();
        self.config.saved_username.clear();
        if let Some(account) = target {
            self.server_url_input = account.server.clone();
            self.username_input = account.username.clone();
            self.config.server_url = account.server.clone();
            self.config.saved_username = account.username.clone();
            self.config.refresh_token = Some(account.token);
            let ring = self
                .idle
                .get_mut(&(account.server, account.user))
                .and_then(|state| state.ring.take());
            self.try_restore_session();
            if self.session.is_none() {
                self.config.refresh_token = None;
                self.auth_step = AuthStep::Login;
            } else if let Some((_, ev, _)) = ring {
                self.apply_ws_event(ev);
            }
        }
        let _ = self.config.save();
    }

    pub(super) fn tick_accounts(&mut self) -> bool {
        let mut changed = false;
        let mut save = false;
        for a in &mut self.config.accounts {
            let state = self.idle.entry((a.server.clone(), a.user)).or_default();
            if state.pending.is_none() && state.retry.is_none_or(|t| Instant::now() >= t) {
                let Ok(mut client) = SeikaClient::new(&a.server) else {
                    continue;
                };
                let token = a.token.clone();
                let (tx, rx) = oneshot::channel();
                state.pending = Some(rx);
                self.rt.spawn(async move {
                    let res = async {
                        let session = client.refresh(&token).await.ok()?;
                        client.set_access_token(Some(session.access_token.clone()));
                        let unread = client
                            .list_chats()
                            .await
                            .unwrap_or_default()
                            .iter()
                            .map(|c| c.unread_total() as u64)
                            .sum();
                        Some((session, unread))
                    }
                    .await;
                    let _ = tx.send(res);
                });
            }
            if let Some(rx) = &mut state.pending {
                match rx.try_recv() {
                    Err(TryRecvError::Empty) => continue,
                    Ok(Some((session, n))) if session.user.id == a.user => {
                        a.token = session.refresh_token;
                        save = true;
                        state.unread = n;
                        if let Ok(mut client) = SeikaClient::new(&a.server) {
                            client.set_access_token(Some(session.access_token));
                            state.socket = client.spawn_websocket(self.rt.handle()).ok();
                        }
                        state.retry = Some(Instant::now() + Duration::from_secs(2700));
                    }
                    _ => state.retry = Some(Instant::now() + Duration::from_secs(60)),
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
                        "message.created" if ev.payload["sender_user_id"] != a.user.to_string() => {
                            state.unread += 1
                        }
                        "chat.read" if ev.payload["user_id"] == a.user.to_string() => {
                            state.unread = 0
                        }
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
                            state.retry = Some(Instant::now());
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
        }
        if save {
            let _ = self.config.save();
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
                        app.switch_to(Some(i));
                        cx.notify();
                    })),
            );
        }
        if profile {
            list = list.child(
                div()
                    .id("add-account")
                    .p(px(8.))
                    .cursor_pointer()
                    .text_color(pal.accent)
                    .child(self.i18n.t(321).to_string())
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.switch_to(None);
                        cx.notify();
                    })),
            );
        }
        list
    }
}
