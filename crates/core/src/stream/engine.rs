use super::alac;
use super::clock::NtpClock;
use super::FRAMES_PER_PACKET;
use crate::audio::{AudioBus, DriftResampler, OUTPUT_RATE};
use parking_lot::Mutex;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const HISTORY: usize = 1024;
const SYNC_EVERY: u64 = OUTPUT_RATE as u64 / FRAMES_PER_PACKET as u64;

/// One receiver's end of the stream.
pub struct Sink {
    pub audio: UdpSocket,
    pub audio_addr: SocketAddr,
    pub control: UdpSocket,
    pub control_addr: SocketAddr,
    pub latency_frames: AtomicU32,
    pub resent: AtomicU64,
    started: AtomicBool,
}

impl Sink {
    pub fn new(
        audio: UdpSocket,
        audio_addr: SocketAddr,
        control: UdpSocket,
        control_addr: SocketAddr,
        latency_frames: u32,
    ) -> Self {
        Self {
            audio,
            audio_addr,
            control,
            control_addr,
            latency_frames: AtomicU32::new(latency_frames),
            resent: AtomicU64::new(0),
            started: AtomicBool::new(false),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Head {
    pub sequence: u16,
    pub timestamp: u32,
}

struct Shared {
    sinks: Mutex<Vec<Arc<Sink>>>,
    head: Mutex<Head>,
    history: Mutex<Vec<(u16, Vec<u8>)>>,
    pcm: broadcast::Sender<Arc<[u8]>>,
    stop: AtomicBool,
}

/// The clock that turns captured audio into a steady packet stream.
pub struct Engine {
    pub clock: NtpClock,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(bus: Arc<AudioBus>) -> Self {
        let mut seed = [0u8; 6];
        let _ = getrandom::fill(&mut seed);
        let shared = Arc::new(Shared {
            sinks: Mutex::default(),
            head: Mutex::new(Head {
                sequence: u16::from_be_bytes([seed[0], seed[1]]),
                timestamp: u32::from_be_bytes([seed[2], seed[3], seed[4], seed[5]]),
            }),
            history: Mutex::new(vec![(0, Vec::new()); HISTORY]),
            pcm: broadcast::channel(512).0,
            stop: AtomicBool::new(false),
        });
        let clock = NtpClock::default();
        let worker = shared.clone();
        let thread = std::thread::Builder::new()
            .name("airplay-clock".into())
            .spawn(move || run(&worker, clock, &bus))
            .expect("spawn stream thread");
        Self { clock, shared, thread: Some(thread) }
    }

    /// Position of the next packet.
    pub fn head(&self) -> Head {
        *self.shared.head.lock()
    }

    /// The live stream as big-endian 16-bit stereo, for receivers that pull.
    pub fn subscribe_pcm(&self) -> broadcast::Receiver<Arc<[u8]>> {
        self.shared.pcm.subscribe()
    }

    pub fn add(&self, sink: Arc<Sink>) {
        self.shared.sinks.lock().push(sink);
    }

    pub fn remove(&self, sink: &Arc<Sink>) {
        self.shared.sinks.lock().retain(|s| !Arc::ptr_eq(s, sink));
    }

    /// Send lost packets again.
    pub fn resend(&self, sink: &Sink, first: u16, count: u16) {
        let history = self.shared.history.lock();
        for offset in 0..count.min(HISTORY as u16) {
            let sequence = first.wrapping_add(offset);
            let (stored, packet) = &history[sequence as usize % HISTORY];
            if *stored != sequence || packet.is_empty() {
                continue;
            }
            let mut reply = Vec::with_capacity(packet.len() + 4);
            reply.extend([0x80, 0xD6, 0x00, 0x01]);
            reply.extend(packet);
            let _ = sink.control.send_to(&reply, sink.control_addr);
            sink.resent.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn block_time(blocks: u64) -> Duration {
    Duration::from_nanos((blocks as u128 * FRAMES_PER_PACKET as u128 * 1_000_000_000 / OUTPUT_RATE as u128) as u64)
}

fn run(shared: &Shared, clock: NtpClock, bus: &AudioBus) {
    crate::audio::prioritise_current_thread();
    let start = Instant::now();
    let mut resampler = DriftResampler::new(bus.rate());
    let mut frames = [[0f32; 2]; FRAMES_PER_PACKET];
    let mut block = 0u64;
    while !shared.stop.load(Ordering::Relaxed) {
        let mut due = start + block_time(block);
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(250) {
            // The computer slept or stalled. Jump the timeline forward rather
            // than flooding receivers with stale audio.
            let missed = (now - due).as_nanos() as u64 / block_time(1).as_nanos() as u64;
            log::info!("stream stalled, skipping {missed} packets");
            block += missed;
            due = start + block_time(block);
            let mut head = shared.head.lock();
            head.timestamp = head.timestamp.wrapping_add((missed * FRAMES_PER_PACKET as u64) as u32);
        }

        resampler.fill(bus, &mut frames);
        if shared.pcm.receiver_count() > 0 {
            let _ = shared.pcm.send(alac::pcm_be(&frames).into());
        }
        let head = *shared.head.lock();
        let packet = audio_packet(head, &alac::encode(&frames));

        for sink in shared.sinks.lock().iter() {
            let first = !sink.started.swap(true, Ordering::Relaxed);
            if first || block % SYNC_EVERY == 0 {
                let latency = sink.latency_frames.load(Ordering::Relaxed);
                let sync = sync_packet(first, head.timestamp, latency, clock.at(due));
                let _ = sink.control.send_to(&sync, sink.control_addr);
            }
            // A failed send is one lost packet; the connection supervisor
            // decides whether the receiver is really gone.
            let _ = if first {
                let mut marked = packet.clone();
                marked[1] |= 0x80;
                sink.audio.send_to(&marked, sink.audio_addr)
            } else {
                sink.audio.send_to(&packet, sink.audio_addr)
            };
        }

        shared.history.lock()[head.sequence as usize % HISTORY] = (head.sequence, packet);
        *shared.head.lock() = Head {
            sequence: head.sequence.wrapping_add(1),
            timestamp: head.timestamp.wrapping_add(FRAMES_PER_PACKET as u32),
        };
        block += 1;
    }
}

fn audio_packet(head: Head, payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(12 + payload.len());
    packet.extend([0x80, 0x60]);
    packet.extend(head.sequence.to_be_bytes());
    packet.extend(head.timestamp.to_be_bytes());
    packet.extend(*b"MCCA");
    packet.extend(payload);
    packet
}

/// Tells a receiver which sample should be audible at which moment.
fn sync_packet(first: bool, timestamp: u32, latency: u32, ntp: u64) -> [u8; 20] {
    let mut packet = [0u8; 20];
    packet[0] = if first { 0x90 } else { 0x80 };
    packet[1] = 0xD4;
    packet[3] = 0x07;
    packet[4..8].copy_from_slice(&timestamp.wrapping_sub(latency).to_be_bytes());
    packet[8..16].copy_from_slice(&ntp.to_be_bytes());
    packet[16..20].copy_from_slice(&timestamp.to_be_bytes());
    packet
}
