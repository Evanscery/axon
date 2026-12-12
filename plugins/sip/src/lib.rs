//! The phone line. A SIP account (the user's own number at their phone service) whose
//! calls become `call.*` events, a record on this device, and a stream of audio frames
//! for the voice plugin that does the talking.
//!
//! ```text
//! call.place ─► waiting ─(the user confirms: call.dial)─► dialing ─► ringing ─► talking ─► ended
//! a call to the number ─────────────────────────────────► ringing ─(call.answer)──┘
//! ```
//!
//! One call at a time. A call the model asks for waits for the user unless they turned
//! that off; emergency numbers are never called; a call is cut after `max_minutes`.
//! When a call that reached the network is over, `call.ended` carries what was said to
//! the wake flow, which decides whether and how the user hears about it.

pub mod config;
pub mod db;
pub mod media;
pub mod sdp;
pub mod ua;

use axon_contracts::call::{
    self, Call, Direction, Line, LineState, List, Listen, Outcome, Place, Record, Ref, Speaker, State, Voice,
};
use axon_contracts::Item;
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, Error, FluentValue, Manifest, Plugin, Result, Value};
use config::{dialled, valid, SipConfig};
use rsipstack::sip::StatusCode;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use ua::{How, Leg, Signal, Ua};

/// The call that is on the network now.
struct Live {
    call: Call,
    leg: Leg,
    /// An incoming call's description of the caller's audio, until we answer.
    offer: Vec<u8>,
    /// A call we placed: our audio socket, until the other side picks up.
    socket: Option<UdpSocket>,
    /// Stops the audio.
    media: Option<CancellationToken>,
    /// Tells the audio about the user listening in and taking over.
    control: Option<UnboundedSender<media::Control>>,
    /// We stopped waiting for the other side to pick up.
    gave_up: bool,
}

#[derive(Clone)]
struct Inner {
    ctx: Ctx,
    cfg: Arc<SipConfig>,
    ua: Arc<Mutex<Option<Arc<Ua>>>>,
    line: Arc<Mutex<LineState>>,
    /// What each voice plugin last said about itself.
    voices: Arc<Mutex<HashMap<String, Voice>>>,
    live: Arc<tokio::sync::Mutex<Option<Live>>>,
}

impl Inner {
    fn t(&self, key: &str, args: &[(&str, FluentValue)]) -> String {
        self.ctx.i18n.t(key, args)
    }

    fn refuse(&self, capability: &str, key: &str, args: &[(&str, FluentValue)]) -> Error {
        Error::InvalidArgs { capability: capability.into(), message: self.t(key, args) }
    }

    fn lines(&self) -> Vec<LineState> {
        let mut line = self.line.lock().unwrap().clone();
        let voice = self.voice();
        line.voice = voice.is_ok();
        line.voice_error = voice.err().flatten();
        vec![line]
    }

    fn tell_line(&self) {
        if let Some(line) = self.lines().into_iter().next() {
            let _ = self.ctx.emit(call::TOPIC_LINE, json!(line));
        }
    }

    /// `Err` holds why no voice can take a call, in the voice's own words if it gave any.
    fn voice(&self) -> std::result::Result<(), Option<String>> {
        let voices = self.voices.lock().unwrap();
        if voices.values().any(|v| v.ready) {
            return Ok(());
        }
        Err(voices.values().find_map(|v| v.error.clone()))
    }

    fn save(&self, call: &Call) -> Result<()> {
        db::save(&self.ctx.store, call)?;
        let _ = self.ctx.emit(call::TOPIC_STATE, json!(call));
        Ok(())
    }

    fn language(&self, asked: Option<&str>) -> String {
        asked
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .or(Some(self.cfg.language.trim()).filter(|l| !l.is_empty()))
            .map(str::to_string)
            .unwrap_or_else(|| self.ctx.i18n.locale())
    }

    fn blocked(&self, number: &str) -> bool {
        self.cfg.blocked.iter().any(|b| dialled(b) == number)
    }

    fn found(&self, capability: &str, id: &str) -> Result<Call> {
        db::get(&self.ctx.store, id)?
            .ok_or_else(|| self.refuse(capability, "sip-no-call", &[("id", id.to_string().into())]))
    }

    // ── What the user and the model ask for ─────────────────────────────────────────

    async fn place(&self, args: Place, caller: &str) -> Result<Call> {
        if !self.cfg.on() {
            return Err(self.refuse(call::PLACE, "sip-no-line", &[]));
        }
        let number = dialled(&args.number);
        if !valid(&number) {
            return Err(self.refuse(call::PLACE, "sip-bad-number", &[("number", args.number.clone().into())]));
        }
        if self.blocked(&number) {
            return Err(self.refuse(call::PLACE, "sip-blocked", &[("number", number.into())]));
        }
        if args.goal.trim().is_empty() {
            return Err(self.refuse(call::PLACE, "sip-need-goal", &[]));
        }
        let call = Call {
            id: new_id(),
            line: self.ctx.id.clone(),
            direction: Direction::Out,
            peer: number,
            state: State::Waiting,
            goal: args.goal.trim().to_string(),
            language: self.language(args.language.as_deref()),
            by: caller.to_string(),
            created: now_ms(),
            ..Default::default()
        };
        self.save(&call)?;
        if caller.starts_with("agent:") && self.cfg.confirm {
            return Ok(call);
        }
        self.dial(&call.id, caller).await
    }

    async fn dial(&self, id: &str, caller: &str) -> Result<Call> {
        if caller.starts_with("agent:") && self.cfg.confirm {
            return Err(Error::Refused(self.t("sip-dial-confirm", &[])));
        }
        let mut call = self.found(call::DIAL, id)?;
        if call.state != State::Waiting {
            return Err(self.refuse(call::DIAL, "sip-not-waiting", &[]));
        }
        if self.blocked(&call.peer) {
            return Err(self.refuse(call::DIAL, "sip-blocked", &[("number", call.peer.clone().into())]));
        }
        let ua = self.ua.lock().unwrap().clone();
        let online = self.line.lock().unwrap().state == "online";
        let Some(ua) = ua.filter(|_| online) else {
            return Err(self.refuse(call::DIAL, "sip-offline", &[]));
        };
        if let Err(why) = self.voice() {
            return Err(self.no_voice(call::DIAL, why));
        }
        let mut live = self.live.lock().await;
        if live.is_some() {
            return Err(self.refuse(call::DIAL, "sip-busy", &[]));
        }
        let socket = media::bind(ua.local_ip(), (self.cfg.audio_port_first, self.cfg.audio_port_last))
            .await
            .map_err(Error::plugin)?;
        let port = socket.local_addr().map_err(Error::plugin)?.port();
        let leg = ua
            .invite(&call.peer, sdp::offer(ua.local_ip(), port))
            .map_err(Error::plugin)?;
        call.state = State::Dialing;
        self.save(&call)?;
        *live = Some(Live {
            call: call.clone(),
            leg,
            offer: Vec::new(),
            socket: Some(socket),
            media: None,
            control: None,
            gave_up: false,
        });
        drop(live);

        // Nobody picks up: stop ringing them.
        let inner = self.clone();
        let id = call.id.clone();
        let patience = Duration::from_secs(u64::from(self.cfg.ring_seconds.max(1)));
        tokio::spawn(async move {
            tokio::time::sleep(patience).await;
            let mut live = inner.live.lock().await;
            if let Some(l) = live.as_mut().filter(|l| l.call.id == id && l.call.state != State::Talking) {
                l.gave_up = true;
                let leg = l.leg.clone();
                drop(live);
                leg.hangup();
                inner.finish(&id, Outcome::NoAnswer, None).await;
            }
        });
        Ok(call)
    }

    fn no_voice(&self, capability: &str, why: Option<String>) -> Error {
        match why {
            Some(why) => self.refuse(capability, "sip-voice-not-ready", &[("why", why.into())]),
            None => self.refuse(capability, "sip-no-voice", &[]),
        }
    }

    /// Picks up the incoming call that is ringing.
    async fn answer(&self, id: &str) -> Result<Call> {
        if let Err(why) = self.voice() {
            return Err(self.no_voice(call::ANSWER, why));
        }
        let ua = self.ua.lock().unwrap().clone();
        let mut guard = self.live.lock().await;
        let (Some(live), Some(ua)) = (guard.as_mut(), ua) else {
            return Err(self.refuse(call::ANSWER, "sip-not-ringing", &[]));
        };
        if live.call.id != id || live.call.direction != Direction::In || live.call.state != State::Ringing {
            return Err(self.refuse(call::ANSWER, "sip-not-ringing", &[]));
        }
        let remote = match sdp::remote(&live.offer) {
            Ok(remote) => remote,
            Err(e) => {
                live.leg.refuse(StatusCode::NotAcceptableHere);
                drop(guard);
                self.finish(id, Outcome::Failed, Some(e.clone())).await;
                return Err(Error::plugin(e));
            }
        };
        let socket = media::bind(ua.local_ip(), (self.cfg.audio_port_first, self.cfg.audio_port_last))
            .await
            .map_err(Error::plugin)?;
        let port = socket.local_addr().map_err(Error::plugin)?.port();
        live.leg
            .accept(sdp::answer(ua.local_ip(), port, remote.codec))
            .map_err(Error::plugin)?;
        self.connect(live, remote, socket)
    }

    /// The call is connected: its audio becomes the stream and the voice is told.
    fn connect(&self, live: &mut Live, remote: sdp::Remote, socket: UdpSocket) -> Result<Call> {
        let end = self
            .ctx
            .open_stream(call::STREAM_AUDIO, &live.call.id, media::WAITING_FRAMES)?;
        let cancel = CancellationToken::new();
        let (control, control_rx) = unbounded_channel();
        let (told, mut told_rx) = unbounded_channel();
        live.media = Some(cancel.clone());
        live.control = Some(control);
        live.call.state = State::Talking;
        live.call.started = Some(now_ms());
        let call = live.call.clone();

        let inner = self.clone();
        let id = call.id.clone();
        let parties = media::Parties {
            voice: end,
            control: control_rx,
            told,
            limit: Duration::from_secs(u64::from(self.cfg.max_minutes.max(1)) * 60),
        };
        tokio::spawn(async move {
            let audio = media::run(socket, remote, parties, cancel);
            tokio::pin!(audio);
            let stopped = loop {
                tokio::select! {
                    stopped = &mut audio => break stopped,
                    Some(media::Told::ListenerLeft) = told_rx.recv() => inner.listener_left(&id).await,
                }
            };
            // Nobody left on our side (the voice let go, the time is up, or the user who
            // took the call stopped listening): the call ends.
            if stopped != media::Stopped::Cancelled {
                inner.hang_up_live(&id).await;
            }
        });

        self.save(&call)?;
        let _ = self.ctx.emit(call::TOPIC_STARTED, json!(call));
        Ok(call)
    }

    /// Ends the live call from our side, whatever state it is in.
    async fn hang_up_live(&self, id: &str) -> Option<Call> {
        let (leg, call) = {
            let live = self.live.lock().await;
            let live = live.as_ref().filter(|l| l.call.id == id)?;
            (live.leg.clone(), live.call.clone())
        };
        let outcome = match (call.direction, call.state) {
            (_, State::Talking) => Outcome::Completed,
            (Direction::In, _) => {
                leg.refuse(StatusCode::Decline);
                Outcome::Declined
            }
            _ => Outcome::Cancelled,
        };
        if !(call.direction == Direction::In && call.state != State::Talking) {
            leg.hangup();
        }
        self.finish(id, outcome, None).await
    }

    /// The user starts or stops hearing the call, or takes it over (which needs hearing).
    async fn listen(&self, capability: &str, id: &str, on: bool, take: bool) -> Result<Call> {
        let mut guard = self.live.lock().await;
        let live = guard
            .as_mut()
            .filter(|l| l.call.id == id && l.call.state == State::Talking)
            .ok_or_else(|| self.refuse(capability, "sip-not-talking", &[]))?;
        let control = live.control.clone().ok_or_else(|| self.refuse(capability, "sip-not-talking", &[]))?;
        let gone = || self.refuse(capability, "sip-not-talking", &[]);
        if on && !live.call.listening {
            let end = self.ctx.open_stream(call::STREAM_MONITOR, id, media::WAITING_FRAMES)?;
            control.send(media::Control::Listen(end)).map_err(|_| gone())?;
            live.call.listening = true;
        }
        if !on && live.call.listening {
            control.send(media::Control::Unlisten).map_err(|_| gone())?;
            live.call.listening = false;
        }
        if take && !live.call.taken {
            control.send(media::Control::Take).map_err(|_| gone())?;
            live.call.taken = true;
        }
        let call = live.call.clone();
        drop(guard);
        self.save(&call)?;
        Ok(call)
    }

    /// The listener let go of the call's sound by itself (its device failed or closed).
    async fn listener_left(&self, id: &str) {
        let mut guard = self.live.lock().await;
        let Some(live) = guard.as_mut().filter(|l| l.call.id == id && l.call.listening) else { return };
        live.call.listening = false;
        let call = live.call.clone();
        drop(guard);
        let _ = self.save(&call);
    }

    async fn hangup(&self, id: &str) -> Result<Call> {
        let mut call = self.found(call::HANGUP, id)?;
        if call.state == State::Waiting {
            call.state = State::Ended;
            call.ended = Some(now_ms());
            call.outcome = Some(Outcome::Cancelled);
            self.save(&call)?;
            return Ok(call);
        }
        match self.hang_up_live(id).await {
            Some(call) => Ok(call),
            None => self.found(call::HANGUP, id),
        }
    }

    fn note(&self, mut line: Line) -> Result<Value> {
        self.found(call::NOTE, &line.call)?;
        line.text = line.text.trim().to_string();
        if line.text.is_empty() {
            return Ok(json!({}));
        }
        if line.ts == 0 {
            line.ts = now_ms();
        }
        db::note(&self.ctx.store, &line)?;
        Ok(json!({}))
    }

    // ── What the network says ───────────────────────────────────────────────────────

    async fn on_signal(&self, signal: Signal) {
        match signal {
            Signal::Line { state, error } => {
                {
                    let mut line = self.line.lock().unwrap();
                    line.state = state.to_string();
                    line.error = error;
                }
                self.tell_line();
            }
            Signal::Incoming { leg, peer, name, offer } => self.incoming(leg, peer, name, offer).await,
            Signal::Ringing { sip } => {
                let mut live = self.live.lock().await;
                if let Some(l) = live.as_mut().filter(|l| l.leg.sip == sip && l.call.state == State::Dialing) {
                    l.call.state = State::Ringing;
                    let _ = self.save(&l.call);
                }
            }
            Signal::Answered { sip, answer } => {
                let mut guard = self.live.lock().await;
                let Some(live) = guard.as_mut().filter(|l| {
                    l.leg.sip == sip && l.call.direction == Direction::Out && l.call.state != State::Talking
                }) else {
                    return;
                };
                let id = live.call.id.clone();
                let connected = match (sdp::remote(&answer), live.socket.take()) {
                    (Ok(remote), Some(socket)) => self.connect(live, remote, socket).map_err(|e| e.to_string()),
                    (Err(e), _) => Err(e),
                    (_, None) => Err("no audio socket".to_string()),
                };
                if let Err(e) = connected {
                    let leg = live.leg.clone();
                    drop(guard);
                    leg.hangup();
                    self.finish(&id, Outcome::Failed, Some(e)).await;
                }
            }
            Signal::Ended { sip, how } => {
                let found = {
                    let live = self.live.lock().await;
                    live.as_ref()
                        .filter(|l| l.leg.sip == sip)
                        .map(|l| (l.call.clone(), l.gave_up))
                };
                let Some((call, gave_up)) = found else { return };
                let incoming = call.direction == Direction::In;
                let (outcome, error) = match how {
                    How::Bye if call.started.is_some() => (Outcome::Completed, None),
                    How::Bye | How::Cancel if incoming => (Outcome::Missed, None),
                    How::Bye | How::Cancel if gave_up => (Outcome::NoAnswer, None),
                    How::Bye | How::Cancel => (Outcome::Cancelled, None),
                    How::Busy => (Outcome::Busy, None),
                    How::Declined => (Outcome::Declined, None),
                    How::NoAnswer if incoming => (Outcome::Missed, None),
                    How::NoAnswer => (Outcome::NoAnswer, None),
                    How::Failed(e) => (Outcome::Failed, Some(e)),
                };
                self.finish(&call.id, outcome, error).await;
            }
        }
    }

    async fn incoming(&self, leg: Leg, peer: String, name: Option<String>, offer: Vec<u8>) {
        let mut call = Call {
            id: new_id(),
            line: self.ctx.id.clone(),
            direction: Direction::In,
            peer,
            peer_name: name,
            state: State::Ringing,
            language: self.language(None),
            created: now_ms(),
            ..Default::default()
        };
        let mut live = self.live.lock().await;
        if live.is_some() {
            // One call at a time: the caller hears busy, the user sees a missed call.
            leg.refuse(StatusCode::BusyHere);
            drop(live);
            call.state = State::Ended;
            call.ended = Some(call.created);
            call.outcome = Some(Outcome::Missed);
            let _ = self.save(&call);
            self.hand_over(call);
            return;
        }
        leg.ring();
        let _ = self.save(&call);
        *live = Some(Live { call: call.clone(), leg: leg.clone(), offer, socket: None, media: None, control: None, gave_up: false });
        drop(live);

        let id = call.id.clone();
        if self.cfg.answer && self.voice().is_ok() {
            let inner = self.clone();
            let id = id.clone();
            let wait = Duration::from_secs(u64::from(self.cfg.answer_after_seconds));
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                if let Err(e) = inner.answer(&id).await {
                    tracing::debug!(error = %e, "incoming call not answered");
                }
            });
        }
        // Nobody answers: stop ringing here.
        let inner = self.clone();
        let patience = Duration::from_secs(u64::from(self.cfg.ring_seconds.max(1)));
        tokio::spawn(async move {
            tokio::time::sleep(patience).await;
            let ringing = {
                let live = inner.live.lock().await;
                live.as_ref().is_some_and(|l| l.call.id == id && l.call.state == State::Ringing)
            };
            if ringing {
                leg.refuse(StatusCode::TemporarilyUnavailable);
                inner.finish(&id, Outcome::Missed, None).await;
            }
        });
    }

    /// The live call is over. Idempotent: whoever notices first ends it.
    async fn finish(&self, id: &str, outcome: Outcome, error: Option<String>) -> Option<Call> {
        let live = {
            let mut guard = self.live.lock().await;
            if guard.as_ref().is_some_and(|l| l.call.id == id) {
                guard.take()
            } else {
                None
            }
        }?;
        if let Some(media) = &live.media {
            media.cancel();
        }
        let mut call = live.call;
        call.listening = false;
        call.state = State::Ended;
        call.ended = Some(now_ms());
        call.outcome = Some(outcome);
        call.error = error;
        let _ = self.save(&call);
        self.hand_over(call.clone());
        Some(call)
    }

    /// Gives the finished call to the wake flow, once the voice had a moment to report
    /// the last things said.
    fn hand_over(&self, call: Call) {
        let inner = self.clone();
        let settle = Duration::from_millis(if call.started.is_some() { self.cfg.settle_ms } else { 0 });
        tokio::spawn(async move {
            tokio::time::sleep(settle).await;
            match inner.item(&call) {
                Ok(item) => {
                    let _ = inner.ctx.emit(call::TOPIC_ENDED, json!(item));
                }
                Err(e) => tracing::warn!(error = %e, "call not handed over"),
            }
        });
    }

    fn outcome_word(&self, outcome: Option<Outcome>) -> String {
        let key = match outcome {
            Some(Outcome::Completed) => "sip-outcome-completed",
            Some(Outcome::NoAnswer) => "sip-outcome-no-answer",
            Some(Outcome::Busy) => "sip-outcome-busy",
            Some(Outcome::Declined) => "sip-outcome-declined",
            Some(Outcome::Cancelled) => "sip-outcome-cancelled",
            Some(Outcome::Missed) => "sip-outcome-missed",
            Some(Outcome::Failed) | None => "sip-outcome-failed",
        };
        self.t(key, &[])
    }

    fn item(&self, call: &Call) -> Result<Item> {
        let who = match &call.peer_name {
            Some(name) => format!("{name} ({})", call.peer),
            None => call.peer.clone(),
        };
        let incoming = call.direction == Direction::In;
        let title = self.t(
            if incoming { "sip-title-in" } else { "sip-title-out" },
            &[("peer", who.clone().into()), ("outcome", self.outcome_word(call.outcome).into())],
        );
        let mut text = Vec::new();
        if !call.goal.is_empty() {
            text.push(self.t("sip-item-goal", &[("goal", call.goal.clone().into())]));
        }
        if let Some(error) = &call.error {
            text.push(self.t("sip-item-error", &[("error", error.clone().into())]));
        }
        if call.taken {
            text.push(self.t("sip-item-taken", &[]));
        }
        let lines = db::notes(&self.ctx.store, &call.id)?;
        if lines.is_empty() {
            text.push(self.t("sip-item-nothing-said", &[]));
        }
        let (assistant, peer) = (self.t("sip-who-assistant", &[]), self.t("sip-who-peer", &[]));
        for line in &lines {
            let speaker = if line.who == Speaker::Assistant { &assistant } else { &peer };
            text.push(format!("{speaker}: {}", line.text));
        }
        Ok(Item {
            kind: "call".into(),
            id: call.id.clone(),
            source: call.line.clone(),
            ts: call.ended.unwrap_or_else(now_ms),
            from: incoming.then_some(who),
            title,
            text: text.join("\n"),
            hints: Default::default(),
            meta: serde_json::to_value(call)?,
        })
    }
}

#[derive(Default)]
pub struct Sip {
    tasks: Mutex<Vec<JoinHandle<()>>>,
    ua: Mutex<Option<Arc<Mutex<Option<Arc<Ua>>>>>>,
}

#[async_trait]
impl Plugin for Sip {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "sip".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [
                call::LINES,
                call::PLACE,
                call::DIAL,
                call::ANSWER,
                call::HANGUP,
                call::LISTEN,
                call::TAKE,
                call::LIST,
                call::READ,
                call::NOTE,
                call::VOICE,
            ]
            .map(String::from)
            .to_vec(),
            emits: [call::TOPIC_LINE, call::TOPIC_STATE, call::TOPIC_STARTED, call::TOPIC_ENDED]
                .map(String::from)
                .to_vec(),
            streams: vec![call::STREAM_AUDIO.into(), call::STREAM_MONITOR.into()],
            egress: Egress::Service,
            config_schema: serde_json::to_value(schemars::schema_for!(SipConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    /// Without an account nothing leaves the device.
    fn egress(&self, config: &Value) -> Egress {
        match serde_json::from_value::<SipConfig>(config.clone()) {
            Ok(cfg) if !cfg.on() => Egress::None,
            _ => Egress::Service,
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: SipConfig = ctx.config_as()?;
        ctx.i18n.load(
            "sip",
            &[
                ("en", include_str!("../../../locales/en/sip.ftl")), ("en", include_str!("../../../locales/en/prompts/sip.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/sip.ftl")), ("zh-CN", include_str!("../../../locales/zh-CN/prompts/sip.ftl")),
                ("ja", include_str!("../../../locales/ja/sip.ftl")), ("ja", include_str!("../../../locales/ja/prompts/sip.ftl")),
            ],
        )?;
        db::migrate(&ctx.store)?;
        // Calls cut off by the app stopping.
        for mut call in db::unfinished(&ctx.store, &ctx.id)? {
            call.state = State::Ended;
            call.ended = Some(now_ms());
            call.outcome = Some(Outcome::Failed);
            db::save(&ctx.store, &call)?;
        }

        let on = cfg.on();
        let inner = Inner {
            line: Arc::new(Mutex::new(LineState {
                line: ctx.id.clone(),
                address: if on { cfg.address() } else { String::new() },
                state: if on { "connecting" } else { "off" }.into(),
                error: None,
                voice: false,
                voice_error: None,
            })),
            ctx: ctx.clone(),
            cfg: Arc::new(cfg),
            ua: Default::default(),
            voices: Default::default(),
            live: Default::default(),
        };
        *self.ua.lock().unwrap() = Some(inner.ua.clone());

        let i = inner.clone();
        ctx.provide(FnCapability::new(call::LINES, "The phone line and whether it is connected.", move |_: Value, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.lines())?) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            call::PLACE,
            "Phone someone for the user: an assistant voice makes the call and talks, in the language you name. \
             number: the phone number. goal: what to achieve and every detail needed for it (the request, names, \
             dates, times, what to do if it cannot be done); the voice in the call knows nothing else. Unless the \
             result's state is `dialing`, the call waits (`waiting`) for the user's confirmation: tell them it is \
             ready to confirm, and do not claim it was made. The result of the call arrives later by itself.",
            move |p: Place, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.place(p, &cx.caller).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            call::DIAL,
            "Make a call that waits for confirmation. Called when the user confirms it.",
            move |r: Ref, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.dial(&r.call, &cx.caller).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(call::ANSWER, "Let the assistant answer the call that is ringing.", move |r: Ref, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.answer(&r.call).await?)?) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            call::HANGUP,
            "End a call: drop one that waits for confirmation, decline one that rings, hang up one under way.",
            move |r: Ref, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.hangup(&r.call).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            call::LISTEN,
            "The user starts or stops hearing a call under way on this device.",
            move |l: Listen, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.listen(call::LISTEN, &l.call, l.on, false).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            call::TAKE,
            "The user takes over a call under way: they talk, the assistant's voice leaves the call.",
            move |r: Ref, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.listen(call::TAKE, &r.call, true, true).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            call::LIST,
            "The user's phone calls, newest first: made, received, missed, and those waiting for confirmation.",
            move |q: List, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(db::list(&i.ctx.store, q.state, q.limit.unwrap_or(20).min(200))?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(call::READ, "One phone call and what was said in it.", move |r: Ref, _cx| {
            let i = i.clone();
            async move {
                let call = i.found(call::READ, &r.call)?;
                let lines = db::notes(&i.ctx.store, &call.id)?;
                Ok(serde_json::to_value(Record { call, lines })?)
            }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(call::NOTE, "From the voice: one thing said in a call.", move |l: Line, _cx| {
            let i = i.clone();
            async move { i.note(l) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(call::VOICE, "From the voice: whether it can take calls.", move |v: Voice, cx| {
            let i = i.clone();
            async move {
                i.voices.lock().unwrap().insert(cx.caller.clone(), v);
                i.tell_line();
                Ok(json!({}))
            }
        }))?;

        if !on {
            return Ok(());
        }
        let password = ctx.secret("password")?.unwrap_or_default();
        let (signals, mut signal_rx) = unbounded_channel();
        let i = inner.clone();
        let task = tokio::spawn(async move {
            // The network may not be up yet when the app starts: keep trying.
            let mut retry = 5u64;
            let ua = loop {
                match Ua::start(&i.cfg, password.clone(), signals.clone()).await {
                    Ok(ua) => break ua,
                    Err(e) => {
                        i.on_signal(Signal::Line { state: "offline", error: Some(e) }).await;
                        tokio::time::sleep(Duration::from_secs(retry)).await;
                        retry = (retry * 2).min(300);
                    }
                }
            };
            *i.ua.lock().unwrap() = Some(ua);
            while let Some(signal) = signal_rx.recv().await {
                i.on_signal(signal).await;
            }
        });
        self.tasks.lock().unwrap().push(task);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        let ua = self.ua.lock().unwrap().take().and_then(|slot| slot.lock().unwrap().take());
        if let Some(ua) = ua {
            ua.stop().await;
        }
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        Ok(())
    }
}
