//! The SIP side of the line, over rsipstack: keep the account registered, turn what the
//! network says into [`Signal`]s, and place, answer and end calls. Nothing here knows
//! about audio or about the record of calls.

use crate::config::{is_address, SipConfig};
use rsipstack::dialog::authenticate::Credential;
use rsipstack::dialog::dialog::{Dialog, DialogState, DialogStateSender, TerminatedReason};
use rsipstack::dialog::dialog_layer::DialogLayer;
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::dialog::registration::Registration;
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Header, StatusCode, Uri};
use rsipstack::transaction::endpoint::TargetLocator;
use rsipstack::transaction::key::TransactionRole;
use rsipstack::transport::udp::UdpConnection;
use rsipstack::transport::{SipAddr, TransportLayer};
use rsipstack::EndpointBuilder;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// How a call stopped, as far as signalling can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// One side hung up a connected call.
    Bye,
    /// It was withdrawn while ringing.
    Cancel,
    Busy,
    Declined,
    NoAnswer,
    Failed(String),
}

pub enum Signal {
    /// `connecting`, `online`, `offline`, `auth_failed`.
    Line { state: &'static str, error: Option<String> },
    /// Someone calls this line.
    Incoming { leg: Leg, peer: String, name: Option<String>, offer: Vec<u8> },
    /// A call we placed rings at the other end.
    Ringing { sip: String },
    /// A call we placed was picked up; `answer` describes the other side's audio.
    Answered { sip: String, answer: Vec<u8> },
    Ended { sip: String, how: How },
}

/// One call on the network.
#[derive(Clone)]
pub struct Leg {
    /// The SIP Call-ID: what later signals name the call by.
    pub sip: String,
    dialog: InviteDialog,
}

impl Leg {
    pub fn ring(&self) {
        let _ = self.dialog.ringing(None, None);
    }

    /// Picks up an incoming call with our audio description.
    pub fn accept(&self, sdp: String) -> Result<(), String> {
        self.dialog
            .accept(
                Some(vec![Header::ContentType("application/sdp".into())]),
                Some(sdp.into_bytes()),
            )
            .map_err(|e| e.to_string())
    }

    /// Refuses an incoming call that has not been picked up.
    pub fn refuse(&self, code: StatusCode) {
        let _ = self.dialog.reject(Some(code), None);
    }

    /// Ends a call we placed (ringing or connected) or a connected incoming one. Does
    /// not wait for the network: a line that went dead must not hold the caller up.
    pub fn hangup(&self) {
        let dialog = self.dialog.clone();
        tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(10), dialog.hangup()).await.ok();
        });
    }
}

fn status_how(code: &StatusCode) -> How {
    match code {
        StatusCode::BusyHere | StatusCode::BusyEverywhere => How::Busy,
        StatusCode::Decline => How::Declined,
        StatusCode::TemporarilyUnavailable | StatusCode::RequestTimeout => How::NoAnswer,
        StatusCode::RequestTerminated => How::Cancel,
        other => How::Failed(format!("SIP {}", u16::from(other.clone()))),
    }
}

fn reason_how(reason: &TerminatedReason) -> How {
    match reason {
        TerminatedReason::UacBye | TerminatedReason::UasBye => How::Bye,
        TerminatedReason::UacCancel => How::Cancel,
        TerminatedReason::UacBusy | TerminatedReason::UasBusy => How::Busy,
        TerminatedReason::UasDecline => How::Declined,
        TerminatedReason::Timeout => How::Failed("no response".into()),
        TerminatedReason::ProxyAuthRequired => How::Failed("the service refused the account".into()),
        TerminatedReason::ProxyError(code)
        | TerminatedReason::UacOther(code)
        | TerminatedReason::UasOther(code) => status_how(code),
    }
}

/// Where requests go. Anything addressed to the account's own domain goes to the server
/// we registered with (its real port), and with a proxy set everything goes through it;
/// the rest (the other party's own address inside a call) goes where it says.
struct ViaServer {
    domain: String,
    server: SipAddr,
    everything: bool,
}

#[axon_kernel::async_trait]
impl TargetLocator for ViaServer {
    async fn locate(&self, uri: &Uri) -> rsipstack::Result<SipAddr> {
        let target = &uri.host_with_port;
        let ours = target.port.is_none() && target.host.to_string().eq_ignore_ascii_case(&self.domain);
        if self.everything || ours {
            return Ok(self.server.clone());
        }
        SipAddr::try_from(uri)
    }
}

pub struct Ua {
    dialogs: Arc<DialogLayer>,
    states: DialogStateSender,
    credential: Credential,
    caller: Uri,
    name: Option<String>,
    domain: String,
    /// How others reach us: our address as the server saw it, once registered.
    contact: Arc<RwLock<Uri>>,
    routes: Arc<RwLock<Vec<rsipstack::sip::typed::Route>>>,
    signals: UnboundedSender<Signal>,
    local_ip: IpAddr,
    /// Stops the registration (which then unregisters) ...
    quit: CancellationToken,
    /// ... and this stops everything.
    token: CancellationToken,
    registration: std::sync::Mutex<Option<JoinHandle<()>>>,
}

async fn resolve(host_port: &str) -> Result<SocketAddr, String> {
    let target = if host_port.rsplit_once(':').is_some_and(|(h, p)| !h.contains(':') && p.parse::<u16>().is_ok()) {
        host_port.to_string()
    } else {
        format!("{host_port}:5060")
    };
    let mut found = tokio::net::lookup_host(&target)
        .await
        .map_err(|e| format!("{target}: {e}"))?;
    found.next().ok_or_else(|| format!("{target}: no address"))
}

/// The address of this machine on the way to `server`: no packet is sent to find it.
fn local_ip_towards(server: SocketAddr) -> Result<IpAddr, String> {
    let any: SocketAddr = if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().unwrap();
    let probe = std::net::UdpSocket::bind(any).map_err(|e| e.to_string())?;
    probe.connect(server).map_err(|e| e.to_string())?;
    Ok(probe.local_addr().map_err(|e| e.to_string())?.ip())
}

fn uri(text: String) -> Result<Uri, String> {
    Uri::try_from(text.as_str()).map_err(|e| format!("{text}: {e}"))
}

impl Ua {
    pub async fn start(
        cfg: &SipConfig,
        password: String,
        signals: UnboundedSender<Signal>,
    ) -> Result<Arc<Ua>, String> {
        let user = cfg.user.trim().to_string();
        let domain = cfg.domain().to_string();
        let proxy = cfg.proxy.trim();
        let server_addr = resolve(if proxy.is_empty() { cfg.server.trim() } else { proxy }).await?;
        let local_ip = local_ip_towards(server_addr)?;

        let token = CancellationToken::new();
        let transport = TransportLayer::new(token.clone());
        let connection = UdpConnection::create_connection(
            SocketAddr::new(local_ip, cfg.port),
            None,
            Some(token.child_token()),
        )
        .await
        .map_err(|e| e.to_string())?;
        transport.add_transport(connection.into());

        let mut builder = EndpointBuilder::new();
        builder
            .with_cancel_token(token.clone())
            .with_user_agent("Axon")
            .with_transport_layer(transport)
            .with_target_locator(Box::new(ViaServer {
                domain: domain.clone(),
                server: SipAddr {
                    r#type: Some(rsipstack::sip::transport::Transport::Udp),
                    addr: server_addr.into(),
                },
                everything: !proxy.is_empty(),
            }));
        let endpoint = builder.build();
        let incoming = endpoint.incoming_transactions().map_err(|e| e.to_string())?;
        let inner = endpoint.inner.clone();
        let local = endpoint
            .get_addrs()
            .first()
            .cloned()
            .ok_or("no local address for signalling")?;
        let dialogs = Arc::new(DialogLayer::new(inner.clone()));
        let (states, mut state_rx) = dialogs.new_dialog_state_channel();

        let credential = Credential {
            username: user.clone(),
            password,
            realm: None,
            auth_username: Some(cfg.auth_user.trim().to_string()).filter(|s| !s.is_empty()),
        };
        let contact = Arc::new(RwLock::new(uri(format!("sip:{user}@{}", local.addr))?));
        let routes = Arc::new(RwLock::new(Vec::new()));
        let proxy_addr = (!proxy.is_empty()).then_some(server_addr);

        let ua = Arc::new(Ua {
            dialogs: dialogs.clone(),
            states: states.clone(),
            credential: credential.clone(),
            caller: uri(format!("sip:{user}@{domain}"))?,
            name: Some(cfg.name.trim().to_string()).filter(|s| !s.is_empty()),
            domain,
            contact: contact.clone(),
            routes: routes.clone(),
            signals: signals.clone(),
            local_ip,
            quit: CancellationToken::new(),
            token: token.clone(),
            registration: std::sync::Mutex::new(None),
        });

        tokio::spawn(async move { endpoint.serve().await });

        // Requests from the network: calls to us, and everything inside a call.
        {
            let dialogs = dialogs.clone();
            let states = states.clone();
            let contact = contact.clone();
            let token = token.clone();
            let mut incoming = incoming;
            tokio::spawn(async move {
                loop {
                    let mut tx = tokio::select! {
                        _ = token.cancelled() => break,
                        tx = incoming.recv() => match tx { Some(tx) => tx, None => break },
                    };
                    let in_dialog = tx
                        .original
                        .to_header()
                        .ok()
                        .and_then(|to| to.tag().ok().flatten())
                        .is_some();
                    if in_dialog {
                        match dialogs.match_dialog(&tx) {
                            Some(mut dialog) => {
                                tokio::spawn(async move { dialog.handle(&mut tx).await.ok() });
                            }
                            None => {
                                tx.reply(StatusCode::CallTransactionDoesNotExist).await.ok();
                            }
                        }
                        continue;
                    }
                    match tx.original.method {
                        rsipstack::sip::Method::Invite | rsipstack::sip::Method::Ack => {
                            let local_contact = contact.read().unwrap().clone();
                            match dialogs.get_or_create_server_invite(
                                &tx,
                                states.clone(),
                                None,
                                Some(local_contact),
                            ) {
                                Ok(mut dialog) => {
                                    tokio::spawn(async move { dialog.handle(&mut tx).await.ok() });
                                }
                                Err(_) => {
                                    tx.reply(StatusCode::CallTransactionDoesNotExist).await.ok();
                                }
                            }
                        }
                        // OPTIONS pings and the like.
                        _ => {
                            tx.reply(StatusCode::OK).await.ok();
                        }
                    }
                }
            });
        }

        // What happens to calls.
        {
            let dialogs = dialogs.clone();
            let signals = signals.clone();
            let token = token.clone();
            tokio::spawn(async move {
                loop {
                    let state = tokio::select! {
                        _ = token.cancelled() => break,
                        s = state_rx.recv() => match s { Some(s) => s, None => break },
                    };
                    let signal = match state {
                        DialogState::Calling(id) => match dialogs.get_dialog(&id) {
                            Some(Dialog::Invite(dialog)) if dialog.role() == TransactionRole::Server => {
                                let request = dialog.initial_request();
                                let from = request.from_header().ok().and_then(|f| f.typed().ok());
                                let peer = from
                                    .as_ref()
                                    .map(|f| match &f.uri.auth {
                                        Some(auth) => auth.user.clone(),
                                        None => f.uri.host_with_port.to_string(),
                                    })
                                    .unwrap_or_default();
                                let name = from
                                    .and_then(|f| f.display_name)
                                    .map(|n| n.trim_matches('"').trim().to_string())
                                    .filter(|n| !n.is_empty());
                                Some(Signal::Incoming {
                                    leg: Leg { sip: id.call_id.clone(), dialog },
                                    peer,
                                    name,
                                    offer: request.body().clone(),
                                })
                            }
                            _ => None,
                        },
                        DialogState::Early(id, _) => Some(Signal::Ringing { sip: id.call_id }),
                        DialogState::Confirmed(id, response) => Some(Signal::Answered {
                            sip: id.call_id,
                            answer: response.body().clone(),
                        }),
                        DialogState::Terminated(id, reason) => {
                            dialogs.remove_dialog(&id);
                            Some(Signal::Ended { sip: id.call_id, how: reason_how(&reason) })
                        }
                        _ => None,
                    };
                    if let Some(signal) = signal {
                        if signals.send(signal).is_err() {
                            break;
                        }
                    }
                }
            });
        }

        // The registration, renewed before it runs out.
        let server = uri(format!("sip:{}", cfg.server.trim()))?;
        let renew = cfg.register_seconds.max(60);
        let quit = ua.quit.clone();
        let task = tokio::spawn(async move {
            let mut registration = Registration::new(inner, Some(credential));
            registration.outbound_proxy = proxy_addr;
            let mut retry = 15u64;
            signals.send(Signal::Line { state: "connecting", error: None }).ok();
            loop {
                let wait = match registration.register(server.clone(), Some(renew)).await {
                    Ok(response) if response.status_code == StatusCode::OK => {
                        if let Some(public) = registration.discovered_public_address() {
                            if let Ok(seen) = uri(format!("sip:{user}@{public}")) {
                                *contact.write().unwrap() = seen;
                            }
                        }
                        *routes.write().unwrap() = registration.preloaded_route_set();
                        signals.send(Signal::Line { state: "online", error: None }).ok();
                        retry = 15;
                        (u64::from(registration.expires()) * 4 / 5).max(30)
                    }
                    Ok(response) => {
                        let code = u16::from(response.status_code.clone());
                        let state = if matches!(code, 401 | 403 | 407) { "auth_failed" } else { "offline" };
                        signals
                            .send(Signal::Line { state, error: Some(format!("SIP {code}")) })
                            .ok();
                        if state == "auth_failed" { 300 } else { retry }
                    }
                    Err(e) => {
                        signals
                            .send(Signal::Line { state: "offline", error: Some(e.to_string()) })
                            .ok();
                        retry
                    }
                };
                retry = (retry * 2).min(300);
                tokio::select! {
                    _ = quit.cancelled() => {
                        // Tell the server we are gone, so calls stop being sent here.
                        let bye = registration.register(server.clone(), Some(0));
                        tokio::time::timeout(Duration::from_secs(2), bye).await.ok();
                        break;
                    }
                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                }
            }
        });
        *ua.registration.lock().unwrap() = Some(task);
        Ok(ua)
    }

    /// The address our audio sockets bind to and our descriptions name.
    pub fn local_ip(&self) -> IpAddr {
        self.local_ip
    }

    /// Places a call to a number at the account's service, or to a SIP address.
    pub fn invite(self: &Arc<Self>, to: &str, offer: String) -> Result<Leg, String> {
        let callee = if is_address(to) {
            uri(if to.starts_with("sip:") { to.to_string() } else { format!("sip:{to}") })?
        } else {
            uri(format!("sip:{to}@{}", self.domain))?
        };
        let option = InviteOption {
            caller_display_name: self.name.clone(),
            caller: self.caller.clone(),
            callee,
            content_type: Some("application/sdp".into()),
            offer: Some(offer.into_bytes()),
            contact: self.contact.read().unwrap().clone(),
            credential: Some(self.credential.clone()),
            route_set: self.routes.read().unwrap().clone(),
            ..Default::default()
        };
        let (dialog, outcome) = self
            .dialogs
            .do_invite_async(option, self.states.clone())
            .map_err(|e| e.to_string())?;
        let sip = dialog.id().call_id;
        // The dialog's states say most of it; this catches what never became a dialog
        // (no route, no answer from the network at all).
        let signals = self.signals.clone();
        let id = sip.clone();
        tokio::spawn(async move {
            let how = match outcome.await {
                Ok(Ok((_, Some(response)))) if response.status_code == StatusCode::OK => {
                    signals
                        .send(Signal::Answered { sip: id, answer: response.body().clone() })
                        .ok();
                    return;
                }
                Ok(Ok((_, Some(response)))) => status_how(&response.status_code),
                Ok(Ok((_, None))) => How::Failed("no response".into()),
                Ok(Err(e)) => How::Failed(e.to_string()),
                Err(e) => How::Failed(e.to_string()),
            };
            signals.send(Signal::Ended { sip: id, how }).ok();
        });
        Ok(Leg { sip, dialog })
    }

    /// Unregisters and closes the socket.
    pub async fn stop(&self) {
        self.quit.cancel();
        let task = self.registration.lock().unwrap().take();
        if let Some(task) = task {
            tokio::time::timeout(Duration::from_secs(3), task).await.ok();
        }
        self.token.cancel();
    }
}
