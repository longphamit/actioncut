//! Discovery of nearby camera candidates. Finding a device does not pair or connect it.

use anyhow::Result;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub name: String,
    pub signal_dbm: Option<i16>,
}

fn camera_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("dji") || name.contains("osmo")
}

/// Scan locally for BLE advertisements, without connecting or changing Wi-Fi.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn discover() -> Result<Vec<Candidate>> {
    use anyhow::{Context, bail};
    use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter};
    use std::time::Duration;

    tokio::runtime::Builder::new_current_thread().enable_time().build()?.block_on(async {
        let manager = btleplug::platform::Manager::new().await.context("Cannot access Bluetooth")?;
        let adapters = manager.adapters().await.context("Cannot list Bluetooth adapters")?;
        if adapters.is_empty() { bail!("No Bluetooth adapter found"); }
        let mut results = Vec::new();
        let mut errors = Vec::new();
        let mut scanned = false;
        for adapter in adapters {
            if let Err(e) = adapter.start_scan(ScanFilter::default()).await {
                errors.push(e.to_string());
                continue;
            }
            tokio::time::sleep(Duration::from_secs(8)).await;
            let peripherals = adapter.peripherals().await;
            let _ = adapter.stop_scan().await;
            match peripherals {
                Ok(peripherals) => { scanned = true; for device in peripherals {
                    if let Ok(Some(p)) = device.properties().await {
                        if let Some(name) = p.local_name.filter(|n| camera_name(n)) {
                            results.push(Candidate { name, signal_dbm: p.rssi });
                        }
                    }
                } },
                Err(e) => errors.push(e.to_string()),
            }
        }
        if !scanned { bail!("Bluetooth scan failed: {}", errors.join("; ")); }
        results.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(results)
    })
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn discover() -> Result<Vec<Candidate>> {
    anyhow::bail!("Bluetooth discovery is only available on Windows and macOS")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_candidate_names_without_claiming_a_model() {
        assert!(camera_name("DJI Action 4"));
        assert!(camera_name("Osmo Action"));
        assert!(!camera_name("Headphones"));
    }
}
