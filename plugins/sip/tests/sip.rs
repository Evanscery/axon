//! The line against a phone service that runs inside the test: a registrar and a phone
//! on loopback UDP, speaking real SIP and RTP. A stand-in voice plugin takes each call's
//! audio stream. Nothing leaves the machine and no model is involved.

use axon_contracts::call::{self, Call, Direction, LineState, Outcome, Record, Speaker, State};
use axon_contracts::Item;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, json, Ctx, Kernel, Layer, Manifest, Plugin, Subscription, Value};
use axon_sip::sdp::{self, Codec};
use axon_sip::Sip;
use rsipstack::dialog::dialog::{Dialog, DialogState, DialogStateSender, TerminatedReason};
use rsipstack::dialog::dialog_layer::DialogLayer;
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Header, Method, StatusCode, Uri};
use rsipstack::transaction::key::TransactionRole;
use rsipstack::transport::udp::UdpConnection;
use rsipstack::transport::TransportLayer;
use rsipstack::EndpointBuilder;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

/// The sample the voice sends; the phone must receive the µ-law byte for it.
const VOICE_SAMPLE: i16 = 8000;
/// The µ-law byte the phone sends; the voice must hear the sample it decodes to.
const PHONE_BYTE: u8 = 0x9b;
const GOAL: &str = "Book a table for two at 19:00 on Friday.";

fn ulaw(sample: i16) -> u8 {
    audio_codec::create_encoder(audio_codec::CodecType::PCMU).encode(&[sample])[0]
}

fn linear(byte: u8) -> i16 {
    audio_codec::create_decoder(audio_codec::CodecType::PCMU).decode(&[byte])[0]
}

fn sip_uri(text: String) -> Uri {
    Uri::try_from(text.as_str()).unwrap()
}

// ── The phone service ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Picks {
    Up,
    Busy,
    /// Lets it ring.
    Never,
}

#[derive(Default)]
struct Seen {
    /// Users the line asked to call.
    invited: Vec<String>,
    /// RTP payload bytes received from the line.
    heard: Vec<u8>,
    /// Where the line said it can be reached.
    contact: Option<Uri>,
    /// The call under way, to hang it up.
    dialog: Option<InviteDialog>,
    cancelled: bool,
}

struct Phone {
    addr: SocketAddr,
    seen: Arc<Mutex<Seen>>,
    dialogs: Arc<DialogLayer>,
    states: DialogStateSender,
    token: CancellationToken,
}

/// Sends a constant tone to `to` and keeps what arrives.
fn talk(socket: UdpSocket, to: SocketAddr, seen: Arc<Mutex<Seen>>, stop: CancellationToken) {
    tokio::spawn(async move {
        let mut seq = 0u16;
        let mut buf = [0u8; 1500];
        let mut clock = tokio::time::interval(Duration::from_millis(20));
        loop {
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = clock.tick() => {
                    let packet = rtp_rs::RtpPacketBuilder::new()
                        .payload_type(0)
                        .ssrc(7)
                        .sequence(rtp_rs::Seq::from(seq))
                        .timestamp(u32::from(seq) * 160)
                        .payload(&[PHONE_BYTE; 160])
                        .build()
                        .unwrap();
                    seq = seq.wrapping_add(1);
                    socket.send_to(&packet, to).await.ok();
                }
                Ok((len, _)) = socket.recv_from(&mut buf) => {
                    if let Ok(rtp) = rtp_rs::RtpReader::new(&buf[..len]) {
                        seen.lock().unwrap().heard.extend_from_slice(rtp.payload());
                    }
                }
            }
        }
    });
}

impl Phone {
    async fn start(picks: Picks) -> Phone {
        let token = CancellationToken::new();
        let transport = TransportLayer::new(token.clone());
        let connection =
            UdpConnection::create_connection("127.0.0.1:0".parse().unwrap(), None, Some(token.child_token()))
                .await
                .unwrap();
        transport.add_transport(connection.into());
        let mut builder = EndpointBuilder::new();
        builder.with_cancel_token(token.clone()).with_transport_layer(transport);
        let endpoint = builder.build();
        let mut incoming = endpoint.incoming_transactions().unwrap();
        let addr: SocketAddr = endpoint.get_addrs()[0].addr.to_string().parse().unwrap();
        let dialogs = Arc::new(DialogLayer::new(endpoint.inner.clone()));
        let (states, mut state_rx) = dialogs.new_dialog_state_channel();
        let seen = Arc::new(Mutex::new(Seen::default()));
        tokio::spawn(async move { endpoint.serve().await });

        let (d, s, sn) = (dialogs.clone(), states.clone(), seen.clone());
        tokio::spawn(async move {
            while let Some(mut tx) = incoming.recv().await {
                let in_dialog = tx.original.to_header().ok().and_then(|to| to.tag().ok().flatten()).is_some();
                if in_dialog {
                    if let Some(mut dialog) = d.match_dialog(&tx) {
                        tokio::spawn(async move { dialog.handle(&mut tx).await.ok() });
                    }
                    continue;
                }
                match tx.original.method {
                    Method::Register => {
                        let contact = tx.original.contact_header().ok().and_then(|c| c.typed().ok()).map(|c| c.uri);
                        sn.lock().unwrap().contact = contact;
                        tx.reply(StatusCode::OK).await.ok();
                    }
                    Method::Invite | Method::Ack => {
                        let me = sip_uri(format!("sip:phone@{addr}"));
                        if let Ok(mut dialog) = d.get_or_create_server_invite(&tx, s.clone(), None, Some(me)) {
                            tokio::spawn(async move { dialog.handle(&mut tx).await.ok() });
                        }
                    }
                    _ => {
                        tx.reply(StatusCode::OK).await.ok();
                    }
                }
            }
        });

        let (d, sn, stop) = (dialogs.clone(), seen.clone(), token.clone());
        tokio::spawn(async move {
            while let Some(state) = state_rx.recv().await {
                match state {
                    DialogState::Calling(id) => {
                        let Some(Dialog::Invite(dialog)) = d.get_dialog(&id) else { continue };
                        if dialog.role() != TransactionRole::Server {
                            continue;
                        }
                        let request = dialog.initial_request();
                        let user = request.uri.auth.as_ref().map(|a| a.user.clone()).unwrap_or_default();
                        sn.lock().unwrap().invited.push(user);
                        match picks {
                            Picks::Busy => {
                                dialog.reject(Some(StatusCode::BusyHere), None).ok();
                            }
                            Picks::Never => {
                                dialog.ringing(None, None).ok();
                            }
                            Picks::Up => {
                                dialog.ringing(None, None).ok();
                                let remote = sdp::remote(request.body()).unwrap();
                                let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                                let port = socket.local_addr().unwrap().port();
                                let answer = sdp::answer("127.0.0.1".parse().unwrap(), port, Codec::Pcmu);
                                dialog
                                    .accept(
                                        Some(vec![Header::ContentType("application/sdp".into())]),
                                        Some(answer.into_bytes()),
                                    )
                                    .unwrap();
                                sn.lock().unwrap().dialog = Some(dialog);
                                talk(socket, remote.addr, sn.clone(), stop.child_token());
                            }
                        }
                    }
                    DialogState::Terminated(id, reason) => {
                        if matches!(reason, TerminatedReason::UacCancel) {
                            sn.lock().unwrap().cancelled = true;
                        }
                        d.remove_dialog(&id);
                    }
                    _ => {}
                }
            }
        });
        Phone { addr, seen, dialogs, states, token }
    }

    /// Calls the line, as Alice. Returns the call once the line picked up; `None` when
    /// it did not.
    async fn call_the_line(&self) -> Option<InviteDialog> {
        let contact = self.seen.lock().unwrap().contact.clone().expect("the line registered");
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let me = sip_uri(format!("sip:alice@{}", self.addr));
        let option = InviteOption {
            caller_display_name: Some("Alice".into()),
            caller: me.clone(),
            callee: contact,
            contact: me,
            content_type: Some("application/sdp".into()),
            offer: Some(sdp::offer("127.0.0.1".parse().unwrap(), port).into_bytes()),
            ..Default::default()
        };
        let (dialog, response) = self.dialogs.do_invite(option, self.states.clone()).await.ok()?;
        let response = response?;
        if response.status_code != StatusCode::OK {
            return None;
        }
        let remote = sdp::remote(response.body()).unwrap();
        talk(socket, remote.addr, self.seen.clone(), self.token.child_token());
        Some(dialog)
    }

    fn seen<T>(&self, f: impl FnOnce(&Seen) -> T) -> T {
        f(&self.seen.lock().unwrap())
    }
}

// ── The stand-in voice ──────────────────────────────────────────────────────────────

#[derive(Default)]
struct Ears {
    /// First sample of every frame heard.
    heard: Vec<i16>,
    calls: Vec<Call>,
}

/// Takes the stream of every call, says one constant tone, writes down what it hears,
/// and with `leaves_after` lets go of the stream after that many frames.
#[derive(Clone)]
struct Voice {
    ears: Arc<Mutex<Ears>>,
    leaves_after: Option<usize>,
}

#[async_trait]
impl Plugin for Voice {
    fn manifest(&self) -> Manifest {
        Manifest { name: "call-pipecat".into(), version: "0".into(), ..Default::default() }
    }

    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        let mut started = ctx.subscribe(call::TOPIC_STARTED);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(event) = started.recv().await {
                let call: Call = serde_json::from_value(event.payload.clone()).unwrap();
                let mut end = ctx.take_stream(call::STREAM_AUDIO, &call.id).expect("the call's audio");
                me.ears.lock().unwrap().calls.push(call.clone());
                let said = json!({ "call": call.id, "who": "assistant", "text": "Hello, this is an assistant." });
                ctx.invoke(call::NOTE, said).await.unwrap();
                let frame: Vec<u8> = (0..160).flat_map(|_| VOICE_SAMPLE.to_le_bytes()).collect();
                let mut frames = 0;
                loop {
                    tokio::select! {
                        sent = end.tx.send(frame.clone()) => if sent.is_err() { break },
                        got = end.rx.recv() => match got {
                            Some(f) => {
                                assert_eq!(f.len(), call::FRAME_BYTES);
                                me.ears.lock().unwrap().heard.push(i16::from_le_bytes([f[0], f[1]]));
                                frames += 1;
                                if me.leaves_after == Some(frames) {
                                    let heard = json!({ "call": call.id, "who": "peer", "text": "Please call back tomorrow." });
                                    ctx.invoke(call::NOTE, heard).await.unwrap();
                                    break;
                                }
                            }
                            None => break,
                        },
                    }
                }
            }
        });
        Ok(())
    }
}

// ── The stand-in device of the user listening in ────────────────────────────────────

/// The sample the user's microphone sends once the call is taken.
const USER_SAMPLE: i16 = -12000;

#[derive(Default)]
struct Heard {
    /// First sample of every frame the user heard.
    frames: Vec<i16>,
    /// Times it took the call's sound.
    took: usize,
}

/// Takes `call.monitor` whenever a call is shown as listened to, keeps what it hears,
/// and once the call is taken speaks into it.
#[derive(Clone, Default)]
struct Listener {
    heard: Arc<Mutex<Heard>>,
}

#[async_trait]
impl Plugin for Listener {
    fn manifest(&self) -> Manifest {
        Manifest { name: "audio-device".into(), version: "0".into(), ..Default::default() }
    }

    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        let mut states = ctx.subscribe(call::TOPIC_STATE);
        let me = self.clone();
        tokio::spawn(async move {
            let taken = Arc::new(std::sync::atomic::AtomicBool::new(false));
            while let Some(event) = states.recv().await {
                let call: Call = serde_json::from_value(event.payload.clone()).unwrap();
                taken.store(call.taken, std::sync::atomic::Ordering::SeqCst);
                if !call.listening {
                    continue;
                }
                let Some(mut end) = ctx.take_stream(call::STREAM_MONITOR, &call.id) else { continue };
                me.heard.lock().unwrap().took += 1;
                let (me, taken) = (me.clone(), taken.clone());
                tokio::spawn(async move {
                    let frame: Vec<u8> = (0..160).flat_map(|_| USER_SAMPLE.to_le_bytes()).collect();
                    while let Some(f) = end.rx.recv().await {
                        assert_eq!(f.len(), call::FRAME_BYTES);
                        me.heard.lock().unwrap().frames.push(i16::from_le_bytes([f[0], f[1]]));
                        if taken.load(std::sync::atomic::Ordering::SeqCst) {
                            let _ = end.tx.try_send(frame.clone());
                        }
                    }
                });
            }
        });
        Ok(())
    }
}

// ── The world ───────────────────────────────────────────────────────────────────────

struct World {
    k: Kernel,
    phone: Phone,
    ears: Arc<Mutex<Ears>>,
    listener: Listener,
    states: Subscription,
    ended: Subscription,
}

async fn soon<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(8), f).await.expect("in time")
}

async fn world(picks: Picks, sip_config: &str, leaves_after: Option<usize>, locale: &str) -> World {
    let phone = Phone::start(picks).await;
    let ears = Arc::new(Mutex::new(Ears::default()));
    let voice = Voice { ears: ears.clone(), leaves_after };
    let listener = Listener::default();
    let l = listener.clone();
    let k = Kernel::builder()
        .i18n(Arc::new(axon_kernel::I18n::new(locale)))
        .plugin(Sip::default)
        .plugin(move || voice.clone())
        .plugin(move || l.clone())
        .build()
        .unwrap();
    let mut lines = k.subscribe(call::TOPIC_LINE);
    let (states, ended) = (k.subscribe(call::TOPIC_STATE), k.subscribe(call::TOPIC_ENDED));
    let text = format!(
        r#"
[[entry]]
id = "sip"
name = "sip"
[entry.config]
server = "{}"
user = "0501234567"
answer_after_seconds = 0
settle_ms = 100
{sip_config}

[[entry]]
id = "voice"
name = "call-pipecat"

[[entry]]
id = "speaker"
name = "audio-device"
"#,
        phone.addr
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    // Registered with the service.
    loop {
        let event = soon(lines.recv()).await.unwrap();
        let line: LineState = serde_json::from_value(event.payload.clone()).unwrap();
        if line.state == "online" {
            assert_eq!(line.address, "sip:0501234567@127.0.0.1");
            break;
        }
    }
    World { k, phone, ears, listener, states, ended }
}

impl World {
    async fn ready_voice(&self) {
        self.k.invoke(call::VOICE, json!({ "ready": true }), "voice").await.unwrap();
    }

    async fn ask<T: serde::de::DeserializeOwned>(&self, capability: &str, args: Value, by: &str) -> axon_kernel::Result<T> {
        Ok(serde_json::from_value(self.k.invoke(capability, args, by).await?).unwrap())
    }

    async fn place(&self, number: &str, by: &str) -> axon_kernel::Result<Call> {
        self.ask(call::PLACE, json!({ "number": number, "goal": GOAL, "language": "ja" }), by).await
    }

    /// The next time a call is in `state`.
    async fn until(&mut self, state: State) -> Call {
        let mut seen = Vec::new();
        loop {
            let Ok(event) = tokio::time::timeout(Duration::from_secs(8), self.states.recv()).await else {
                panic!("no call became {state:?}; seen: {seen:?}");
            };
            let call: Call = serde_json::from_value(event.unwrap().payload.clone()).unwrap();
            if call.state == state {
                return call;
            }
            seen.push((call.state, call.outcome));
        }
    }

    async fn handed_over(&mut self) -> Item {
        serde_json::from_value(soon(self.ended.recv()).await.unwrap().payload.clone()).unwrap()
    }

    async fn stop(self) {
        self.k.stop().await;
        self.phone.token.cancel();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_the_user_makes_connects_and_both_sides_hear_each_other() {
    let mut w = world(Picks::Up, "", None, "en").await;
    w.ready_voice().await;
    let call = w.place("(03) 1234-5678", "ui").await.unwrap();
    assert_eq!((call.state, call.direction), (State::Dialing, Direction::Out));
    assert_eq!((call.peer.as_str(), call.language.as_str()), ("0312345678", "ja"));

    let talking = w.until(State::Talking).await;
    assert!(talking.started.is_some());
    assert_eq!(w.phone.seen(|s| s.invited.clone()), ["0312345678"]);

    tokio::time::sleep(Duration::from_millis(700)).await;
    let at_phone = w.phone.seen(|s| s.heard.clone());
    assert!(at_phone.len() > 160 * 10, "the phone got {} bytes of audio", at_phone.len());
    let voiced = at_phone.iter().filter(|b| **b == ulaw(VOICE_SAMPLE)).count();
    assert!(voiced > at_phone.len() / 2, "the phone hears the voice: {voiced} of {}", at_phone.len());
    let at_voice = w.ears.lock().unwrap().heard.clone();
    assert!(at_voice.len() > 10, "the voice got {} frames", at_voice.len());
    assert!(at_voice.iter().all(|s| *s == linear(PHONE_BYTE)), "the voice hears the phone");
    assert_eq!(w.ears.lock().unwrap().calls[0].goal, GOAL);

    // The other side hangs up.
    let dialog = w.phone.seen(|s| s.dialog.clone()).unwrap();
    dialog.bye().await.unwrap();
    let ended = w.until(State::Ended).await;
    assert_eq!(ended.outcome, Some(Outcome::Completed));

    let item = w.handed_over().await;
    assert_eq!((item.kind.as_str(), item.id.as_str(), item.source.as_str()), ("call", call.id.as_str(), "sip"));
    assert_eq!(item.title, "Call to 0312345678: finished");
    assert_eq!(item.text, format!("Goal of the call: {GOAL}\nAssistant: Hello, this is an assistant."));
    assert_eq!(item.meta["outcome"], "completed");
    assert_eq!(item.from, None);

    let record: Record = w.ask(call::READ, json!({ "call": call.id }), "agent:chat:r1").await.unwrap();
    assert_eq!(record.lines.len(), 1);
    assert_eq!(record.lines[0].who, Speaker::Assistant);
    let listed: Vec<Call> = w.ask(call::LIST, json!({}), "ui").await.unwrap();
    assert_eq!(listed.len(), 1);
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_the_model_asks_for_waits_for_the_user_and_some_numbers_are_never_called() {
    let mut w = world(Picks::Up, "", None, "en").await;

    // Emergency numbers, however they are written, whoever asks.
    for number in ["110", "1 1 0", "１１９", "911"] {
        let e = w.place(number, "agent:chat:r1").await.unwrap_err().to_string();
        assert!(e.contains("never called by the assistant"), "{number}: {e}");
        assert!(w.place(number, "ui").await.is_err());
    }
    let e = w.place("tomorrow", "agent:chat:r1").await.unwrap_err().to_string();
    assert!(e.contains("not a phone number"), "{e}");

    // The model's call waits.
    let call = w.place("0312345678", "agent:chat:r1").await.unwrap();
    assert_eq!(call.state, State::Waiting);
    assert_eq!(call.by, "agent:chat:r1");
    let dial = json!({ "call": call.id });
    let e = w.ask::<Call>(call::DIAL, dial.clone(), "agent:chat:r1").await.unwrap_err().to_string();
    assert!(e.contains("only when the user confirms"), "{e}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(w.phone.seen(|s| s.invited.is_empty()), "nothing was dialled");
    let waiting: Vec<Call> = w.ask(call::LIST, json!({ "state": "waiting" }), "ui").await.unwrap();
    assert_eq!(waiting.len(), 1);

    // Confirming needs something that can talk.
    let e = w.ask::<Call>(call::DIAL, dial.clone(), "ui").await.unwrap_err().to_string();
    assert!(e.contains("Nothing on this device can speak"), "{e}");
    w.k.invoke(call::VOICE, json!({ "ready": false, "error": "no speech key" }), "voice").await.unwrap();
    let e = w.ask::<Call>(call::DIAL, dial.clone(), "ui").await.unwrap_err().to_string();
    assert!(e.contains("no speech key"), "{e}");
    let lines: Vec<LineState> = w.ask(call::LINES, json!({}), "ui").await.unwrap();
    assert!(!lines[0].voice && lines[0].state == "online");

    // The user confirms: it is dialled.
    w.ready_voice().await;
    let dialled: Call = w.ask(call::DIAL, dial.clone(), "ui").await.unwrap();
    assert_eq!(dialled.state, State::Dialing);
    w.until(State::Talking).await;
    let e = w.place("0311112222", "ui").await.unwrap_err().to_string();
    assert!(e.contains("Another call is under way"), "{e}");

    // The user hangs up; a waiting call is simply dropped.
    let over: Call = w.ask(call::HANGUP, dial, "ui").await.unwrap();
    assert_eq!((over.state, over.outcome), (State::Ended, Some(Outcome::Completed)));
    let second = w.place("0312345678", "agent:chat:r2").await.unwrap();
    let dropped: Call = w.ask(call::HANGUP, json!({ "call": second.id }), "ui").await.unwrap();
    assert_eq!(dropped.outcome, Some(Outcome::Cancelled));
    assert_eq!(w.phone.seen(|s| s.invited.len()), 1);
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_to_the_number_is_answered_and_ends_when_the_voice_is_done() {
    let mut w = world(Picks::Up, "language = \"zh-CN\"", Some(15), "zh-CN").await;
    w.ready_voice().await;
    let phone_side = w.phone.call_the_line().await.expect("the line picks up");

    let talking = w.until(State::Talking).await;
    assert_eq!(talking.direction, Direction::In);
    assert_eq!((talking.peer.as_str(), talking.peer_name.as_deref()), ("alice", Some("Alice")));
    assert_eq!(talking.language, "zh-CN");
    assert!(talking.goal.is_empty());

    // The voice heard enough and let go of the stream: the line hangs up.
    let ended = w.until(State::Ended).await;
    assert_eq!(ended.outcome, Some(Outcome::Completed));
    let item = w.handed_over().await;
    assert_eq!(item.title, "Alice (alice) 的来电：已结束");
    assert_eq!(item.from.as_deref(), Some("Alice (alice)"));
    assert_eq!(item.text, "助手: Hello, this is an assistant.\n对方: Please call back tomorrow.");
    assert!(w.ears.lock().unwrap().heard.iter().all(|s| *s == linear(PHONE_BYTE)));
    assert!(w.phone.seen(|s| s.heard.contains(&ulaw(VOICE_SAMPLE))));
    drop(phone_side);
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_number_and_one_that_never_picks_up_are_reported() {
    let mut w = world(Picks::Busy, "", None, "ja").await;
    w.ready_voice().await;
    let call = w.place("0312345678", "ui").await.unwrap();
    let ended = w.until(State::Ended).await;
    assert_eq!((ended.id.as_str(), ended.outcome), (call.id.as_str(), Some(Outcome::Busy)));
    let item = w.handed_over().await;
    assert_eq!(item.title, "0312345678 への発信：話し中");
    assert!(item.text.ends_with("会話はありませんでした。"), "{}", item.text);
    w.stop().await;

    let mut w = world(Picks::Never, "ring_seconds = 1", None, "en").await;
    w.ready_voice().await;
    w.place("0312345678", "ui").await.unwrap();
    w.until(State::Ringing).await;
    let ended = w.until(State::Ended).await;
    assert_eq!(ended.outcome, Some(Outcome::NoAnswer));
    assert_eq!(w.handed_over().await.title, "Call to 0312345678: no answer");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.phone.seen(|s| s.cancelled), "the phone stops ringing");
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_answering_off_a_call_rings_out_as_missed() {
    let mut w = world(Picks::Up, "answer = false\nring_seconds = 1", None, "en").await;
    w.ready_voice().await;
    assert!(w.phone.call_the_line().await.is_none(), "nobody picks up");
    let ended = w.until(State::Ended).await;
    assert_eq!((ended.direction, ended.outcome), (Direction::In, Some(Outcome::Missed)));
    assert_eq!(w.handed_over().await.title, "Call from Alice (alice): missed");
    let lines: Vec<LineState> = w.ask(call::LINES, json!({}), "ui").await.unwrap();
    assert_eq!(lines[0].state, "online");
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_user_listens_in_and_takes_the_call_over_and_the_voice_leaving_then_does_not_end_it() {
    // The voice lets go after about two seconds of the phone's sound.
    let mut w = world(Picks::Up, "", Some(100), "en").await;
    w.ready_voice().await;
    let call = w.place("0312345678", "ui").await.unwrap();
    w.until(State::Talking).await;
    let id = json!({ "call": call.id });

    // Listening: both sides, mixed.
    let listening: Call = w.ask(call::LISTEN, json!({ "call": call.id, "on": true }), "ui").await.unwrap();
    assert!(listening.listening && !listening.taken);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let both = linear(PHONE_BYTE).saturating_add(VOICE_SAMPLE);
    let heard = w.listener.heard.lock().unwrap().frames.clone();
    assert!(heard.len() > 10, "the user got {} frames", heard.len());
    assert!(heard.iter().filter(|s| **s == both).count() > heard.len() / 2, "the user hears both sides: {heard:?}");
    assert!(!w.phone.seen(|s| s.heard.contains(&ulaw(USER_SAMPLE))), "nothing of the user reaches the phone yet");

    // Stopping and starting again: the sound is open again.
    let stopped: Call = w.ask(call::LISTEN, json!({ "call": call.id, "on": false }), "ui").await.unwrap();
    assert!(!stopped.listening);
    w.ask::<Call>(call::LISTEN, id.clone(), "ui").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.listener.heard.lock().unwrap().took, 2);

    // Taken over: the phone hears the user; the user hears only the phone.
    let taken: Call = w.ask(call::TAKE, id.clone(), "ui").await.unwrap();
    assert!(taken.taken && taken.listening);
    let from = w.listener.heard.lock().unwrap().frames.len();
    let phone_from = w.phone.seen(|s| s.heard.len());
    // Past the moment the voice lets go.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let record: Record = w.ask(call::READ, id.clone(), "ui").await.unwrap();
    assert_eq!(record.call.state, State::Talking, "the voice leaving does not end a taken call");
    let at_phone = w.phone.seen(|s| s.heard[phone_from..].to_vec());
    let user = at_phone.iter().filter(|b| **b == ulaw(USER_SAMPLE)).count();
    assert!(user > at_phone.len() / 2, "the phone hears the user: {user} of {}", at_phone.len());
    assert!(!at_phone[at_phone.len() / 2..].contains(&ulaw(VOICE_SAMPLE)), "and no longer the voice");
    let heard = w.listener.heard.lock().unwrap().frames[from + 10..].to_vec();
    assert!(heard.iter().filter(|s| **s == linear(PHONE_BYTE)).count() > heard.len() / 2, "{heard:?}");

    // The user stops listening to a call they took: nobody is left on our side.
    w.ask::<Call>(call::LISTEN, json!({ "call": call.id, "on": false }), "ui").await.unwrap();
    let ended = w.until(State::Ended).await;
    assert_eq!(ended.outcome, Some(Outcome::Completed));
    assert!(ended.taken && !ended.listening);
    let item = w.handed_over().await;
    assert!(item.text.contains("The user took over the call."), "{}", item.text);

    // Only a call under way can be heard.
    let e = w.ask::<Call>(call::TAKE, id, "ui").await.unwrap_err().to_string();
    assert!(e.contains("not under way"), "{e}");
    w.stop().await;
}
