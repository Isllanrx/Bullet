#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemMemory {
    pub total_bytes: u64,
    pub avail_bytes: u64,
}

impl SystemMemory {
    #[must_use]
    pub fn total_gb(self) -> f64 {
        self.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }

    #[must_use]
    pub fn avail_gb(self) -> f64 {
        self.avail_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }
}

#[cfg(windows)]
#[must_use]
pub fn system_memory() -> Option<SystemMemory> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>()).ok()?,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    ok.inspect_err(|e| tracing::debug!(error = %e, "System memory status unavailable"))
        .ok()
        .map(|()| SystemMemory {
            total_bytes: status.ullTotalPhys,
            avail_bytes: status.ullAvailPhys,
        })
}

#[cfg(not(windows))]
#[must_use]
pub fn system_memory() -> Option<SystemMemory> {
    None
}

#[cfg(windows)]
pub fn lower_current_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    if let Err(e) = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) } {
        tracing::debug!(error = %e, "Thread priority not lowered; the work runs at normal priority");
    }
}

#[cfg(not(windows))]
pub fn lower_current_thread_priority() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_memory_reports_positive_ram_on_windows() {
        #[cfg(windows)]
        {
            let mem = system_memory().expect("GlobalMemoryStatusEx succeeds");
            assert!(mem.total_bytes > 0);
            assert!(mem.avail_bytes <= mem.total_bytes);
            assert!(mem.total_gb() > 0.5);
        }
    }
}
