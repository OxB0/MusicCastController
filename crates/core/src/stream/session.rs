use super::engine::{Engine, Sink};
use super::rtsp::{Response, RtspClient};
use super::Target;
use anyhow::{bail, Context, Result};
use socket2::{Domain, Protocol, Socket, Type};
use std::future::Future;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

const KEEPALIVE: Duration = Duration::from_secs(5);

/// The receiver is in use by someone else, or the user must act first.
/// Retrying would not help.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refused {}

pub enum Command {
    Volume(f32),
    Latency(u32),
}

pub struct Session {
    rtsp: RtspClient,
    url: String,
    engine: Arc<Engine>,
    sink: Arc<Sink>,
    listeners: [JoinHandle<()>; 2],
    following: watch::Receiver<bool>,
}

impl Session {
    pub async fn open(
        target: &Target,
        port: u16,
        needs_auth_setup: bool,
        engine: Arc<Engine>,
        latency: u32,
        volume: Option<f32>,
    ) -> Result<Self> {
        let remote = SocketAddr::new(target.address, port);
        let mut rtsp = RtspClient::connect(remote).await?;
        let local = rtsp.local_addr()?.ip();
        let mut id = [0u8; 4];
        let _ = getrandom::fill(&mut id);
        let stream_id = u32::from_be_bytes(id);
        let url = format!("rtsp://{}/{stream_id}", bracketed(local));

        rtsp.request("OPTIONS", "*", &[], &[]).await?;
        if needs_auth_setup {
            // Receivers with Apple's authentication chip expect a key
            // exchange before they accept audio, even unencrypted audio.
            let mut body = [0u8; 33];
            let _ = getrandom::fill(&mut body[1..]);
            body[0] = 1; // no encryption
            let kind = [("Content-Type", "application/octet-stream".to_string())];
            let reply = rtsp.request("POST", "/auth-setup", &kind, &body).await?;
            if reply.status != 200 {
                log::warn!("{}: auth-setup answered {}", target.name, reply.status);
            }
        }

        let family = |ip: IpAddr| if ip.is_ipv4() { "IP4" } else { "IP6" };
        let sdp = format!(
            "v=0\r\no=iTunes {stream_id} 0 IN {} {local}\r\ns=iTunes\r\nc=IN {} {}\r\nt=0 0\r\nm=audio 0 RTP/AVP 96\r\n\
             a=rtpmap:96 AppleLossless\r\na=fmtp:96 {} 0 16 40 10 14 2 255 0 0 {}\r\n",
            family(local),
            family(target.address),
            target.address,
            super::FRAMES_PER_PACKET,
            crate::audio::OUTPUT_RATE,
        );
        let kind = [("Content-Type", "application/sdp".to_string())];
        accept("ANNOUNCE", rtsp.request("ANNOUNCE", &url, &kind, sdp.as_bytes()).await?)?;

        let (asked, following) = watch::channel(false);
        let (control, timing, audio) = (bind(local)?, bind(local)?, bind(local)?);
        let timing_listener = tokio::spawn(answer_timing(tokio_socket(&timing)?, engine.clone(), asked));
        let transport = format!(
            "RTP/AVP/UDP;unicast;interleaved=0-1;mode=record;control_port={};timing_port={}",
            control.local_addr()?.port(),
            timing.local_addr()?.port(),
        );
        let setup = rtsp.request("SETUP", &url, &[("Transport", transport)], &[]).await;
        let setup = match setup.and_then(|r| accept("SETUP", r)) {
            Ok(reply) => reply,
            Err(error) => {
                timing_listener.abort();
                return Err(error);
            }
        };
        let transport = setup.header("Transport").unwrap_or_default().to_string();
        rtsp.session = setup.header("Session").map(|s| s.split(';').next().unwrap_or(s).to_string());
        let port = |name: &str| transport_port(&transport, name);
        let at = |port: u16| SocketAddr::new(target.address, port);

        let sink = Arc::new(Sink::new(
            audio,
            at(port("server_port").unwrap_or(0)),
            control.try_clone()?,
            at(port("control_port").unwrap_or(0)),
            latency,
        ));
        let control_listener = tokio::spawn(answer_control(tokio_socket(&control)?, engine.clone(), sink.clone()));
        let mut session = Self { rtsp, url, engine, sink, listeners: [timing_listener, control_listener], following };
        // From here on, dropping `session` cleans everything up.
        if session.sink.audio_addr.port() == 0 {
            bail!("the receiver did not say where to send audio");
        }
        if let Some(port) = port("timing_port").filter(|p| *p != 0) {
            // An outgoing packet makes stateful firewalls let the receiver's
            // clock requests in.
            let _ = timing.send_to(&timing_request(session.engine.clock.now()), at(port));
        }

        let head = session.engine.head();
        let headers = [
            ("Range", "npt=0-".to_string()),
            ("RTP-Info", format!("seq={};rtptime={}", head.sequence, head.timestamp)),
        ];
        accept("RECORD", session.rtsp.request("RECORD", &session.url, &headers, &[]).await?)?;
        if let Some(volume) = volume {
            session.set_volume(volume).await?;
        }
        session.engine.add(session.sink.clone());
        session.send_title().await?;
        Ok(session)
    }

    /// Resolves once the receiver asks for our clock. It cannot play without
    /// it, and a firewall that keeps the question out means silence.
    pub fn following(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut following = self.following.clone();
        async move {
            let gone = following.wait_for(|asked| *asked).await.is_err();
            if gone {
                std::future::pending().await
            }
        }
    }

    /// Keep the session alive until it fails or `commands` closes.
    /// Returns Ok when we were asked to stop. `last_volume` tracks what the
    /// user last chose, so that a reconnect does not jump back.
    pub async fn run(
        &mut self,
        commands: &mut mpsc::UnboundedReceiver<Command>,
        last_volume: &mut Option<f32>,
    ) -> Result<()> {
        let mut keepalive = tokio::time::interval(KEEPALIVE);
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        keepalive.tick().await;
        let mut resent = 0;
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    None => return Ok(()),
                    Some(Command::Volume(mut volume)) => {
                        // While dragging a slider only the latest value matters.
                        while let Ok(next) = commands.try_recv() {
                            match next {
                                Command::Volume(v) => volume = v,
                                Command::Latency(l) => self.sink.latency_frames.store(l, Ordering::Relaxed),
                            }
                        }
                        *last_volume = Some(volume);
                        self.set_volume(volume).await?;
                    }
                    Some(Command::Latency(frames)) => self.sink.latency_frames.store(frames, Ordering::Relaxed),
                },
                _ = keepalive.tick() => {
                    let now = self.sink.resent.load(Ordering::Relaxed);
                    if now > resent {
                        log::info!("{} packets were lost on the network and sent again", now - resent);
                        resent = now;
                    }
                    self.rtsp.request("OPTIONS", "*", &[], &[]).await?;
                }
                error = self.rtsp.closed() => return Err(error),
            }
        }
    }

    pub async fn close(mut self) {
        self.engine.remove(&self.sink);
        let url = self.url.clone();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.rtsp.request("TEARDOWN", &url, &[], &[])).await;
    }

    async fn set_volume(&mut self, percent: f32) -> Result<()> {
        let body = format!("volume: {:.6}\r\n", volume_db(percent));
        let kind = [("Content-Type", "text/parameters".to_string())];
        self.rtsp.request("SET_PARAMETER", &self.url, &kind, body.as_bytes()).await?;
        Ok(())
    }

    async fn send_title(&mut self) -> Result<()> {
        let item = [dmap("minm", "Computer audio".as_bytes()), dmap("asar", "MusicCast Controller".as_bytes())].concat();
        let headers = [
            ("Content-Type", "application/x-dmap-tagged".to_string()),
            ("RTP-Info", format!("rtptime={}", self.engine.head().timestamp)),
        ];
        // Purely cosmetic: receivers without a display may refuse it.
        self.rtsp.request("SET_PARAMETER", &self.url, &headers, &dmap("mlit", &item)).await?;
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.engine.remove(&self.sink);
        for listener in &self.listeners {
            listener.abort();
        }
    }
}

fn accept(step: &str, response: Response) -> Result<Response> {
    let refused = |text: &str| Err(Refused(text.to_string()).into());
    match response.status {
        200 => Ok(response),
        401 => refused("This receiver asks for a password, which is not supported yet."),
        403 | 470 => refused("This receiver only accepts paired devices. Allow everyone in its AirPlay settings."),
        453 => refused("Another device is playing to this receiver."),
        code => bail!("the receiver answered {step} with error {code}"),
    }
}

/// AirPlay volume runs from -30 dB to 0 dB, with -144 meaning mute.
fn volume_db(percent: f32) -> f32 {
    if percent <= 0.0 {
        -144.0
    } else {
        -30.0 + 30.0 * percent.min(100.0) / 100.0
    }
}

fn transport_port(transport: &str, name: &str) -> Option<u16> {
    transport.split(';').filter_map(|part| part.split_once('=')).find(|(k, _)| k.trim() == name)?.1.trim().parse().ok()
}

fn dmap(tag: &str, value: &[u8]) -> Vec<u8> {
    let mut out = tag.as_bytes().to_vec();
    out.extend((value.len() as u32).to_be_bytes());
    out.extend(value);
    out
}

fn bracketed(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    }
}

fn bind(local: IpAddr) -> Result<UdpSocket> {
    let domain = if local.is_ipv4() { Domain::IPV4 } else { Domain::IPV6 };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    let _ = socket.set_send_buffer_size(256 * 1024);
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::new(local, 0).into()).context("cannot open a network port")?;
    Ok(socket.into())
}

fn tokio_socket(socket: &UdpSocket) -> Result<tokio::net::UdpSocket> {
    Ok(tokio::net::UdpSocket::from_std(socket.try_clone()?)?)
}

fn timing_request(now: u64) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[..4].copy_from_slice(&[0x80, 0xD2, 0x00, 0x07]);
    packet[24..].copy_from_slice(&now.to_be_bytes());
    packet
}

async fn answer_timing(socket: tokio::net::UdpSocket, engine: Arc<Engine>, asked: watch::Sender<bool>) {
    let mut buffer = [0u8; 128];
    loop {
        // Windows reports an unreachable peer as a receive error; carry on.
        let Ok((n, from)) = socket.recv_from(&mut buffer).await else {
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        let received = engine.clock.now();
        if n < 32 || buffer[1] & 0x7F != 0x52 {
            continue;
        }
        asked.send_if_modified(|asked| !std::mem::replace(asked, true));
        let mut reply = [0u8; 32];
        reply[..4].copy_from_slice(&[0x80, 0xD3, 0x00, 0x07]);
        reply[8..16].copy_from_slice(&buffer[24..32]);
        reply[16..24].copy_from_slice(&received.to_be_bytes());
        reply[24..32].copy_from_slice(&engine.clock.now().to_be_bytes());
        let _ = socket.send_to(&reply, from).await;
    }
}

async fn answer_control(socket: tokio::net::UdpSocket, engine: Arc<Engine>, sink: Arc<Sink>) {
    let mut buffer = [0u8; 128];
    loop {
        let Ok((n, _)) = socket.recv_from(&mut buffer).await else {
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        if n >= 8 && buffer[1] & 0x7F == 0x55 {
            let first = u16::from_be_bytes([buffer[4], buffer[5]]);
            let count = u16::from_be_bytes([buffer[6], buffer[7]]);
            engine.resend(&sink, first, count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_scale() {
        assert_eq!(volume_db(0.0), -144.0);
        assert_eq!(volume_db(50.0), -15.0);
        assert_eq!(volume_db(150.0), 0.0);
    }

    #[test]
    fn reads_ports() {
        let t = "RTP/AVP/UDP;unicast;mode=record;server_port=6000;control_port=6001;timing_port=6002";
        assert_eq!(transport_port(t, "server_port"), Some(6000));
        assert_eq!(transport_port(t, "missing"), None);
    }
}
