//! Streams to a simulated receiver that behaves like a UPnP player: it takes
//! a URL over SOAP, fetches it, and records what it hears.

use mcc_core::audio::TEST_TONE;
use mcc_core::stream::{Method, StreamManager, Target, TargetState};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Heard = Arc<Mutex<Vec<Vec<u8>>>>;

/// Fetches `url`, hanging up after `limit` bytes.
async fn play(url: String, heard: Heard, limit: usize) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).await.unwrap();
    stream.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes()).await.unwrap();
    let index = {
        let mut heard = heard.lock().unwrap();
        heard.push(Vec::new());
        heard.len() - 1
    };
    let mut buffer = vec![0u8; 16_384];
    while let Ok(n) = stream.read(&mut buffer).await {
        let mut heard = heard.lock().unwrap();
        heard[index].extend(&buffer[..n]);
        if n == 0 || heard[index].len() > limit {
            break;
        }
    }
}

/// `state` is what it answers when asked whether it plays.
async fn receiver(heard: Heard, first_limit: usize, state: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let url = Arc::new(Mutex::new(String::new()));
    tokio::spawn(async move {
        let mut plays = 0;
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = String::new();
            loop {
                let mut buffer = [0u8; 4096];
                let n = stream.read(&mut buffer).await.unwrap();
                request += &String::from_utf8_lossy(&buffer[..n]);
                if n == 0 || request.contains("</s:Envelope>") || request.starts_with("GET") {
                    break;
                }
            }
            if request.contains("#SetAVTransportURI") {
                let uri = request.split("<CurrentURI>").nth(1).unwrap().split('<').next().unwrap();
                *url.lock().unwrap() = uri.to_string();
            } else if request.contains("#Play") {
                plays += 1;
                let limit = if plays == 1 { first_limit } else { usize::MAX };
                tokio::spawn(play(url.lock().unwrap().clone(), heard.clone(), limit));
            }
            let body = format!("<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/ctl</controlURL></service><CurrentTransportState>{state}</CurrentTransportState>");
            let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            stream.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    base + "/desc.xml"
}

fn target(description: String) -> Target {
    Target {
        id: "r".into(),
        name: "receiver".into(),
        address: "127.0.0.1".parse().unwrap(),
        method: Method::Pull { description },
    }
}

fn manager(states: Arc<Mutex<Vec<TargetState>>>) -> StreamManager {
    let manager = StreamManager::new(
        move |s| states.lock().unwrap().push(s.state),
        |_| {},
        Arc::new(|_| Box::pin(async { Ok(()) })),
    );
    manager.set_source(Some(TEST_TONE.into()));
    manager
}

/// Skips the HTTP header and the silent cushion; returns left-channel samples.
fn tone(bytes: &[u8]) -> (usize, Vec<i16>) {
    let start = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let left: Vec<i16> = bytes[start..].chunks_exact(4).map(|f| i16::from_be_bytes([f[0], f[1]])).collect();
    let onset = left.iter().position(|s| s.unsigned_abs() > 100).unwrap();
    (onset, left[onset..].to_vec())
}

#[tokio::test(flavor = "multi_thread")]
async fn receiver_hears_an_unbroken_tone() {
    let heard = Heard::default();
    let manager = manager(Arc::default());
    manager.connect(target(receiver(heard.clone(), usize::MAX, "PLAYING").await), None, 0);
    tokio::time::sleep(Duration::from_secs(5)).await;
    manager.disconnect("r").await;
    assert!(!manager.any_active());

    let heard = heard.lock().unwrap();
    let (onset, samples) = tone(&heard[0]);
    assert!(onset >= 44_100, "cushion is only {onset} samples");
    assert!(samples.len() > 3 * 44_100, "heard {} samples", samples.len());
    let body = &samples[4410..samples.len() - 4410];
    // 1 kHz at 44.1 kHz can move at most this much per sample; a gap or a
    // byte-order mistake would jump further.
    let jumps: Vec<_> = (1..body.len()).filter(|&i| (body[i] as i32 - body[i - 1] as i32).abs() >= 1250).collect();
    assert!(jumps.is_empty(), "jumps at samples {jumps:?} of {}", body.len());
    let quiet = body.chunks_exact(441).filter(|c| c.iter().all(|s| s.abs() < 4000)).count();
    assert_eq!(quiet, 0, "10 ms blocks without the tone");
    let crossings = body.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    let hz = crossings as f64 * 44_100.0 / body.len() as f64;
    assert!((hz - 1000.0).abs() < 5.0, "tone at {hz:.1} Hz");
}

#[tokio::test(flavor = "multi_thread")]
async fn plays_again_after_the_receiver_hangs_up() {
    let heard = Heard::default();
    let states = Arc::new(Mutex::new(Vec::new()));
    let manager = manager(states.clone());
    manager.connect(target(receiver(heard.clone(), 400_000, "PLAYING").await), None, 0);
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(manager.state("r"), Some(TargetState::Streaming));
    manager.disconnect("r").await;
    use TargetState::*;
    assert_eq!(*states.lock().unwrap(), [Connecting, Starting, Streaming, Reconnecting, Reconnecting, Streaming, Stopped]);
    assert_eq!(heard.lock().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn fetching_the_stream_is_not_yet_playing() {
    let manager = manager(Arc::default());
    manager.connect(target(receiver(Heard::default(), usize::MAX, "TRANSITIONING").await), None, 0);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(manager.state("r"), Some(TargetState::Starting));
    manager.disconnect("r").await;
}
