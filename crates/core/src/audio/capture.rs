use super::bus::AudioBus;
use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone, Debug, Serialize)]
pub struct AudioSource {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// A source that plays a 1 kHz tone instead of recording, for testing.
pub const TEST_TONE: &str = "test-tone";

/// Records the computer's own output for as long as it lives.
///
/// A supervisor thread owns the stream. It rebuilds the stream when the
/// default output changes, the device disappears, or the driver reports an
/// error, so plugging in headphones never ends the session.
pub struct Capture {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    pub fn start(
        bus: Arc<AudioBus>,
        source_id: Option<String>,
        on_status: impl Fn(Result<String, String>) + Send + 'static,
    ) -> Self {
        super::stay_awake_in_background();
        let (stop, stopped) = channel();
        let thread = std::thread::Builder::new()
            .name("audio-capture".into())
            .spawn(move || {
                if source_id.as_deref() == Some(TEST_TONE) {
                    on_status(Ok("Test tone".into()));
                    return play_tone(&bus, &stopped);
                }
                let mut last_error = String::new();
                loop {
                    let failed = Arc::new(AtomicBool::new(false));
                    let gaps = Arc::new(AtomicU32::new(0));
                    match open(&bus, source_id.as_deref(), failed.clone(), gaps.clone()) {
                        Ok((stream, id, name)) => {
                            last_error.clear();
                            log::info!("recording from {name} at {} Hz", bus.rate());
                            on_status(Ok(name));
                            let mut ticks = 0u32;
                            loop {
                                match stopped.recv_timeout(Duration::from_millis(250)) {
                                    Err(RecvTimeoutError::Timeout) => {}
                                    _ => return,
                                }
                                ticks += 1;
                                if failed.load(Ordering::Relaxed) {
                                    break;
                                }
                                if ticks % 40 == 0 {
                                    let gaps = gaps.swap(0, Ordering::Relaxed);
                                    if gaps > 0 {
                                        log::info!("gaps in recording in the last 10 s: {gaps}");
                                    }
                                }
                                // Follow the default output, checked every 2 s.
                                if source_id.is_none() && ticks % 8 == 0 {
                                    if let Some(now) = default_source_id() {
                                        if now != id {
                                            log::info!("default output changed, reopening capture");
                                            break;
                                        }
                                    }
                                }
                            }
                            drop(stream);
                        }
                        Err(error) => {
                            let text = format!("{error:#}");
                            if text != last_error {
                                log::warn!("audio capture: {text}");
                                on_status(Err(text.clone()));
                                last_error = text;
                            }
                        }
                    }
                    match stopped.recv_timeout(Duration::from_millis(700)) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                }
            })
            .expect("spawn capture thread");
        Self { stop, thread: Some(thread) }
    }
}

fn play_tone(bus: &AudioBus, stopped: &std::sync::mpsc::Receiver<()>) {
    super::prioritise_current_thread();
    bus.reset(48_000);
    let start = std::time::Instant::now();
    let mut n = 0u64;
    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_millis(5)) {
        let due = start.elapsed().as_micros() as u64 * 48 / 1000;
        bus.push((n..due).map(|i| [(i as f64 * std::f64::consts::TAU / 48.0).sin() as f32 * 0.25; 2]));
        n = due;
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// On Windows and macOS, recording from an *output* device yields what it is
// playing. PulseAudio and PipeWire publish a ".monitor" input instead.
#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;

    pub fn sources(host: &cpal::Host) -> Result<Vec<cpal::Device>> {
        Ok(host.output_devices()?.collect())
    }
    pub fn default(host: &cpal::Host) -> Option<cpal::Device> {
        host.default_output_device()
    }
    pub fn config(device: &cpal::Device) -> Result<cpal::SupportedStreamConfig> {
        Ok(device.default_output_config()?)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;

    fn is_monitor(device: &cpal::Device) -> bool {
        device_id(device).is_some_and(|id| id.ends_with(".monitor"))
    }
    pub fn sources(host: &cpal::Host) -> Result<Vec<cpal::Device>> {
        Ok(host.input_devices()?.filter(is_monitor).collect())
    }
    pub fn default(host: &cpal::Host) -> Option<cpal::Device> {
        let output = host.default_output_device().and_then(|d| device_id(&d));
        let mut monitors = sources(host).ok()?;
        let index = output
            .and_then(|id| monitors.iter().position(|m| device_id(m) == Some(format!("{id}.monitor"))))
            .unwrap_or(0);
        (index < monitors.len()).then(|| monitors.swap_remove(index))
    }
    pub fn config(device: &cpal::Device) -> Result<cpal::SupportedStreamConfig> {
        Ok(device.default_input_config()?)
    }
}

fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

fn device_name(device: &cpal::Device) -> String {
    device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Unknown output".into())
}

fn default_source_id() -> Option<String> {
    platform::default(&cpal::default_host()).as_ref().and_then(device_id)
}

pub fn list_sources() -> Result<Vec<AudioSource>> {
    let host = cpal::default_host();
    let default = platform::default(&host).as_ref().and_then(device_id);
    Ok(platform::sources(&host)?
        .iter()
        .filter_map(|device| {
            let id = device_id(device)?;
            Some(AudioSource { is_default: Some(&id) == default.as_ref(), name: device_name(device), id })
        })
        .collect())
}

fn open(
    bus: &Arc<AudioBus>,
    source_id: Option<&str>,
    failed: Arc<AtomicBool>,
    gaps: Arc<AtomicU32>,
) -> Result<(cpal::Stream, String, String)> {
    let host = cpal::default_host();
    let device = match source_id {
        Some(wanted) => platform::sources(&host)?
            .into_iter()
            .find(|d| device_id(d).as_deref() == Some(wanted))
            .context("the chosen sound output is not connected")?,
        None => platform::default(&host).context("this computer has no sound output")?,
    };
    let id = device_id(&device).unwrap_or_default();
    let name = device_name(&device);
    let supported = platform::config(&device).with_context(|| format!("cannot read the format of {name}"))?;
    let format = supported.sample_format();
    let mut config = supported.config();
    if cfg!(windows) {
        // Room for a fifth of a second, so a late reader loses nothing. Sound
        // still arrives every 10 ms, so this adds no delay.
        config.buffer_size = cpal::BufferSize::Fixed(config.sample_rate / 5);
    }
    bus.reset(config.sample_rate);

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, bus, failed, gaps),
        SampleFormat::I16 => build::<i16>(&device, config, bus, failed, gaps),
        SampleFormat::I32 => build::<i32>(&device, config, bus, failed, gaps),
        SampleFormat::U8 => build::<u8>(&device, config, bus, failed, gaps),
        SampleFormat::U16 => build::<u16>(&device, config, bus, failed, gaps),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, bus, failed, gaps),
        other => Err(anyhow!("{name} uses an unsupported sample format ({other})")),
    }
    .with_context(|| format!("cannot record from {name}"))?;
    stream.play()?;
    Ok((stream, id, name))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    bus: &Arc<AudioBus>,
    failed: Arc<AtomicBool>,
    gaps: Arc<AtomicU32>,
) -> Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let bus = bus.clone();
    let channels = config.channels as usize;
    let mut prioritised = false;
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _| {
            // This runs on a thread of the audio library, which leaves it at
            // normal priority on Windows.
            if !std::mem::replace(&mut prioritised, true) {
                super::prioritise_current_thread();
            }
            bus.push(data.chunks_exact(channels).map(|frame| downmix(frame)));
        },
        move |error| {
            // Glitches are survivable; anything else means reopening.
            if matches!(error.kind(), cpal::ErrorKind::Xrun) {
                gaps.fetch_add(1, Ordering::Relaxed);
            } else {
                log::warn!("audio capture stream: {error}");
                failed.store(true, Ordering::Relaxed);
            }
        },
        Some(Duration::from_secs(5)),
    )?)
}

/// Stereo passes through. Surround folds centre and rear channels into the
/// front pair, so film dialogue is not lost.
fn downmix<T: SizedSample>(frame: &[T]) -> [f32; 2]
where
    f32: FromSample<T>,
{
    let s = |i: usize| f32::from_sample(frame[i]);
    match frame.len() {
        1 => [s(0); 2],
        6 | 8 => {
            let centre = s(2) * 0.707;
            let (mut left, mut right) = (s(0) + centre + s(4) * 0.707, s(1) + centre + s(5) * 0.707);
            if frame.len() == 8 {
                left += s(6) * 0.707;
                right += s(7) * 0.707;
            }
            [left * 0.5, right * 0.5]
        }
        _ => [s(0), s(1)],
    }
}
