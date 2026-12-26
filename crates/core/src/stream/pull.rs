use super::engine::Engine;
use super::session::Command;
use super::Target;
use anyhow::{bail, Context, Result};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast::error::RecvError, mpsc, watch};
use tokio::task::JoinHandle;

const SERVICE: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const CONTENT_TYPE: &str = "audio/L16;rate=44100;channels=2";
/// Silence handed over up front. It sits in the receiver's buffer and is what
/// rides out Wi-Fi hiccups; it is also the extra delay of this method.
const CUSHION: Duration = Duration::from_millis(1500);
/// A receiver may fetch the stream twice (probe, then play), so a closed
/// connection only counts as a drop when no new one follows.
const REFETCH_GRACE: Duration = Duration::from_secs(4);

/// A receiver playing a live HTTP stream served by this computer.
pub struct PullSession {
    http: reqwest::Client,
    control_url: String,
    listeners: watch::Receiver<usize>,
    server: JoinHandle<()>,
}

impl PullSession {
    pub async fn open(target: &Target, description: &str, engine: Arc<Engine>) -> Result<Self> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(8)).no_proxy().build()?;
        let text = http.get(description).send().await?.error_for_status()?.text().await?;
        let control_url = control_url(&text, description).context("this receiver cannot play network streams")?;

        let local = local_address(target.address).await?;
        let listener = TcpListener::bind(SocketAddr::new(local, 0)).await.context("cannot open a network port")?;
        let mut token = [0u8; 8];
        let _ = getrandom::fill(&mut token);
        let path = format!("/{:016x}.pcm", u64::from_be_bytes(token));
        let url = format!("http://{}{path}", listener.local_addr()?);
        let (count, listeners) = watch::channel(0usize);
        let server = tokio::spawn(serve(listener, path, target.address, engine, Arc::new(count)));
        let mut session = Self { http, control_url, listeners, server };

        let metadata = didl(&url);
        session
            .soap("SetAVTransportURI", &[("CurrentURI", &url), ("CurrentURIMetaData", &metadata)])
            .await?;
        session.soap("Play", &[("Speed", "1")]).await?;
        tokio::time::timeout(Duration::from_secs(12), session.listeners.wait_for(|n| *n > 0))
            .await
            .context("the receiver did not fetch the stream. A firewall on this computer may be blocking it")??;
        Ok(session)
    }

    /// Resolves once the receiver itself says that it is playing.
    pub fn playing(&self) -> impl Future<Output = ()> + Send + 'static {
        let (http, url) = (self.http.clone(), self.control_url.clone());
        async move {
            loop {
                if let Ok(reply) = soap(&http, &url, "GetTransportInfo", &[]).await {
                    if tag(&reply, "CurrentTransportState") == Some("PLAYING") {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }

    /// Returns Ok when we were asked to stop.
    pub async fn run(&mut self, commands: &mut mpsc::UnboundedReceiver<Command>) -> Result<()> {
        let abandoned = abandoned(self.listeners.clone());
        tokio::pin!(abandoned);
        loop {
            tokio::select! {
                // Volume and delay do not exist here; the receiver has its own.
                command = commands.recv() => if command.is_none() { return Ok(()) },
                () = &mut abandoned => bail!("the receiver stopped fetching the stream"),
            }
        }
    }

    pub async fn close(self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.soap("Stop", &[])).await;
    }

    async fn soap(&self, action: &str, arguments: &[(&str, &str)]) -> Result<String> {
        soap(&self.http, &self.control_url, action, arguments).await
    }
}

async fn soap(http: &reqwest::Client, control_url: &str, action: &str, arguments: &[(&str, &str)]) -> Result<String> {
    let arguments: String =
        arguments.iter().map(|(name, value)| format!("<{name}>{}</{name}>", escape(value))).collect();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{SERVICE}\">\
         <InstanceID>0</InstanceID>{arguments}</u:{action}></s:Body></s:Envelope>"
    );
    let reply = http
        .post(control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{SERVICE}#{action}\""))
        .body(body)
        .send()
        .await
        .with_context(|| format!("the receiver did not answer {action}"))?;
    let ok = reply.status().is_success();
    let text = reply.text().await.unwrap_or_default();
    if !ok {
        bail!("the receiver refused {action}: {}", tag(&text, "errorDescription").unwrap_or("unknown reason"));
    }
    Ok(text)
}

impl Drop for PullSession {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Resolves once the receiver has hung up and not come back.
async fn abandoned(mut listeners: watch::Receiver<usize>) {
    loop {
        if listeners.wait_for(|n| *n == 0).await.is_err() {
            return;
        }
        match tokio::time::timeout(REFETCH_GRACE, listeners.wait_for(|n| *n > 0)).await {
            Ok(Ok(_)) => {}
            _ => return,
        }
    }
}

async fn local_address(remote: IpAddr) -> Result<IpAddr> {
    // "Connecting" UDP sends nothing; it asks the system which address it
    // would use to reach the receiver.
    let any = if remote.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let socket = tokio::net::UdpSocket::bind(any).await?;
    socket.connect(SocketAddr::new(remote, 9)).await?;
    Ok(socket.local_addr()?.ip())
}

struct Counted(Arc<watch::Sender<usize>>);
impl Counted {
    fn new(count: &Arc<watch::Sender<usize>>) -> Self {
        count.send_modify(|n| *n += 1);
        Self(count.clone())
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

async fn serve(
    listener: TcpListener,
    path: String,
    allowed: IpAddr,
    engine: Arc<Engine>,
    count: Arc<watch::Sender<usize>>,
) {
    // Owned here so that stopping the server also hangs up on the receiver.
    let mut clients = tokio::task::JoinSet::new();
    loop {
        let Ok((stream, from)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        while clients.try_join_next().is_some() {}
        // This is live sound from the user's computer: only the chosen
        // receiver may listen.
        if from.ip() != allowed {
            log::warn!("refused a stream request from {from}");
            continue;
        }
        let (path, engine, count) = (path.clone(), engine.clone(), count.clone());
        clients.spawn(async move {
            if let Err(error) = feed(stream, &path, &engine, &count).await {
                log::debug!("stream client: {error:#}");
            }
        });
    }
}

async fn feed(mut stream: TcpStream, path: &str, engine: &Engine, count: &Arc<watch::Sender<usize>>) -> Result<()> {
    let mut request = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            if request.len() > 16_384 || stream.read_buf(&mut request).await? == 0 {
                bail!("bad request");
            }
        }
        Ok(())
    })
    .await??;
    let line = String::from_utf8_lossy(&request);
    let mut words = line.split_whitespace();
    let (method, asked) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    if asked != path || !matches!(method, "GET" | "HEAD") {
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {CONTENT_TYPE}\r\nAccept-Ranges: none\r\nCache-Control: no-store\r\n\
         transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: DLNA.ORG_PN=LPCM;DLNA.ORG_OP=00;DLNA.ORG_CI=1\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await?;
    if method == "HEAD" {
        return Ok(());
    }
    stream.set_nodelay(true)?;
    let mut pcm = engine.subscribe_pcm();
    let _counted = Counted::new(count);
    let cushion = CUSHION.as_millis() as usize * crate::audio::OUTPUT_RATE as usize / 1000 * 4;
    stream.write_all(&vec![0u8; cushion]).await?;
    loop {
        match pcm.recv().await {
            // A receiver that vanished without closing must not hang us.
            Ok(block) => tokio::time::timeout(Duration::from_secs(8), stream.write_all(&block)).await??,
            Err(RecvError::Lagged(missed)) => log::info!("receiver fell behind, skipped {missed} blocks"),
            Err(RecvError::Closed) => return Ok(()),
        }
    }
}

fn didl(url: &str) -> String {
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"0\" parentID=\"-1\" restricted=\"1\">\
         <dc:title>Computer audio</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class>\
         <res protocolInfo=\"http-get:*:{CONTENT_TYPE}:DLNA.ORG_PN=LPCM;DLNA.ORG_OP=00;DLNA.ORG_CI=1\">{}</res>\
         </item></DIDL-Lite>",
        escape(url)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    Some(xml[start..end].trim())
}

fn control_url(description: &str, base: &str) -> Option<String> {
    let service = description.split("<service>").find(|part| part.contains(SERVICE))?;
    let path = tag(service, "controlURL")?;
    if path.starts_with("http://") {
        return Some(path.to_string());
    }
    let host = base.strip_prefix("http://")?.split('/').next()?;
    Some(format!("http://{host}/{}", path.trim_start_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_transport_service() {
        let xml = format!(
            "<service><serviceType>x:RenderingControl:1</serviceType><controlURL>/rc</controlURL></service>\
             <service><serviceType>{SERVICE}</serviceType><controlURL>/AVTransport/ctrl</controlURL></service>"
        );
        let url = control_url(&xml, "http://10.0.0.2:49154/MediaRenderer/desc.xml");
        assert_eq!(url.as_deref(), Some("http://10.0.0.2:49154/AVTransport/ctrl"));
        assert_eq!(control_url("<service></service>", "http://a/"), None);
    }
}
