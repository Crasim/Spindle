//! One read-only sample of the Spindle host. Only these aggregate fields leave
//! the sampler. Paths, hardware IDs, performance counter names and OS errors
//! never go into the conversation.
use serde::Serialize;
use std::{path::Path, time::Duration};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

const INTERVAL: Duration = Duration::from_millis(450);

#[derive(Default, Serialize)]
struct Power {
    external_power: Option<bool>,
    battery_percent: Option<u8>,
    battery_status: Option<&'static str>,
}

#[derive(Serialize)]
struct Volume {
    available_bytes: u64,
    total_bytes: u64,
}

#[derive(Serialize)]
struct Ram {
    available_bytes: u64,
    total_bytes: u64,
    used_percent: f64,
}

impl Ram {
    fn new(total: u64, available: u64) -> Option<Self> {
        (total > 0 && available <= total).then(|| Self {
            available_bytes: available,
            total_bytes: total,
            used_percent: percent(total - available, total),
        })
    }
}

fn percent(value: u64, total: u64) -> f64 {
    (value as f64 * 1000. / total as f64).round() / 10.
}

#[derive(Clone, Copy)]
struct Cpu {
    total: u64,
    idle: u64,
}

fn cpu_usage(before: Option<Cpu>, after: Option<Cpu>) -> Option<f64> {
    let (a, b) = (before?, after?);
    let elapsed = b.total.checked_sub(a.total)?;
    let idle = b.idle.checked_sub(a.idle)?;
    (elapsed > 0 && idle <= elapsed).then(|| percent(elapsed - idle, elapsed))
}

#[derive(Default, Serialize)]
struct Sample {
    volume: Option<Volume>,
    ram: Option<Ram>,
    cpu_used_percent: Option<f64>,
    gpu_busy_percent: Option<f64>,
    power: Power,
}

/// Only a coarse local scheduling hint. Never copy counters into the model context.
pub(crate) fn media_pressure() -> bool {
    let root = std::env::temp_dir();
    #[cfg(windows)]
    let data = windows::sample(&root);
    #[cfg(unix)]
    let data = unix::sample(&root);
    #[cfg(not(any(unix, windows)))]
    let data = Sample::default();
    data.gpu_busy_percent.is_some_and(|v| v >= 50.0)
        || data.cpu_used_percent.is_some_and(|v| v >= 75.0)
        || data.ram.is_some_and(|v| v.used_percent >= 85.0)
}

pub(crate) fn snapshot(root: &Path, project: bool) -> String {
    #[cfg(windows)]
    let data = windows::sample(root);
    #[cfg(unix)]
    let data = unix::sample(root);
    #[cfg(not(any(unix, windows)))]
    let data = Sample::default();
    serde_json::json!({
        "scope": "Spindle execution device",
        "volume_for": if project { "project folder" } else { "chat working folder" },
        "snapshot": data,
        "unavailable": "null means unavailable, not zero"
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_deltas_and_memory_do_not_invent_samples() {
        let a = Some(Cpu {
            total: 500,
            idle: 50,
        });
        let b = Some(Cpu {
            total: 600,
            idle: 70,
        });
        assert_eq!(cpu_usage(a, b), Some(80.));
        assert_eq!(cpu_usage(b, a), None);
        assert_eq!(cpu_usage(b, b), None);
        assert_eq!(cpu_usage(None, a), None);
        assert!(Ram::new(0, 0).is_none());
        assert!(Ram::new(100, 200).is_none());
        assert_eq!(Ram::new(1000, 250).unwrap().used_percent, 75.);
    }

    #[test]
    fn device_status_snapshot_on_this_host_is_bounded() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let result = snapshot(root.path(), true);
        println!("{result}");
        assert!(result.len() < 1024);
        assert!(!result.contains(root.path().file_name().unwrap().to_str().unwrap()));
        let report: serde_json::Value = serde_json::from_str(&result)?;
        let sample = &report["snapshot"];
        assert_eq!(report["volume_for"], "project folder");
        for name in ["volume", "ram"] {
            let total = sample[name]["total_bytes"].as_u64().unwrap();
            assert!(total > 0 && sample[name]["available_bytes"].as_u64().unwrap() <= total);
        }
        for name in ["cpu_used_percent", "gpu_busy_percent"] {
            if let Some(value) = sample[name].as_f64() {
                assert!((0.0..=100.).contains(&value));
            }
        }
        Ok(())
    }
}
