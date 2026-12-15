//! Sample just the verified local dev server. No user-supplied process IDs.
use rahti_build::dev_server;
use serde_json::{Value, json};
use std::{io, path::Path};

pub(super) fn sample(status: &Value) -> Result<Value, String> {
    let info = dev_server::read_info(Path::new("."))
        .filter(|info| {
            status["boot"] == info.boot && status["pid"] == info.pid && status["url"] == info.url
        })
        .ok_or("Development server changed during profiling. Repeat the run.")?;
    let pid = u32::try_from(info.pid)
        .ok()
        .filter(|p| *p != 0)
        .ok_or("Missing server PID")?;
    let bytes = resident(pid).map_err(|e| format!("Cannot measure server resident memory: {e}"))?;
    let live = dev_server::live_status(&info)
        .ok_or("Lost the original server boot during profiling. Repeat the run.")?;
    Ok(json!({"residentBytes":bytes,"allocations":live["allocations"]}))
}

#[cfg(windows)]
fn resident(pid: u32) -> io::Result<u64> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    // SAFETY: OpenProcess supplies the owned query handle. The output pointer
    // covers exactly cb bytes. Close the handle on both success and failure.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: size,
            ..Default::default()
        };
        let result = if K32GetProcessMemoryInfo(handle, &mut counters, size) == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(counters.WorkingSetSize as u64)
        };
        CloseHandle(handle);
        result
    }
}

#[cfg(not(windows))]
fn resident(pid: u32) -> io::Result<u64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()?;
    if output.status.success()
        && let Ok(kib) = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u64>()
        && let Some(bytes) = kib.checked_mul(1024)
    {
        return Ok(bytes);
    }
    Err(io::Error::other("ps could not read process RSS"))
}

#[test]
fn reads_only_the_requested_process_working_set() {
    assert!(resident(std::process::id()).unwrap() > 0);
    assert!(sample(&Value::Null).is_err());
}

/// The same allocation must be visible at the last two checkpoints,
/// and absent from the baseline. Two samples alone cannot establish this.
pub(super) fn survivors(samples: &[Value]) -> Value {
    if samples.len() < 3 || samples.iter().any(|s| !s["allocations"]["live"].is_array()) {
        return Value::Null;
    }
    let live = |n: usize| samples[n]["allocations"]["live"].as_array().unwrap();
    let mut kept = Vec::new();
    for candidate in live(samples.len() - 1) {
        let has = |n| live(n).iter().any(|v| v["id"] == candidate["id"]);
        if !has(0) && has(samples.len() - 2) {
            kept.push(candidate);
        }
    }
    json!(kept)
}

#[test]
fn survivors_exclude_the_baseline_and_last_cycle_only() {
    let sample = |ids: &[u64]| json!({"allocations":{"live":ids.iter().map(|id|json!({"id":id})).collect::<Vec<_>>()}});
    assert_eq!(
        survivors(&[sample(&[1]), sample(&[1, 2]), sample(&[1, 2, 3])]),
        json!([{"id":2}])
    );
    assert!(survivors(&[sample(&[]), sample(&[2])]).is_null());
}
