use super::*;
use seika_core::config::SavedAccount;

type Pending = oneshot::Receiver<Option<AuthSession>>;
#[derive(Default)]
pub(crate) struct Idle {
    pending: Option<Pending>,
    client: Option<SeikaClient>,
    counts: Option<oneshot::Receiver<Option<u64>>>,
    recount: bool,
    recount_after: Option<Instant>,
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
        if self.refreshing
            || self.active_call.is_some()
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
        if !self.save_before_switch() {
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
            self.restore_ring = self
                .idle
                .remove(&(account.server, account.user))
                .and_then(|state| state.ring.map(|(_, ev, _)| ev));
            self.config
                .accounts
                .remove(index.expect("selected saved account"));
            self.try_restore_session();
        }
        self.persist_session();
    }

    pub(super) fn tick_accounts(&mut self) -> bool {
        let mut changed = false;
        let mut save = false;
        for a in &mut self.config.accounts {
            let state = self.idle.entry((a.server.clone(), a.user)).or_default();
            if state.pending.is_none() && state.retry.is_none_or(|t| Instant::now() >= t) {
                let Ok(client) = SeikaClient::new(&a.server) else {
                    continue;
                };
                let token = a.token.clone();
                let (tx, rx) = oneshot::channel();
                state.pending = Some(rx);
                self.rt.spawn(async move {
                    let res = client.refresh(&token).await.ok();
                    let _ = tx.send(res);
                });
            }
            if let Some(rx) = &mut state.pending {
                match rx.try_recv() {
                    Err(TryRecvError::Empty) => continue,
                    Ok(Some(session)) if session.user.id == a.user => {
                        a.token = session.refresh_token;
                        save = true;
                        state.recount = true;
                        if let Ok(mut client) = SeikaClient::new(&a.server) {
                            client.set_access_token(Some(session.access_token));
                            state.socket = client.spawn_websocket(self.rt.handle()).ok();
                            state.client = Some(client);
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
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.switch_to(None);
                        cx.notify();
                    })),
            );
        }
        list
    }
}
