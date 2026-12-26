use super::engine::Engine;
use super::pull::PullSession;
use super::session::{Command, Refused, Session};
use super::{frames_from_ms, DEFAULT_LATENCY_MS, LATENCY_RANGE_MS, RECEIVER_EXTRA_MS};
use crate::audio::{AudioBus, Capture, LocalOutput, LocalPlan, Touch, TouchSink};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// How sound reaches a receiver.
#[derive(Clone, Debug)]
pub enum Method {
    AirPlay { port: u16, needs_auth_setup: bool },
    /// `description` is the receiver's UPnP description URL.
    Pull { description: String },
}

#[derive(Clone, Debug)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub address: IpAddr,
    pub method: Method,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetState {
    Connecting,
    /// Connected, but the receiver has not shown that it is playing yet.
    Starting,
    Streaming,
    Reconnecting,
    Stopped,
}

#[derive(Clone, Debug, Serialize)]
pub struct TargetStatus {
    pub id: String,
    pub name: String,
    pub state: TargetState,
    pub message: Option<String>,
}

/// Asked after a connection drops: is it right to reconnect? `Err` carries the
/// reason to give up, for example because someone chose another input.
pub type DropPolicy =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

/// A receiver that needs longer than this to start probably never will.
const START_LIMIT: Duration = Duration::from_secs(10);
const NOT_STARTING: &str = "Connected, but the receiver has not started playing. \
     A firewall or VPN on this computer may be blocking it.";

type StatusSink = Arc<dyn Fn(TargetStatus) + Send + Sync>;
type CaptureSink = Arc<dyn Fn(Result<String, String>) + Send + Sync>;

struct Active {
    generation: u64,
    commands: mpsc::UnboundedSender<Command>,
    task: JoinHandle<()>,
    state: TargetState,
    delay_ms: i32,
}

struct Pipeline {
    engine: Arc<Engine>,
    _capture: Capture,
    local: Option<LocalOutput>,
}

#[derive(Default)]
struct Settings {
    source: Option<String>,
    latency_ms: u32,
    local: LocalPlan,
}

struct Inner {
    bus: Arc<AudioBus>,
    active: Mutex<HashMap<String, Active>>,
    pipeline: Mutex<Option<Pipeline>>,
    settings: Mutex<Settings>,
    generation: Mutex<u64>,
    on_status: StatusSink,
    on_capture: CaptureSink,
    policy: DropPolicy,
    on_touch: Mutex<Option<TouchSink>>,
}

#[derive(Clone)]
pub struct StreamManager(Arc<Inner>);

impl StreamManager {
    pub fn new(
        on_status: impl Fn(TargetStatus) + Send + Sync + 'static,
        on_capture: impl Fn(Result<String, String>) + Send + Sync + 'static,
        policy: DropPolicy,
    ) -> Self {
        Self(Arc::new(Inner {
            bus: Arc::default(),
            active: Mutex::default(),
            pipeline: Mutex::default(),
            settings: Mutex::new(Settings { latency_ms: DEFAULT_LATENCY_MS, ..Default::default() }),
            generation: Mutex::new(0),
            on_status: Arc::new(on_status),
            on_capture: Arc::new(on_capture),
            policy,
            on_touch: Mutex::default(),
        }))
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.0.active.lock().contains_key(id)
    }

    pub fn any_active(&self) -> bool {
        !self.0.active.lock().is_empty()
    }

    pub fn state(&self, id: &str) -> Option<TargetState> {
        self.0.active.lock().get(id).map(|a| a.state)
    }

    /// Loudest captured sample since the last call, 0 to 1.
    pub fn level(&self) -> f32 {
        self.0.bus.take_peak()
    }

    /// Start streaming and keep the connection up until `disconnect`.
    /// Must be called from within a tokio runtime.
    pub fn connect(&self, target: Target, volume: Option<f32>, delay_ms: i32) {
        let mut active = self.0.active.lock();
        if active.contains_key(&target.id) {
            return;
        }
        let generation = {
            let mut g = self.0.generation.lock();
            *g += 1;
            *g
        };
        let engine = self.0.engine();
        let (commands, receiver) = mpsc::unbounded_channel();
        let id = target.id.clone();
        let task = tokio::spawn(supervise(Arc::downgrade(&self.0), engine, target, generation, volume, receiver));
        active.insert(id, Active { generation, commands, task, state: TargetState::Connecting, delay_ms });
    }

    pub async fn disconnect(&self, id: &str) {
        let Some(active) = self.0.active.lock().remove(id) else { return };
        // Closing the channel asks the session to say goodbye properly.
        drop(active.commands);
        let mut task = active.task;
        if tokio::time::timeout(Duration::from_secs(3), &mut task).await.is_err() {
            task.abort();
        }
        self.0.stop_pipeline_if_idle();
    }

    pub async fn disconnect_all(&self) {
        let ids: Vec<String> = self.0.active.lock().keys().cloned().collect();
        for id in ids {
            self.disconnect(&id).await;
        }
    }

    pub fn set_volume(&self, id: &str, percent: f32) {
        if let Some(active) = self.0.active.lock().get(id) {
            let _ = active.commands.send(Command::Volume(percent));
        }
    }

    /// Shift one room against the others, to line up sound by ear.
    pub fn set_delay(&self, id: &str, delay_ms: i32) {
        let latency = self.0.settings.lock().latency_ms;
        if let Some(active) = self.0.active.lock().get_mut(id) {
            active.delay_ms = delay_ms;
            let _ = active.commands.send(Command::Latency(total_latency(latency, delay_ms)));
        }
    }

    pub fn set_latency(&self, latency_ms: u32) {
        let latency_ms = latency_ms.clamp(*LATENCY_RANGE_MS.start(), *LATENCY_RANGE_MS.end());
        self.0.settings.lock().latency_ms = latency_ms;
        for active in self.0.active.lock().values() {
            let _ = active.commands.send(Command::Latency(total_latency(latency_ms, active.delay_ms)));
        }
    }

    /// Choose what to record. `None` follows the default sound output.
    pub fn set_source(&self, source: Option<String>) {
        let mut settings = self.0.settings.lock();
        if settings.source == source {
            return;
        }
        settings.source = source.clone();
        drop(settings);
        if let Some(pipeline) = self.0.pipeline.lock().as_mut() {
            pipeline._capture = self.0.capture(source);
        }
    }

    /// Who hears about it when someone uses this computer's volume while its
    /// speakers are kept quiet.
    pub fn on_touch(&self, touched: impl Fn(Touch) + Send + Sync + 'static) {
        *self.0.on_touch.lock() = Some(Arc::new(touched));
    }

    /// What this computer's own speakers do while something is streaming.
    pub fn set_local(&self, plan: LocalPlan) {
        // Headphones were plugged in, or another output was chosen.
        let moved = self.0.pipeline.lock().as_ref().and_then(|p| p.local.as_ref()).is_some_and(|l| l.moved());
        {
            let mut settings = self.0.settings.lock();
            if settings.local == plan && !moved {
                return;
            }
            settings.local = plan;
        }
        if let Some(pipeline) = self.0.pipeline.lock().as_mut() {
            if moved {
                // Put the old speakers back before touching the new ones.
                pipeline.local = None;
            }
            match &mut pipeline.local {
                Some(output) => output.change(plan).unwrap_or_else(|e| log::warn!("speakers: {e:#}")),
                None => pipeline.local = self.0.start_local(plan),
            }
        }
    }
}

/// What to ask a receiver for, so that it plays `latency_ms` after us.
fn total_latency(latency_ms: u32, delay_ms: i32) -> u32 {
    frames_from_ms((latency_ms as i32 + delay_ms - RECEIVER_EXTRA_MS).clamp(30, 2350) as u32)
}

impl Inner {
    fn engine(&self) -> Arc<Engine> {
        let mut pipeline = self.pipeline.lock();
        if let Some(pipeline) = pipeline.as_ref() {
            return pipeline.engine.clone();
        }
        let (source, local) = {
            let settings = self.settings.lock();
            (settings.source.clone(), settings.local)
        };
        let engine = Arc::new(Engine::start(self.bus.clone()));
        *pipeline = Some(Pipeline {
            engine: engine.clone(),
            _capture: self.capture(source),
            local: self.start_local(local),
        });
        engine
    }

    fn start_local(&self, plan: LocalPlan) -> Option<LocalOutput> {
        let touched = self.on_touch.lock().clone().unwrap_or_else(|| Arc::new(|_| {}));
        LocalOutput::start(plan, touched).unwrap_or_else(|e| {
            log::warn!("speakers: {e:#}");
            None
        })
    }

    fn capture(&self, source: Option<String>) -> Capture {
        let on_capture = self.on_capture.clone();
        Capture::start(self.bus.clone(), source, move |status| on_capture(status))
    }

    fn stop_pipeline_if_idle(&self) {
        let active = self.active.lock();
        if active.is_empty() {
            let pipeline = self.pipeline.lock().take();
            drop(active);
            drop(pipeline);
        }
    }

    fn report(&self, target: &Target, generation: u64, state: TargetState, message: Option<String>) {
        if let Some(active) = self.active.lock().get_mut(&target.id) {
            if active.generation == generation {
                active.state = state;
            }
        }
        let method = match target.method {
            Method::AirPlay { .. } => "airplay",
            Method::Pull { .. } => "pull",
        };
        log::info!("{} ({method}): {state:?} {}", target.name, message.as_deref().unwrap_or_default());
        (self.on_status)(TargetStatus { id: target.id.clone(), name: target.name.clone(), state, message });
    }

    fn latency_for(&self, id: &str) -> u32 {
        let latency = self.settings.lock().latency_ms;
        let delay = self.active.lock().get(id).map_or(0, |a| a.delay_ms);
        total_latency(latency, delay)
    }
}

enum Link {
    AirPlay(Box<Session>),
    Pull(PullSession),
}

impl Link {
    async fn open(target: &Target, engine: Arc<Engine>, latency: u32, volume: Option<f32>) -> anyhow::Result<Self> {
        Ok(match &target.method {
            Method::AirPlay { port, needs_auth_setup } => Self::AirPlay(Box::new(
                Session::open(target, *port, *needs_auth_setup, engine, latency, volume).await?,
            )),
            Method::Pull { description } => Self::Pull(PullSession::open(target, description, engine).await?),
        })
    }

    /// Resolves once the receiver has shown that it is really playing.
    fn proof(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        match self {
            Self::AirPlay(session) => Box::pin(session.following()),
            Self::Pull(session) => Box::pin(session.playing()),
        }
    }

    async fn run(
        &mut self,
        commands: &mut mpsc::UnboundedReceiver<Command>,
        volume: &mut Option<f32>,
    ) -> anyhow::Result<()> {
        match self {
            Self::AirPlay(session) => session.run(commands, volume).await,
            Self::Pull(session) => session.run(commands).await,
        }
    }

    async fn close(self) {
        match self {
            Self::AirPlay(session) => session.close().await,
            Self::Pull(session) => session.close().await,
        }
    }
}

async fn supervise(
    inner: Weak<Inner>,
    engine: Arc<Engine>,
    target: Target,
    generation: u64,
    mut volume: Option<f32>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let mut ever_connected = false;
    let mut ever_played = false;
    let mut failures = 0u32;
    let mut last_message = None;
    let reason = loop {
        let Some(manager) = inner.upgrade() else { return };
        let state = if ever_played { TargetState::Reconnecting } else { TargetState::Connecting };
        manager.report(&target, generation, state, last_message.take());
        let latency = manager.latency_for(&target.id);
        drop(manager);

        let opened = tokio::select! {
            result = Link::open(&target, engine.clone(), latency, volume) => Some(result),
            _ = cancelled(&mut commands, &mut volume) => None,
        };
        let error = match opened {
            None => break None,
            Some(Ok(mut session)) => {
                ever_connected = true;
                let started = Instant::now();
                let report = |state, message: Option<&str>| {
                    if let Some(manager) = inner.upgrade() {
                        manager.report(&target, generation, state, message.map(String::from));
                    }
                };
                let waiting = if ever_played { TargetState::Reconnecting } else { TargetState::Starting };
                report(waiting, None);
                let mut proof = session.proof();
                let result = {
                    let run = session.run(&mut commands, &mut volume);
                    let late = tokio::time::sleep(START_LIMIT);
                    tokio::pin!(run, late);
                    let (mut playing, mut warned) = (false, false);
                    loop {
                        tokio::select! {
                            result = &mut run => break result,
                            () = &mut proof, if !playing => {
                                (playing, ever_played) = (true, true);
                                report(TargetState::Streaming, None);
                            }
                            () = &mut late, if !playing && !warned => {
                                warned = true;
                                report(waiting, Some(NOT_STARTING));
                            }
                        }
                    }
                };
                match result {
                    Ok(()) => {
                        session.close().await;
                        break None;
                    }
                    Err(error) => {
                        if started.elapsed() > Duration::from_secs(30) {
                            failures = 0;
                        }
                        error
                    }
                }
            }
            Some(Err(error)) => error,
        };

        log::warn!("{}: {error:#}", target.name);
        failures += 1;
        if error.is::<Refused>() || (!ever_connected && failures >= 3) || failures >= 40 {
            break Some(format!("{error:#}"));
        }
        if ever_connected {
            let Some(manager) = inner.upgrade() else { return };
            let verdict = (manager.policy)(target.id.clone());
            drop(manager);
            if let Err(reason) = verdict.await {
                break Some(reason);
            }
        }
        last_message = Some(format!("{error:#}"));
        let wait = Duration::from_millis(500 << failures.min(5)).min(Duration::from_secs(10));
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = cancelled(&mut commands, &mut volume) => break None,
        }
    };

    let Some(manager) = inner.upgrade() else { return };
    {
        let mut active = manager.active.lock();
        if active.get(&target.id).is_some_and(|a| a.generation == generation) {
            active.remove(&target.id);
        }
    }
    manager.report(&target, generation, TargetState::Stopped, reason);
    // Joining the capture and clock threads must not block the runtime, and
    // `engine` has to go first so that this is the last reference.
    drop(engine);
    let _ = tokio::task::spawn_blocking(move || manager.stop_pipeline_if_idle()).await;
}

/// Resolves when the user disconnects; remembers volume changes meanwhile.
async fn cancelled(commands: &mut mpsc::UnboundedReceiver<Command>, volume: &mut Option<f32>) {
    while let Some(command) = commands.recv().await {
        if let Command::Volume(v) = command {
            *volume = Some(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_leaves_room_for_the_receivers_own_delay() {
        assert_eq!(total_latency(400, 0), frames_from_ms(150));
        assert_eq!(total_latency(400, 100), frames_from_ms(250));
        assert_eq!(total_latency(300, -300), frames_from_ms(30));
    }
}
