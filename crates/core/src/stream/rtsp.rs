use anyhow::{bail, Context, Result};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

pub struct Response {
    pub status: u16,
    headers: Vec<(String, String)>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub struct RtspClient {
    stream: TcpStream,
    buffer: Vec<u8>,
    sequence: u32,
    client_id: String,
    pub session: Option<String>,
}

impl RtspClient {
    pub async fn connect(addr: SocketAddr) -> Result<Self> {
        let stream = timeout(Duration::from_secs(5), TcpStream::connect(addr))
            .await
            .context("the receiver did not answer")?
            .context("cannot reach the receiver")?;
        stream.set_nodelay(true)?;
        let mut id = [0u8; 8];
        let _ = getrandom::fill(&mut id);
        let client_id = id.iter().map(|b| format!("{b:02X}")).collect();
        Ok(Self { stream, buffer: Vec::new(), sequence: 0, client_id, session: None })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.stream.local_addr()?)
    }

    pub async fn request(
        &mut self,
        method: &str,
        uri: &str,
        headers: &[(&str, String)],
        body: &[u8],
    ) -> Result<Response> {
        self.sequence += 1;
        let mut head = format!(
            "{method} {uri} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: MusicCastController/{}\r\nClient-Instance: {id}\r\nDACP-ID: {id}\r\n",
            self.sequence,
            env!("CARGO_PKG_VERSION"),
            id = self.client_id,
        );
        if let Some(session) = &self.session {
            head += &format!("Session: {session}\r\n");
        }
        for (name, value) in headers {
            head += &format!("{name}: {value}\r\n");
        }
        if !body.is_empty() {
            head += &format!("Content-Length: {}\r\n", body.len());
        }
        head += "\r\n";
        let mut message = head.into_bytes();
        message.extend(body);

        timeout(REQUEST_TIMEOUT, async {
            self.stream.write_all(&message).await?;
            self.read_response().await
        })
        .await
        .with_context(|| format!("the receiver did not answer {method}"))?
        .with_context(|| format!("connection lost during {method}"))
    }

    async fn read_response(&mut self) -> Result<Response> {
        loop {
            if let Some((response, used)) = parse(&self.buffer)? {
                self.buffer.drain(..used);
                return Ok(response);
            }
            self.fill().await?;
        }
    }

    async fn fill(&mut self) -> Result<()> {
        if self.buffer.len() > 1 << 20 {
            bail!("the receiver sent an oversized reply");
        }
        if self.stream.read_buf(&mut self.buffer).await? == 0 {
            bail!("the receiver closed the connection");
        }
        Ok(())
    }

    /// Resolves only when the receiver hangs up. Safe to cancel.
    pub async fn closed(&mut self) -> anyhow::Error {
        loop {
            if let Err(error) = self.fill().await {
                return error;
            }
        }
    }
}

fn parse(buffer: &[u8]) -> Result<Option<(Response, usize)>> {
    let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") else { return Ok(None) };
    let text = String::from_utf8_lossy(&buffer[..end]);
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .context("the receiver sent a malformed reply")?;
    let headers: Vec<_> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let response = Response { status, headers };
    let length: usize = response.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let total = end + 4 + length;
    Ok((buffer.len() >= total).then_some((response, total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_whole_message() {
        let message = b"RTSP/1.0 200 OK\r\nCSeq: 1\r\nContent-Length: 4\r\n\r\nabcdRTSP";
        for cut in 0..message.len() - 4 {
            assert!(parse(&message[..cut]).unwrap().is_none());
        }
        let (response, used) = parse(message).unwrap().unwrap();
        assert_eq!((response.status, used), (200, message.len() - 4));
        assert_eq!(response.header("cseq"), Some("1"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"nonsense\r\n\r\n").is_err());
    }
}
