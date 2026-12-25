//! Command-line access to the core, for testing without the interface.

use anyhow::{bail, Context, Result};
use mcc_core::audio::{list_sources, AudioBus, Capture, TEST_TONE};
use mcc_core::musiccast::{Hub, HubEvent};
use mcc_core::stream::{Method, StreamManager, Target};
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "mcc-cli devices | sources | level [seconds] | airplay <ip> <port> <seconds> [--tone] [--auth] [--latency=ms] | pull <ip> <description-url> <seconds> [--tone]";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str).context(USAGE);
    match arg(0)? {
        "devices" => devices().await,
        "sources" => {
            for source in list_sources()? {
                println!("{} {}  [{}]", if source.is_default { "*" } else { " " }, source.name, source.id);
            }
            Ok(())
        }
        "level" => {
            let bus = Arc::new(AudioBus::default());
            let _capture = Capture::start(bus.clone(), None, |status| println!("capture: {status:?}"));
            for _ in 0..args.get(1).map_or(Ok(3), |s| s.parse())? {
                tokio::time::sleep(Duration::from_secs(1)).await;
                println!("rate {} buffered {} peak {:.4}", bus.rate(), bus.len(), bus.take_peak());
            }
            Ok(())
        }
        kind @ ("airplay" | "pull") => {
            let method = if kind == "airplay" {
                Method::AirPlay { port: arg(2)?.parse()?, needs_auth_setup: args.iter().any(|a| a == "--auth") }
            } else {
                Method::Pull { description: arg(2)?.into() }
            };
            let manager = StreamManager::new(
                |status| println!("{:?} {}", status.state, status.message.unwrap_or_default()),
                |status| println!("capture: {status:?}"),
                Arc::new(|_| Box::pin(async { Ok(()) })),
            );
            if args.iter().any(|a| a == "--tone") {
                manager.set_source(Some(TEST_TONE.into()));
            }
            if let Some(ms) = args.iter().find_map(|a| a.strip_prefix("--latency=")) {
                manager.set_latency(ms.parse()?);
            }
            let target =
                Target { id: "cli".into(), name: "receiver".into(), address: arg(1)?.parse()?, method };
            manager.connect(target, None, 0);
            tokio::time::sleep(Duration::from_secs(arg(3)?.parse()?)).await;
            manager.disconnect_all().await;
            println!("done, still active: {}", manager.any_active());
            Ok(())
        }
        _ => bail!(USAGE),
    }
}

async fn devices() -> Result<()> {
    let hub = Hub::new(|event| {
        if let HubEvent::ListChanged { id, list } = event {
            println!("{id}: {list} changed");
        }
    })
    .await?;
    let found = hub.clone();
    let runtime = tokio::runtime::Handle::current();
    let search = tokio::spawn(mcc_core::discovery::browse_musiccast(Arc::new(move |address, url| {
        let hub = found.clone();
        runtime.spawn(async move {
            let _ = hub.add(address, Some(url)).await;
        });
    })));
    let _airplay = mcc_core::discovery::browse_airplay(|r| println!("airplay  {r:?}"))?;
    tokio::time::sleep(Duration::from_secs(9)).await;
    search.abort();
    for device in hub.devices() {
        let s = device.state();
        println!("musiccast {} {} {} online={}", s.address, s.model, s.name, s.online);
        for (zone, status) in &s.zones {
            println!("   {zone}: {:?} power={} input={} volume={}", s.zone_names.get(zone), status["power"], status["input"], status["volume"]);
        }
    }
    Ok(())
}
