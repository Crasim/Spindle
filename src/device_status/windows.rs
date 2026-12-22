use super::*;
use std::{collections::HashMap, os::windows::ffi::OsStrExt, ptr};
use windows_sys::Win32::{
    Foundation::FILETIME,
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        Performance::*,
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

pub(super) fn sample(root: &Path) -> Sample {
    let gpu = GpuQuery::start();
    let before = cpu();
    if before.is_some() || gpu.is_some() {
        std::thread::sleep(INTERVAL);
    }
    let cpu_used_percent = cpu_usage(before, cpu());
    Sample {
        cpu_used_percent,
        gpu_busy_percent: gpu.and_then(|query| query.finish()),
        ram: memory(),
        volume: volume(root),
        power: power(),
    }
}

fn volume(root: &Path) -> Option<Volume> {
    let mut path: Vec<u16> = root.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return None;
    }
    // Windows requires a trailing slash for a share root.
    if !path.ends_with(&[b'\\' as u16]) {
        path.push(b'\\' as u16);
    }
    path.push(0);
    let (mut available_bytes, mut total_bytes) = (0, 0);
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available_bytes,
            &mut total_bytes,
            ptr::null_mut(),
        )
    };
    (ok != 0 && total_bytes > 0).then_some(Volume {
        available_bytes,
        total_bytes,
    })
}

fn memory() -> Option<Ram> {
    let mut info: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    info.dwLength = std::mem::size_of_val(&info) as u32;
    if unsafe { GlobalMemoryStatusEx(&mut info) } == 0 {
        return None;
    }
    Ram::new(info.ullTotalPhys, info.ullAvailPhys)
}

fn cpu() -> Option<Cpu> {
    let blank = FILETIME {
        dwHighDateTime: 0,
        dwLowDateTime: 0,
    };
    let (mut idle, mut kernel, mut user) = (blank, blank, blank);
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Kernel time includes idle time.
    Some(Cpu {
        total: ticks(kernel).checked_add(ticks(user))?,
        idle: ticks(idle),
    })
}

fn power() -> Power {
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return Power::default();
    }
    power_fields(
        status.ACLineStatus,
        status.BatteryFlag,
        status.BatteryLifePercent,
    )
}

fn power_fields(ac: u8, flags: u8, level: u8) -> Power {
    let external_power = match ac {
        1 => Some(true),
        0 => Some(false),
        _ => None,
    };
    let absent = flags != 255 && flags & 128 != 0;
    let battery_percent = (!absent && level <= 100).then_some(level);
    let battery_status = match flags {
        _ if absent => Some("not present"),
        255 => None,
        _ if flags & 8 != 0 => Some("charging"),
        _ if external_power == Some(false) => Some("discharging"),
        _ if battery_percent == Some(100) => Some("full"),
        _ if external_power == Some(true) => Some("not charging"),
        _ => None,
    };
    Power {
        external_power,
        battery_percent,
        battery_status,
    }
}

struct GpuQuery {
    handle: isize,
    counter: isize,
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.handle);
        }
    }
}

impl GpuQuery {
    fn start() -> Option<Self> {
        let mut handle = 0;
        if unsafe { PdhOpenQueryW(ptr::null(), 0, &mut handle) } != 0 {
            return None;
        }
        let mut q = Self { handle, counter: 0 };
        let path = windows_sys::core::w!("\\GPU Engine(*)\\Utilization Percentage");
        if unsafe { PdhAddEnglishCounterW(handle, path, 0, &mut q.counter) } != 0
            || unsafe { PdhCollectQueryData(handle) } != 0
        {
            return None;
        }
        Some(q)
    }

    fn finish(&self) -> Option<f64> {
        if unsafe { PdhCollectQueryData(self.handle) } != 0 {
            return None;
        }
        let read = |bytes: &mut u32, count: &mut u32, buf: *mut PDH_FMT_COUNTERVALUE_ITEM_W| unsafe {
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, bytes, count, buf)
        };
        // Instances can change between sizing and collection. Bound allocation and retries.
        for _ in 0..3 {
            let (mut bytes, mut count) = (0, 0);
            if read(&mut bytes, &mut count, ptr::null_mut()) != PDH_MORE_DATA
                || !(1..=16 * 1024 * 1024).contains(&bytes)
            {
                return None;
            }
            let mut storage = vec![0u64; (bytes as usize).div_ceil(8)];
            match read(&mut bytes, &mut count, storage.as_mut_ptr().cast()) {
                PDH_MORE_DATA => continue,
                0 => (),
                _ => return None,
            }
            let len = storage.len() * 8;
            if count as usize > len / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() {
                return None;
            }
            // The array and its UTF-16 instance names share the same aligned PDH buffer.
            let rows: &[PDH_FMT_COUNTERVALUE_ITEM_W] =
                unsafe { std::slice::from_raw_parts(storage.as_ptr().cast(), count as usize) };
            let chars: &[u16] =
                unsafe { std::slice::from_raw_parts(storage.as_ptr().cast(), len / 2) };
            let values = rows.iter().filter_map(|row| {
                if row.FmtValue.CStatus > 1 {
                    return None;
                }
                let offset = (row.szName as usize).checked_sub(storage.as_ptr() as usize)?;
                if offset % 2 != 0 {
                    return None;
                }
                let tail = chars.get(offset / 2..)?;
                let end = tail.iter().take(512).position(|&c| c == 0)?;
                let name = String::from_utf16(&tail[..end]).ok()?;
                // PDH_FMT_DOUBLE selects the active union member.
                Some((name, unsafe { row.FmtValue.Anonymous.doubleValue }))
            });
            return busiest_engine(values);
        }
        None
    }
}

// Add workloads sharing an engine, then report the busiest engine across
// adapters. Concurrent engines are not additive. No process IDs are returned.
fn busiest_engine(values: impl IntoIterator<Item = (String, f64)>) -> Option<f64> {
    let mut engines = HashMap::<String, f64>::new();
    for (name, value) in values {
        if value.is_finite()
            && value >= 0.
            && let Some((_, adapter)) = name.split_once("_luid_")
            && let Some((key, _)) = adapter.split_once("_engtype_")
        {
            *engines.entry(key.to_owned()).or_default() += value;
        }
    }
    engines
        .into_values()
        .reduce(f64::max)
        .map(|v| (v.min(100.) * 10.).round() / 10.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_power_and_absent_battery_are_distinct() {
        let absent = power_fields(1, 128, 100);
        assert_eq!(absent.battery_percent, None);
        assert_eq!(absent.battery_status, Some("not present"));
        let unknown = power_fields(255, 255, 255);
        assert_eq!(
            (unknown.battery_status, unknown.external_power),
            (None, None)
        );
        assert_eq!(power_fields(1, 8, 50).battery_status, Some("charging"));
        assert_eq!(power_fields(0, 1, 80).battery_status, Some("discharging"));
    }

    #[test]
    fn windows_gpu_combines_only_matching_engines() {
        let values = [
            ("pid_1_luid_A_phys_0_eng_3_engtype_3D".into(), 32.),
            ("pid_2_luid_A_phys_0_eng_3_engtype_3D".into(), 27.),
            ("pid_1_luid_B_phys_0_eng_3_engtype_3D".into(), 45.),
            ("pid_2_luid_A_phys_0_eng_1_engtype_Copy".into(), 41.),
        ];
        assert_eq!(busiest_engine(values), Some(59.));
        assert_eq!(busiest_engine([]), None);
    }
}
