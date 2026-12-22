use super::*;
use std::{ffi::CString, fs, os::unix::ffi::OsStrExt};

pub(super) fn sample(root: &Path) -> Sample {
    let before = cpu();
    let cpu_used_percent = before.and_then(|a| {
        std::thread::sleep(INTERVAL);
        cpu_usage(Some(a), cpu())
    });
    Sample {
        cpu_used_percent,
        volume: volume(root),
        ram: fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| memory(&text)),
        gpu_busy_percent: gpu(Path::new("/sys/class/drm")),
        power: power(),
    }
}

fn volume(root: &Path) -> Option<Volume> {
    let path = CString::new(root.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let unit = info.f_frsize as u64;
    let total_bytes = (info.f_blocks as u64).checked_mul(unit)?;
    let available_bytes = (info.f_bavail as u64).checked_mul(unit)?;
    (total_bytes > 0).then_some(Volume {
        available_bytes,
        total_bytes,
    })
}

fn memory(text: &str) -> Option<Ram> {
    let field = |key| -> Option<u64> {
        let entry = text.lines().find_map(|line| line.strip_prefix(key))?.trim();
        entry
            .strip_suffix("kB")?
            .trim()
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    };
    Ram::new(field("MemTotal:")?, field("MemAvailable:")?)
}

fn cpu() -> Option<Cpu> {
    use std::io::BufRead;
    let file = fs::File::open("/proc/stat").ok()?;
    parse_cpu(&std::io::BufReader::new(file).lines().next()?.ok()?)
}

fn parse_cpu(line: &str) -> Option<Cpu> {
    // user and nice already include guest time.
    let parts = line
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let idle = parts
        .get(3)?
        .checked_add(parts.get(4).copied().unwrap_or(0))?;
    Some(Cpu {
        total: parts.into_iter().try_fold(0u64, u64::checked_add)?,
        idle,
    })
}

fn field(path: &Path, name: &str) -> Option<String> {
    Some(fs::read_to_string(path.join(name)).ok()?.trim().to_owned())
}

fn gpu(drm: &Path) -> Option<f64> {
    let busiest = fs::read_dir(drm)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()?
                .strip_prefix("card")?
                .parse::<u32>()
                .ok()?;
            field(&entry.path(), "device/gpu_busy_percent")?
                .parse::<u8>()
                .ok()
                .filter(|pct| *pct <= 100)
        })
        .max();
    busiest.map(f64::from)
}

#[cfg(not(target_os = "android"))]
fn power() -> Power {
    supplies(Path::new("/sys/class/power_supply"))
}

#[cfg(not(target_os = "android"))]
fn supplies(root: &Path) -> Power {
    let mut power = Power::default();
    let Ok(entries) = fs::read_dir(root) else {
        return power;
    };
    let mut batteries = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if field(&path, "scope").as_deref() == Some("Device") {
            continue;
        }
        match field(&path, "type").as_deref() {
            Some("Battery") if field(&path, "present").as_deref() != Some("0") => {
                batteries += 1;
                power.battery_percent = field(&path, "capacity")
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|pct| *pct <= 100);
                power.battery_status = match field(&path, "status").as_deref() {
                    Some("Charging") => Some("charging"),
                    Some("Discharging") => Some("discharging"),
                    Some("Full") => Some("full"),
                    Some("Not charging") => Some("not charging"),
                    _ => None,
                };
            }
            Some(name) if name == "Mains" || name == "Wireless" || name.starts_with("USB") => {
                match field(&path, "online").as_deref() {
                    Some("1") => power.external_power = Some(true),
                    Some("0") if power.external_power.is_none() => {
                        power.external_power = Some(false)
                    }
                    _ => (),
                }
            }
            _ => (),
        }
    }
    // A single pack's level cannot represent a multi-battery system.
    if batteries > 1 {
        power.battery_percent = None;
        power.battery_status = None;
    }
    power
}

#[cfg(target_os = "android")]
fn power() -> Power {
    use jni::objects::{JObject, JValue};
    crate::android::java(|env, activity| {
        let action = env.new_string("android.intent.action.BATTERY_CHANGED")?;
        let filter = env.new_object("android/content/IntentFilter", "(Ljava/lang/String;)V", &[JValue::Object(&action)])?;
        // A null receiver queries the last sticky broadcast without subscribing.
        let intent = env.call_method(activity, "registerReceiver",
            "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;",
            &[JValue::Object(&JObject::null()), JValue::Object(&filter)])?.l()?;
        if intent.is_null() { return Ok(Power::default()); }
        let key = env.new_string("present")?;
        let present = env.call_method(&intent, "getBooleanExtra", "(Ljava/lang/String;Z)Z",
            &[JValue::Object(&key), JValue::Bool(1)])?.z()?;
        let mut extra = |key: &str| -> jni::errors::Result<i32> {
            let key = env.new_string(key)?;
            env.call_method(&intent, "getIntExtra", "(Ljava/lang/String;I)I",
                &[JValue::Object(&key), JValue::Int(-1)])?.i()
        };
        let (plugged, level, scale) = (extra("plugged")?, extra("level")?, extra("scale")?);
        let battery_status = match extra("status")? {
            _ if !present => Some("not present"),
            2 => Some("charging"),
            3 => Some("discharging"),
            4 => Some("not charging"),
            5 => Some("full"),
            _ => None,
        };
        Ok(Power {
            external_power: (plugged >= 0).then_some(plugged != 0),
            battery_percent: (present && scale > 0 && (0..=scale).contains(&level))
                .then(|| (f64::from(level) * 100. / f64::from(scale)).round() as u8),
            battery_status,
        })
    }).unwrap_or_default()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn linux_usage_rejects_missing_data_and_ignores_guest_ticks() {
        let counters = parse_cpu("cpu  10 0 5 75 5 2 3 0 10 0").unwrap();
        assert_eq!((counters.total, counters.idle), (100, 80));
        assert!(parse_cpu("cpu0  10 0 5 75").is_none());
        assert!(memory("MemTotal: 1000 kB").is_none());
        assert_eq!(
            memory("MemTotal: 1000 kB\nMemAvailable: 200 kB")
                .unwrap()
                .used_percent,
            80.
        );
    }

    #[test]
    fn linux_gpu_and_power_only_use_system_sensors() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        assert_eq!(gpu(root), None);
        assert_eq!(supplies(root).battery_percent, None);
        for (name, value) in [
            ("card0", "12"),
            ("card1", "71"),
            ("card1-HDMI", "83"),
            ("card2", "101"),
        ] {
            let path = root.join(name).join("device");
            fs::create_dir_all(&path)?;
            fs::write(path.join("gpu_busy_percent"), value)?;
        }
        assert_eq!(gpu(root), Some(71.));
        for path in ["BAT", "mouse", "AC"] {
            fs::create_dir(root.join(path))?;
        }
        for (name, text) in [
            ("BAT/type", "Battery"),
            ("BAT/capacity", "40"),
            ("BAT/status", "Charging"),
            ("mouse/type", "Battery"),
            ("mouse/scope", "Device"),
            ("AC/type", "Mains"),
            ("AC/online", "1"),
        ] {
            fs::write(root.join(name), text)?;
        }
        let p = supplies(root);
        assert_eq!(
            (p.battery_status, p.battery_percent, p.external_power),
            (Some("charging"), Some(40), Some(true))
        );
        Ok(())
    }
}
