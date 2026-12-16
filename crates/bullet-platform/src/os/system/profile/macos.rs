use std::ffi::CString;

use super::{Gpu, MB, ProcessUsage};

fn sysctl_text(name: &str) -> Option<String> {
    let name = CString::new(name).ok()?;
    let mut size = 0usize;
    let probe = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    let read = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    buffer.truncate(size);
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    let value = String::from_utf8_lossy(&buffer[..end]).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

pub(super) fn os_name() -> Option<String> {
    let version = sysctl_text("kern.osproductversion")?;
    Some(match sysctl_text("kern.osversion") {
        Some(build) => format!("macOS {version} (build {build})"),
        None => format!("macOS {version}"),
    })
}

pub(super) fn cpu_name() -> Option<String> {
    sysctl_text("machdep.cpu.brand_string")
}

pub(super) fn gpus() -> Vec<Gpu> {
    Vec::new()
}

pub(super) fn process_usage() -> ProcessUsage {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return ProcessUsage::default();
    }
    let usage = unsafe { usage.assume_init() };
    let millis = |time: libc::timeval| {
        u64::try_from(time.tv_sec).unwrap_or(0) * 1000
            + u64::try_from(time.tv_usec).unwrap_or(0) / 1000
    };
    ProcessUsage {
        rss_mb: None,
        peak_rss_mb: u64::try_from(usage.ru_maxrss).ok().map(|bytes| bytes / MB),
        cpu_ms: Some(millis(usage.ru_utime) + millis(usage.ru_stime)),
    }
}
