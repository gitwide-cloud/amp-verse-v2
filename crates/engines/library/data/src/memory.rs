#[cfg(windows)]
pub fn available_memory() -> Result<u64, String> {
    // SDK MEMORYSTATUSEX layout. Keeping this one C binding local avoids enabling
    // the entire SystemInformation projection for the decoder/process host.
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_physical: u64,
        available_physical: u64,
        total_page_file: u64,
        available_page_file: u64,
        total_virtual: u64,
        available_virtual: u64,
        available_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus {
        length: std::mem::size_of::<MemoryStatus>() as u32,
        load: 0,
        total_physical: 0,
        available_physical: 0,
        total_page_file: 0,
        available_page_file: 0,
        total_virtual: 0,
        available_virtual: 0,
        available_extended_virtual: 0,
    };
    // SAFETY: structure matches the SDK layout, has its required length and is writable.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(status.available_physical)
}

#[cfg(target_os = "linux")]
pub fn available_memory() -> Result<u64, String> {
    let memory = std::fs::read_to_string("/proc/meminfo").map_err(|e| e.to_string())?;
    let mut available = memory
        .lines()
        .find_map(|line| {
            line.strip_prefix("MemAvailable:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .and_then(|n| n.checked_mul(1024))
        .ok_or("Available memory could not be measured")?;
    // Respect every cgroup-v2 ancestor with a finite memory limit.
    let membership = std::fs::read_to_string("/proc/self/cgroup").map_err(|e| e.to_string())?;
    let unified = membership.lines().find_map(|line| line.strip_prefix("0::"));
    if unified.is_none()
        && membership.lines().any(|line| {
            line.split(':')
                .nth(1)
                .is_some_and(|controllers| controllers.split(',').any(|name| name == "memory"))
        })
    {
        return Err(
            "Beat analysis in cgroup-v1 memory containers is not qualified; use a cgroup-v2 host"
                .into(),
        );
    }
    if let Some(relative) = unified {
        if !relative.starts_with('/') || relative.split('/').any(|p| p == "..") {
            return Err("Cgroup memory path is invalid".into());
        }
        let root = std::path::Path::new("/sys/fs/cgroup");
        let mut path = root.join(relative.trim_start_matches('/'));
        loop {
            let limit = path.join("memory.max");
            if limit.try_exists().map_err(|e| e.to_string())? {
                let value = std::fs::read_to_string(limit).map_err(|e| e.to_string())?;
                if value.trim() != "max" {
                    let max = value.trim().parse::<u64>().map_err(|e| e.to_string())?;
                    let used = std::fs::read_to_string(path.join("memory.current"))
                        .map_err(|e| e.to_string())?
                        .trim()
                        .parse::<u64>()
                        .map_err(|e| e.to_string())?;
                    available = available.min(max.saturating_sub(used));
                }
            }
            if path == root {
                break;
            }
            if !path.pop() {
                return Err("Cgroup memory root is invalid".into());
            }
        }
    }
    Ok(available)
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn available_memory() -> Result<u64, String> {
    Err("Beat analysis resource admission is unsupported on this platform".into())
}

/// Resident bytes of this process only (no model children or filesystem cache).
#[cfg(target_os = "linux")]
pub fn resident_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

#[cfg(windows)]
pub fn resident_bytes() -> Option<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        peak: usize,
        current: usize,
        quotas_and_pagefile: [usize; 6],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut Counters,
            size: u32,
        ) -> i32;
    }
    let size = std::mem::size_of::<Counters>() as u32;
    let mut data = Counters {
        size,
        ..Default::default()
    };
    // SAFETY: SDK PROCESS_MEMORY_COUNTERS layout, writable buffer of the specified
    // size and a borrowed pseudo-handle valid for this process.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut data, size) };
    (ok != 0).then_some(data.current as u64)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn resident_bytes() -> Option<u64> {
    None
}

#[cfg(all(test, any(windows, target_os = "linux")))]
#[test]
fn running_process_has_resident_pages() {
    assert!(resident_bytes().is_some_and(|n| n > 0));
}
