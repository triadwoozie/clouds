//! Non-blocking WebSocket multiplayer transport and session driver for `wasm32`.
//!
//! Bridges `window.CloudsWeb.wsConnect` / `wsSend` / `wsClose` in `index.html` into
//! [`horizon_protocol::connection::Connection`] and drives Handshake, offline Login,
//! Configuration, and Play incrementally from [`crate::net::Session::poll`].

use crate::net::{
    Cookies, Event, Reason, brand, connection_lost, fill_known_entries, receive_brand,
    select_known_packs, tr,
};
use horizon_protocol::{
    PROTOCOL_VERSION,
    connection::{ConnReader, ConnWriter, Connection, Counters, RawTransport},
    crypto::{generate_secret, offline_uuid},
    packets::{Empty, configuration as cfg, handshake, login, play, status},
    registry::Dynamic,
    rsa::RsaPublicKey,
    servers::parse_ws_url,
    text::Language,
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};

const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

struct WsSocketState {
    open: bool,
    closed: bool,
    error: Option<String>,
    rx: VecDeque<u8>,
}

impl WsSocketState {
    fn new() -> Self {
        Self {
            open: false,
            closed: false,
            error: None,
            rx: VecDeque::new(),
        }
    }
}

static NEXT_WS_ID: AtomicU32 = AtomicU32::new(1);
static WS_SOCKETS: LazyLock<Mutex<HashMap<u32, Arc<Mutex<WsSocketState>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Called by JS when a WebSocket connection opens.
pub fn push_ws_open(id: u32) {
    if let Some(state) = WS_SOCKETS.lock().unwrap().get(&id).cloned() {
        state.lock().unwrap().open = true;
    }
}

/// Called by JS when binary WebSocket data arrives.
pub fn push_ws_message(id: u32, data: Vec<u8>) {
    if data.is_empty() {
        return;
    }
    if let Some(state) = WS_SOCKETS.lock().unwrap().get(&id).cloned() {
        state.lock().unwrap().rx.extend(data);
    }
}

/// Called by JS when a WebSocket error occurs.
pub fn push_ws_error(id: u32, message: String) {
    if let Some(state) = WS_SOCKETS.lock().unwrap().get(&id).cloned() {
        let mut s = state.lock().unwrap();
        if s.error.is_none() {
            s.error = Some(if message.is_empty() {
                "WebSocket connection error".to_owned()
            } else {
                message
            });
        }
    }
}

/// Called by JS when a WebSocket closes.
pub fn push_ws_close(id: u32, reason: String) {
    if let Some(state) = WS_SOCKETS.lock().unwrap().remove(&id) {
        let mut s = state.lock().unwrap();
        s.closed = true;
        if !reason.is_empty() && s.error.is_none() {
            s.error = Some(reason);
        }
    }
}

static WS_HOOKS: LazyLock<Mutex<Option<WsHooks>>> = LazyLock::new(|| Mutex::new(None));

#[derive(Clone, Copy)]
struct WsHooks {
    connect: fn(u32, &str),
    send: fn(u32, &[u8]),
    close: fn(u32),
}

/// Register the browser WebSocket callbacks from `clouds-wasm`.
pub fn set_transport_hooks(
    connect: fn(u32, &str),
    send: fn(u32, &[u8]),
    close: fn(u32),
) {
    *WS_HOOKS.lock().unwrap() = Some(WsHooks {
        connect,
        send,
        close,
    });
}

mod js_ws {
    pub fn ws_connect(id: u32, url: &str) {
        if let Some(hooks) = *super::WS_HOOKS.lock().unwrap() {
            (hooks.connect)(id, url);
        } else {
            super::push_ws_error(
                id,
                "WebSocket transport is unavailable outside the browser runtime".to_owned(),
            );
            super::push_ws_close(id, String::new());
        }
    }
    pub fn ws_send(id: u32, data: &[u8]) {
        if let Some(hooks) = *super::WS_HOOKS.lock().unwrap() {
            (hooks.send)(id, data);
        }
    }
    pub fn ws_close(id: u32) {
        if let Some(hooks) = *super::WS_HOOKS.lock().unwrap() {
            (hooks.close)(id);
        } else {
            super::push_ws_close(id, String::new());
        }
    }
}

struct WsTransport {
    id: u32,
    state: Arc<Mutex<WsSocketState>>,
}

impl RawTransport for WsTransport {
    fn try_read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut s = self.state.lock().unwrap();
        if !s.rx.is_empty() {
            let n = out.len().min(s.rx.len());
            for slot in &mut out[..n] {
                *slot = s.rx.pop_front().unwrap();
            }
            return Ok(n);
        }
        if let Some(err) = s.error.as_ref()
            && s.closed
        {
            return Err(io::Error::other(err.clone()));
        }
        if s.closed {
            return Ok(0);
        }
        Err(io::ErrorKind::WouldBlock.into())
    }

    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let s = self.state.lock().unwrap();
        if s.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        drop(s);
        js_ws::ws_send(self.id, data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn close(&self) {
        js_ws::ws_close(self.id);
        WS_SOCKETS.lock().unwrap().remove(&self.id);
        let mut s = self.state.lock().unwrap();
        s.closed = true;
    }

    fn clone_box(&self) -> Box<dyn RawTransport> {
        Box::new(WsTransport {
            id: self.id,
            state: self.state.clone(),
        })
    }
}

enum DriverState {
    Connecting {
        id: u32,
        state: Arc<Mutex<WsSocketState>>,
        host: String,
        port: u16,
        started_at: Instant,
    },
    Login {
        conn: Connection,
        started_at: Instant,
    },
    Configure {
        reader: ConnReader,
        registries: Dynamic,
        content_verified: bool,
        profile: login::GameProfile,
        initial_join: bool,
    },
    Play {
        reader: ConnReader,
    },
    Done,
}

/// Non-blocking WebSocket session driver polled each frame by [`crate::net::Session::poll`].
pub struct WsSessionDriver {
    state: DriverState,
    name: String,
    info: cfg::ClientInformation,
    lang: Arc<Language>,
    send: Sender<Event>,
    shared_writer: Arc<Mutex<Option<ConnWriter>>>,
    configuring: Arc<AtomicBool>,
    shared_counters: Arc<Mutex<Option<Arc<Counters>>>>,
    cookies: Cookies,
    far: Arc<crate::lod_net::Inbox>,
    transferred: bool,
    resources: PathBuf,
}

impl WsSessionDriver {
    #[allow(clippy::too_many_arguments)]
    pub fn connect(
        address: &str,
        name: &str,
        info: cfg::ClientInformation,
        lang: Arc<Language>,
        send: Sender<Event>,
        shared_writer: Arc<Mutex<Option<ConnWriter>>>,
        configuring: Arc<AtomicBool>,
        shared_counters: Arc<Mutex<Option<Arc<Counters>>>>,
        cookies: Cookies,
        far: Arc<crate::lod_net::Inbox>,
        transferred: bool,
        resources: PathBuf,
    ) -> Self {
        let state = if let Some((host, port)) = parse_ws_url(address) {
            let id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed);
            let sock_state = Arc::new(Mutex::new(WsSocketState::new()));
            WS_SOCKETS.lock().unwrap().insert(id, sock_state.clone());
            let _ = send.send(Event::Status(tr(&lang, "connect.connecting")));
            js_ws::ws_connect(id, address.trim());
            DriverState::Connecting {
                id,
                state: sock_state,
                host,
                port,
                started_at: Instant::now(),
            }
        } else {
            let reason = Reason::keyed_arg("horizon.multiplayer.invalid_address", &lang, address);
            let _ = send.send(Event::Disconnected {
                reason: reason.text,
                key: reason.key,
                from_server: false,
            });
            DriverState::Done
        };

        Self {
            state,
            name: name.to_owned(),
            info,
            lang,
            send,
            shared_writer,
            configuring,
            shared_counters,
            cookies,
            far,
            transferred,
            resources,
        }
    }

    fn fail(&mut self, reason: Reason, from_server: bool) {
        log::error!("[Clouds WS] session disconnected (from_server={from_server}): {}", reason.text);
        self.far.cancel();
        if let Some(w) = self.shared_writer.lock().unwrap().take() {
            w.shutdown();
        }
        let _ = self.send.send(Event::Disconnected {
            reason: reason.text,
            key: reason.key,
            from_server,
        });
        self.state = DriverState::Done;
    }

    /// Advance the WebSocket connection state machine without blocking.
    pub fn step(&mut self) {
        const MAX_PACKETS_PER_STEP: usize = 256;
        for _ in 0..MAX_PACKETS_PER_STEP {
            let current = std::mem::replace(&mut self.state, DriverState::Done);
            match current {
                DriverState::Done => return,
                DriverState::Connecting {
                    id,
                    state,
                    host,
                    port,
                    started_at,
                } => {
                    let (open, closed, err) = {
                        let s = state.lock().unwrap();
                        (s.open, s.closed, s.error.clone())
                    };
                    if let Some(msg) = err
                        && closed
                    {
                        WS_SOCKETS.lock().unwrap().remove(&id);
                        self.fail(Reason::plain(msg), false);
                        return;
                    }
                    if closed {
                        WS_SOCKETS.lock().unwrap().remove(&id);
                        self.fail(Reason::plain(tr(&self.lang, "disconnect.endOfStream")), false);
                        return;
                    }
                    if !open {
                        if started_at.elapsed() >= WS_CONNECT_TIMEOUT {
                            js_ws::ws_close(id);
                            WS_SOCKETS.lock().unwrap().remove(&id);
                            self.fail(
                                Reason::plain("Connection timed out after 8s (server or proxy unreachable)"),
                                false,
                            );
                            return;
                        }
                        self.state = DriverState::Connecting {
                            id,
                            state,
                            host,
                            port,
                            started_at,
                        };
                        return;
                    }
                    let mut conn = Connection::from_transport(Box::new(WsTransport { id, state }));
                    *self.shared_counters.lock().unwrap() = Some(conn.reader.counters.clone());
                    let map_err = |e: horizon_protocol::Error| {
                        Reason::plain(connection_lost(e, &self.lang))
                    };
                    if let Err(err) = conn
                        .send(
                            &handshake::Serverbound::Intention(handshake::Intention {
                                protocol: PROTOCOL_VERSION,
                                host,
                                port,
                                intent: if self.transferred {
                                    handshake::TRANSFER
                                } else {
                                    handshake::LOGIN
                                },
                            })
                            .encode(),
                        )
                        .map_err(map_err)
                    {
                        self.fail(err, false);
                        return;
                    }
                    if let Err(err) = conn
                        .send(
                            &login::Serverbound::Hello(login::ServerHello {
                                name: self.name.clone(),
                                uuid: offline_uuid(&self.name),
                            })
                            .encode(),
                        )
                        .map_err(map_err)
                    {
                        self.fail(err, false);
                        return;
                    }
                    self.state = DriverState::Login {
                        conn,
                        started_at: Instant::now(),
                    };
                }
                DriverState::Login {
                    mut conn,
                    started_at,
                } => {
                    let pkt = match conn.reader.try_recv() {
                        Ok(Some(pkt)) => pkt,
                        Ok(None) => {
                            if started_at.elapsed() >= WS_CONNECT_TIMEOUT {
                                self.fail(
                                    Reason::plain("Login timed out after 8s"),
                                    false,
                                );
                                return;
                            }
                            self.state = DriverState::Login { conn, started_at };
                            return;
                        }
                        Err(e) => {
                            let msg = connection_lost(e, &self.lang);
                            self.fail(Reason::plain(msg), false);
                            return;
                        }
                    };
                    let (id, payload) = pkt;
                    let decoded = match login::Clientbound::decode(id, &payload) {
                        Ok(p) => p,
                        Err(e) => {
                            let msg = connection_lost(e, &self.lang);
                            self.fail(Reason::plain(msg), false);
                            return;
                        }
                    };
                    match decoded {
                        login::Clientbound::Compression(p) => {
                            conn.set_compression(p.threshold);
                            self.state = DriverState::Login { conn, started_at };
                        }
                        login::Clientbound::Disconnect(p) => {
                            self.fail(Reason::component(&p.reason_json, &self.lang), true);
                            return;
                        }
                        login::Clientbound::Hello(hello) => {
                            if hello.should_authenticate {
                                self.fail(
                                    Reason::plain(
                                        "Server requires online-mode authentication (set online-mode=false for WebSocket offline play)",
                                    ),
                                    false,
                                );
                                return;
                            }
                            let _ = self
                                .send
                                .send(Event::Status(tr(&self.lang, "connect.authorizing")));
                            let key = match RsaPublicKey::from_der(&hello.public_key) {
                                Ok(k) => k,
                                Err(err) => {
                                    self.fail(
                                        Reason::plain(format!("Protocol error: {err}")),
                                        false,
                                    );
                                    return;
                                }
                            };
                            let secret = match generate_secret() {
                                Ok(s) => s,
                                Err(e) => {
                                    let msg = connection_lost(e, &self.lang);
                                    self.fail(Reason::plain(msg), false);
                                    return;
                                }
                            };
                            let _ = self
                                .send
                                .send(Event::Status(tr(&self.lang, "connect.encrypting")));
                            let (enc_key, enc_challenge) =
                                match (key.encrypt(&secret), key.encrypt(&hello.challenge)) {
                                    (Ok(k), Ok(c)) => (k, c),
                                    (Err(e), _) | (_, Err(e)) => {
                                        let msg = connection_lost(e, &self.lang);
                                        self.fail(Reason::plain(msg), false);
                                        return;
                                    }
                                };
                            if let Err(e) = conn.send(
                                &login::Serverbound::Key(login::Key {
                                    key: enc_key,
                                    challenge: enc_challenge,
                                })
                                .encode(),
                            ) {
                                let msg = connection_lost(e, &self.lang);
                                self.fail(Reason::plain(msg), false);
                                return;
                            }
                            conn.enable_encryption(&secret);
                            self.state = DriverState::Login { conn, started_at };
                        }
                        login::Clientbound::CustomQuery(q) => {
                            if let Err(e) = conn.send(
                                &login::Serverbound::CustomQueryAnswer(login::CustomQueryAnswer {
                                    transaction: q.transaction,
                                    payload: None,
                                })
                                .encode(),
                            ) {
                                let msg = connection_lost(e, &self.lang);
                                self.fail(Reason::plain(msg), false);
                                return;
                            }
                            self.state = DriverState::Login { conn, started_at };
                        }
                        login::Clientbound::CookieRequest(q) => {
                            let payload = self.cookies.lock().unwrap().get(&q.key).cloned();
                            if let Err(e) = conn.send(
                                &login::Serverbound::CookieResponse(login::CookieResponse {
                                    key: q.key,
                                    payload,
                                })
                                .encode(),
                            ) {
                                let msg = connection_lost(e, &self.lang);
                                self.fail(Reason::plain(msg), false);
                                return;
                            }
                            self.state = DriverState::Login { conn, started_at };
                        }
                        login::Clientbound::LoginFinished(p) => {
                            let _ = self
                                .send
                                .send(Event::Status(tr(&self.lang, "connect.joining")));
                            if let Err(e) = conn
                                .send(&login::Serverbound::LoginAcknowledged(Empty).encode())
                                .and_then(|_| {
                                    conn.send(
                                        &cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                                            channel: "minecraft:brand".into(),
                                            data: brand(),
                                        })
                                        .encode(),
                                    )
                                })
                                .and_then(|_| {
                                    conn.send(
                                        &cfg::Serverbound::ClientInformation(self.info.clone())
                                            .encode(),
                                    )
                                })
                            {
                                let msg = connection_lost(e, &self.lang);
                                self.fail(Reason::plain(msg), false);
                                return;
                            }
                            let (reader, writer) = conn.split();
                            *self.shared_writer.lock().unwrap() = Some(writer);
                            self.state = DriverState::Configure {
                                reader,
                                registries: Dynamic::default(),
                                content_verified: false,
                                profile: p.profile,
                                initial_join: true,
                            };
                        }
                        login::Clientbound::Unknown(..) => {
                            self.state = DriverState::Login { conn, started_at };
                        }
                    }
                }
                DriverState::Configure {
                    mut reader,
                    mut registries,
                    mut content_verified,
                    profile,
                    initial_join,
                } => {
                    let pkt = match reader.try_recv() {
                        Ok(Some(pkt)) => pkt,
                        Ok(None) => {
                            self.state = DriverState::Configure {
                                reader,
                                registries,
                                content_verified,
                                profile,
                                initial_join,
                            };
                            return;
                        }
                        Err(e) => {
                            let msg = connection_lost(e, &self.lang);
                            self.fail(Reason::plain(msg), false);
                            return;
                        }
                    };
                    let (id, payload) = pkt;
                    let decoded = match cfg::Clientbound::decode(id, &payload) {
                        Ok(p) => p,
                        Err(e) => {
                            let msg = connection_lost(e, &self.lang);
                            self.fail(Reason::plain(msg), false);
                            return;
                        }
                    };
                    let reply_res = |p: cfg::Serverbound| -> Result<(), Reason> {
                        match self.shared_writer.lock().unwrap().as_mut() {
                            Some(w) => w
                                .send(&p.encode())
                                .map_err(|e| Reason::plain(connection_lost(e, &self.lang))),
                            None => Err(Reason::plain("Disconnected")),
                        }
                    };
                    match decoded {
                        cfg::Clientbound::KeepAlive(k) => {
                            if let Err(err) = reply_res(cfg::Serverbound::KeepAlive(k)) {
                                self.fail(err, false);
                                return;
                            }
                        }
                        cfg::Clientbound::CustomPayload(p)
                            if p.channel == crate::content_identity::CHANNEL =>
                        {
                            let Ok(hash) = crate::content_identity::identity(&self.resources)
                            else {
                                self.fail(
                                    Reason::plain(crate::content_identity::MISMATCH.to_string()),
                                    false,
                                );
                                return;
                            };
                            content_verified = p.data == hash;
                            if let Err(err) =
                                reply_res(cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                                    channel: crate::content_identity::CHANNEL.into(),
                                    data: hash.to_vec(),
                                }))
                            {
                                self.fail(err, false);
                                return;
                            }
                        }
                        cfg::Clientbound::CustomPayload(p)
                            if p.channel == horizon_protocol::mod_list::CHANNEL =>
                        {
                            if let Err(err) =
                                reply_res(cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                                    channel: horizon_protocol::mod_list::CHANNEL.into(),
                                    data: horizon_protocol::mod_list::encode(
                                        &horizon_protocol::mod_list::shared(
                                            &horizon_protocol::mod_list::local(),
                                        ),
                                    ),
                                }))
                            {
                                self.fail(err, false);
                                return;
                            }
                        }
                        cfg::Clientbound::CustomPayload(p) => {
                            if p.channel == "minecraft:brand"
                                && horizon_protocol::buf::Reader::new(&p.data)
                                    .string(32767)
                                    .ok()
                                    .as_deref()
                                    == Some("horizon")
                            {
                                let mut w = horizon_protocol::buf::Writer::new();
                                w.string("horizon");
                                if let Err(err) =
                                    reply_res(cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                                        channel: "minecraft:brand".into(),
                                        data: w.data,
                                    }))
                                {
                                    self.fail(err, false);
                                    return;
                                }
                            }
                            receive_brand(&p, &self.send);
                        }
                        cfg::Clientbound::Ping(p) => {
                            if let Err(err) = reply_res(cfg::Serverbound::Pong(p)) {
                                self.fail(err, false);
                                return;
                            }
                        }
                        cfg::Clientbound::SelectKnownPacks(p) => {
                            if let Err(err) = reply_res(cfg::Serverbound::SelectKnownPacks(
                                cfg::SelectKnownPacks {
                                    packs: select_known_packs(p.packs),
                                },
                            )) {
                                self.fail(err, false);
                                return;
                            }
                        }
                        cfg::Clientbound::UpdateEnabledFeatures(p) => {
                            let _ = self.send.send(Event::Features(p.features));
                        }
                        cfg::Clientbound::RegistryData(mut r) => {
                            fill_known_entries(&mut r, &self.resources);
                            registries.add(r);
                        }
                        cfg::Clientbound::UpdateTags(t) => registries.add_tags(&t),
                        cfg::Clientbound::CodeOfConduct(c) => {
                            let _ = self.send.send(Event::CodeOfConduct(c.text));
                        }
                        cfg::Clientbound::ResourcePackPush(p) => {
                            let _ = self.send.send(Event::PackPush(p));
                        }
                        cfg::Clientbound::ResourcePackPop(p) => {
                            let _ = self.send.send(Event::PackPop(p.id));
                        }
                        cfg::Clientbound::ShowDialog(d) => {
                            let _ = self.send.send(Event::ShowDialog(d.dialog));
                        }
                        cfg::Clientbound::ClearDialog(_) => {
                            let _ = self.send.send(Event::ClearDialog);
                        }
                        cfg::Clientbound::CookieRequest(q) => {
                            let payload = self.cookies.lock().unwrap().get(&q.key).cloned();
                            if let Err(err) =
                                reply_res(cfg::Serverbound::CookieResponse(cfg::CookieResponse {
                                    key: q.key,
                                    payload,
                                }))
                            {
                                self.fail(err, false);
                                return;
                            }
                        }
                        cfg::Clientbound::StoreCookie(p) => {
                            self.cookies.lock().unwrap().insert(p.key, p.payload);
                        }
                        cfg::Clientbound::ServerLinks(p) => {
                            let _ = self.send.send(Event::ServerLinks(p.links));
                        }
                        cfg::Clientbound::Transfer(p) => {
                            let _ = self.send.send(Event::Transfer {
                                host: p.host,
                                port: p.port,
                            });
                            self.fail(Reason::keyed("disconnect.transfer", &self.lang), true);
                            return;
                        }
                        cfg::Clientbound::Disconnect(d) => {
                            self.fail(Reason::tag(&d.reason, &self.lang), true);
                            return;
                        }
                        cfg::Clientbound::FinishConfiguration(_) => {
                            registries.custom_components = content_verified;
                            if let Err(err) =
                                reply_res(cfg::Serverbound::FinishConfiguration(Empty))
                            {
                                self.fail(err, false);
                                return;
                            }
                            self.configuring.store(false, Ordering::Relaxed);
                            if initial_join {
                                let _ = self.send.send(Event::Joined {
                                    registries: Arc::new(registries),
                                    uuid: profile.uuid,
                                    name: profile.name.clone(),
                                });
                            } else {
                                let _ = self.send.send(Event::Reconfigured(Arc::new(registries)));
                            }
                            self.state = DriverState::Play { reader };
                            continue;
                        }
                        _ => {}
                    }
                    self.state = DriverState::Configure {
                        reader,
                        registries,
                        content_verified,
                        profile,
                        initial_join,
                    };
                }
                DriverState::Play { mut reader } => {
                    let pkt = match reader.try_recv() {
                        Ok(Some(pkt)) => pkt,
                        Ok(None) => {
                            self.state = DriverState::Play { reader };
                            return;
                        }
                        Err(e) => {
                            let msg = connection_lost(e, &self.lang);
                            self.fail(Reason::plain(msg), false);
                            return;
                        }
                    };
                    let (id, payload) = pkt;
                    let packet = match play::Clientbound::decode(id, &payload) {
                        Ok(p) => p,
                        Err(err) => {
                            let name = horizon_protocol::ids::name(
                                horizon_protocol::State::Play,
                                horizon_protocol::Direction::Clientbound,
                                id,
                            )
                            .unwrap_or("?");
                            let _ = self
                                .send
                                .send(Event::DecodeError(format!("{name}: {err}")));
                            self.state = DriverState::Play { reader };
                            continue;
                        }
                    };
                    let reply = |p: play::Serverbound| {
                        if let Some(w) = self.shared_writer.lock().unwrap().as_mut() {
                            let _ = w.send(&p.encode());
                        }
                    };
                    match packet {
                        play::Clientbound::KeepAlive(k) => reply(play::Serverbound::KeepAlive(k)),
                        play::Clientbound::BundleDelimiter(_) => {}
                        play::Clientbound::ResourcePackPush(p) => {
                            let _ = self.send.send(Event::PackPush(p));
                        }
                        play::Clientbound::ResourcePackPop(p) => {
                            let _ = self.send.send(Event::PackPop(p.id));
                        }
                        play::Clientbound::StartConfiguration(_) => {
                            let _ = self.send.send(Event::Reconfiguring);
                            if let Some(w) = self.shared_writer.lock().unwrap().as_mut() {
                                let _ = w.send(
                                    &play::Serverbound::ConfigurationAcknowledged(Empty).encode(),
                                );
                                self.configuring.store(true, Ordering::Relaxed);
                            }
                            self.state = DriverState::Configure {
                                reader,
                                registries: Dynamic::default(),
                                content_verified: false,
                                profile: login::GameProfile {
                                    uuid: offline_uuid(&self.name),
                                    name: self.name.clone(),
                                    properties: Vec::new(),
                                },
                                initial_join: false,
                            };
                            continue;
                        }
                        play::Clientbound::CookieRequest(q) => {
                            let payload = self.cookies.lock().unwrap().get(&q.key).cloned();
                            reply(play::Serverbound::CookieResponse(cfg::CookieResponse {
                                key: q.key,
                                payload,
                            }));
                        }
                        play::Clientbound::StoreCookie(p) => {
                            self.cookies.lock().unwrap().insert(p.key, p.payload);
                        }
                        play::Clientbound::ServerLinks(p) => {
                            let _ = self.send.send(Event::ServerLinks(p.links));
                        }
                        play::Clientbound::Transfer(p) => {
                            let _ = self.send.send(Event::Transfer {
                                host: p.host,
                                port: p.port,
                            });
                            self.fail(Reason::keyed("disconnect.transfer", &self.lang), true);
                            return;
                        }
                        play::Clientbound::Disconnect(d) => {
                            self.fail(Reason::tag(&d.reason, &self.lang), true);
                            return;
                        }
                        play::Clientbound::CustomPayload(p) if p.channel == "minecraft:brand" => {
                            receive_brand(&p, &self.send);
                        }
                        play::Clientbound::CustomPayload(p)
                            if p.channel == crate::lod_net::CHANNEL =>
                        {
                            self.far.deliver(p.data);
                        }
                        other => {
                            if self.send.send(Event::Packet(Box::new(other))).is_err() {
                                self.fail(Reason::plain("Disconnected"), false);
                                return;
                            }
                        }
                    }
                    self.state = DriverState::Play { reader };
                }
            }
        }
    }
}

enum PingPhase {
    Connecting {
        id: u32,
        state: Arc<Mutex<WsSocketState>>,
        host: String,
        port: u16,
    },
    WaitStatus {
        conn: Connection,
    },
    WaitPong {
        conn: Connection,
        json: serde_json::Value,
        ping_sent_at: Instant,
    },
}

struct WsPingTask {
    address: String,
    started_at: Instant,
    phase: PingPhase,
}

static WS_PINGS: LazyLock<Mutex<Vec<WsPingTask>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Start a non-blocking WebSocket server list ping for `address` (`ws://` or `wss://`).
pub fn start_ws_ping(address: &str) {
    let Some((host, port)) = parse_ws_url(address) else {
        return;
    };
    let id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed);
    let sock_state = Arc::new(Mutex::new(WsSocketState::new()));
    WS_SOCKETS.lock().unwrap().insert(id, sock_state.clone());
    js_ws::ws_connect(id, address.trim());
    let mut pings = WS_PINGS.lock().unwrap();
    pings.retain(|t| t.address != address);
    pings.push(WsPingTask {
        address: address.to_owned(),
        started_at: Instant::now(),
        phase: PingPhase::Connecting {
            id,
            state: sock_state,
            host,
            port,
        },
    });
}

/// Poll active WebSocket status pings and return any finished `(address, Result<(json, ms), error>)`.
pub fn poll_ws_pings() -> Vec<(String, Result<(serde_json::Value, u128), String>)> {
    let mut tasks = std::mem::take(&mut *WS_PINGS.lock().unwrap());
    let mut remaining = Vec::with_capacity(tasks.len());
    let mut finished = Vec::new();

    for mut task in tasks.drain(..) {
        if task.started_at.elapsed() >= WS_CONNECT_TIMEOUT {
            match task.phase {
                PingPhase::Connecting { id, .. } => {
                    js_ws::ws_close(id);
                    WS_SOCKETS.lock().unwrap().remove(&id);
                }
                PingPhase::WaitStatus { conn } | PingPhase::WaitPong { conn, .. } => {
                    conn.writer.shutdown();
                }
            }
            finished.push((task.address, Err("Timed out after 8s".to_owned())));
            continue;
        }

        let next_phase = match task.phase {
            PingPhase::Connecting {
                id,
                state,
                host,
                port,
            } => {
                let (open, closed, err) = {
                    let s = state.lock().unwrap();
                    (s.open, s.closed, s.error.clone())
                };
                if let Some(msg) = err
                    && closed
                {
                    WS_SOCKETS.lock().unwrap().remove(&id);
                    finished.push((task.address, Err(msg)));
                    continue;
                }
                if closed {
                    WS_SOCKETS.lock().unwrap().remove(&id);
                    finished.push((task.address, Err("Connection closed".to_owned())));
                    continue;
                }
                if !open {
                    PingPhase::Connecting {
                        id,
                        state,
                        host,
                        port,
                    }
                } else {
                    let mut conn =
                        Connection::from_transport(Box::new(WsTransport { id, state }));
                    let send_res = conn
                        .send(
                            &handshake::Serverbound::Intention(handshake::Intention {
                                protocol: PROTOCOL_VERSION,
                                host,
                                port,
                                intent: handshake::STATUS,
                            })
                            .encode(),
                        )
                        .and_then(|_| conn.send(&status::Serverbound::StatusRequest(Empty).encode()));
                    if let Err(e) = send_res {
                        conn.writer.shutdown();
                        finished.push((task.address, Err(e.to_string())));
                        continue;
                    }
                    PingPhase::WaitStatus { conn }
                }
            }
            PingPhase::WaitStatus { mut conn } => match conn.reader.try_recv() {
                Ok(Some((id, payload))) => {
                    match status::Clientbound::decode(id, &payload) {
                        Ok(status::Clientbound::StatusResponse(s)) => {
                            match serde_json::from_str::<serde_json::Value>(&s.json) {
                                Ok(json) => {
                                    let ping_sent_at = Instant::now();
                                    if let Err(e) = conn.send(
                                        &status::Serverbound::PingRequest(status::Ping { time: 1 })
                                            .encode(),
                                    ) {
                                        conn.writer.shutdown();
                                        finished.push((task.address, Err(e.to_string())));
                                        continue;
                                    }
                                    PingPhase::WaitPong {
                                        conn,
                                        json,
                                        ping_sent_at,
                                    }
                                }
                                Err(e) => {
                                    conn.writer.shutdown();
                                    finished.push((task.address, Err(e.to_string())));
                                    continue;
                                }
                            }
                        }
                        Ok(_) => {
                            conn.writer.shutdown();
                            finished.push((task.address, Err("Unexpected status reply".to_owned())));
                            continue;
                        }
                        Err(e) => {
                            conn.writer.shutdown();
                            finished.push((task.address, Err(e.to_string())));
                            continue;
                        }
                    }
                }
                Ok(None) => PingPhase::WaitStatus { conn },
                Err(e) => {
                    conn.writer.shutdown();
                    finished.push((task.address, Err(e.to_string())));
                    continue;
                }
            },
            PingPhase::WaitPong {
                mut conn,
                json,
                ping_sent_at,
            } => match conn.reader.try_recv() {
                Ok(Some(_)) => {
                    let ms = ping_sent_at.elapsed().as_millis();
                    conn.writer.shutdown();
                    finished.push((task.address, Ok((json, ms))));
                    continue;
                }
                Ok(None) => PingPhase::WaitPong {
                    conn,
                    json,
                    ping_sent_at,
                },
                Err(e) => {
                    conn.writer.shutdown();
                    finished.push((task.address, Err(e.to_string())));
                    continue;
                }
            },
        };

        task.phase = next_phase;
        remaining.push(task);
    }

    WS_PINGS.lock().unwrap().extend(remaining);
    finished
}
