//! Connects to a simulated AirPlay receiver, with and without a firewall that
//! keeps its questions away from this computer.

use mcc_core::audio::TEST_TONE;
use mcc_core::stream::{Method, StreamManager, Target, TargetState, TargetStatus};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};

/// Accepts everything. Asks for the sender's clock after a second, as a
/// receiver that is waking up would, unless `blocked`.
async fn receiver(blocked: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let udp_port = udp.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (mut data, mut buffer) = (Vec::new(), [0u8; 4096]);
        loop {
            while let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&data[..end]).to_string();
                let field = |name: &str| {
                    let line = head.lines().find(|l| l.to_lowercase().starts_with(name))?;
                    Some(line[name.len()..].trim().to_string())
                };
                let length = field("content-length:").map_or(0, |n| n.parse().unwrap());
                while data.len() < end + 4 + length {
                    let n = stream.read(&mut buffer).await.unwrap();
                    data.extend(&buffer[..n]);
                }
                data.drain(..end + 4 + length);
                if let Some(asked) = head.split("timing_port=").nth(1) {
                    let to: u16 = asked.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
                    let udp = udp.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        let mut question = [0u8; 32];
                        question[..4].copy_from_slice(&[0x80, 0xD2, 0x00, 0x07]);
                        if !blocked {
                            udp.send_to(&question, ("127.0.0.1", to)).await.unwrap();
                        }
                    });
                }
                let reply = format!(
                    "RTSP/1.0 200 OK\r\nCSeq: {}\r\nSession: 1\r\nTransport: RTP/AVP/UDP;unicast;mode=record;\
                     server_port={udp_port};control_port={udp_port};timing_port={udp_port}\r\nContent-Length: 0\r\n\r\n",
                    field("cseq:").unwrap()
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            match stream.read(&mut buffer).await {
                Ok(n) if n > 0 => data.extend(&buffer[..n]),
                _ => return,
            }
        }
    });
    port
}

async fn connect(blocked: bool) -> (StreamManager, Arc<Mutex<Vec<TargetStatus>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let manager = StreamManager::new(
        move |s| sink.lock().unwrap().push(s),
        |_| {},
        Arc::new(|_| Box::pin(async { Ok(()) })),
    );
    manager.set_source(Some(TEST_TONE.into()));
    let port = receiver(blocked).await;
    let target = Target {
        id: "r".into(),
        name: "receiver".into(),
        address: "127.0.0.1".parse().unwrap(),
        method: Method::AirPlay { port, needs_auth_setup: false },
    };
    manager.connect(target, None, 0);
    (manager, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn plays_once_the_receiver_follows_our_clock() {
    let (manager, seen) = connect(false).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(manager.state("r"), Some(TargetState::Starting), "it has not asked yet");
    tokio::time::sleep(Duration::from_millis(1400)).await;
    assert_eq!(manager.state("r"), Some(TargetState::Streaming));
    manager.disconnect("r").await;
    use TargetState::*;
    let states: Vec<_> = seen.lock().unwrap().iter().map(|s| s.state).collect();
    assert_eq!(states, [Connecting, Starting, Streaming, Stopped]);
}

#[tokio::test(flavor = "multi_thread")]
async fn never_claims_to_play_behind_a_firewall() {
    let (manager, seen) = connect(true).await;
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(manager.state("r"), Some(TargetState::Starting));
    let last = seen.lock().unwrap().last().unwrap().message.clone();
    assert!(last.unwrap().contains("firewall"));
    manager.disconnect("r").await;
}
