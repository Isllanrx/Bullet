#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos as host;
#[cfg(windows)]
use windows as host;

use std::path::Path;

use crate::os::storage::disk::{DiskKind, disk_kind};
use crate::os::storage::fs::get_disk_free_space;
use crate::os::system::memory::system_memory;

const MB: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    pub driver: Option<String>,
    pub vram_mb: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct HostProfile {
    pub os: Option<String>,
    pub cpu: Option<String>,
    pub logical_cpus: usize,
    pub avx2: bool,
    pub ram_total_mb: Option<u64>,
    pub ram_avail_mb: Option<u64>,
    pub gpus: Vec<Gpu>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeUsage {
    pub kind: DiskKind,
    pub free_mb: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessUsage {
    pub rss_mb: Option<u64>,
    pub peak_rss_mb: Option<u64>,
    pub cpu_ms: Option<u64>,
}

#[must_use]
pub fn host_profile() -> HostProfile {
    let memory = system_memory();
    HostProfile {
        os: host::os_name(),
        cpu: host::cpu_name(),
        logical_cpus: std::thread::available_parallelism().map_or(0, usize::from),
        avx2: has_avx2(),
        ram_total_mb: memory.map(|m| m.total_bytes / MB),
        ram_avail_mb: memory.map(|m| m.avail_bytes / MB),
        gpus: host::gpus(),
    }
}

#[must_use]
pub fn volume_usage(path: &Path) -> VolumeUsage {
    VolumeUsage {
        kind: disk_kind(path),
        free_mb: get_disk_free_space(path).ok().map(|bytes| bytes / MB),
    }
}

#[must_use]
pub fn process_usage() -> ProcessUsage {
    host::process_usage()
}

#[must_use]
pub fn available_ram_mb() -> Option<u64> {
    system_memory().map(|m| m.avail_bytes / MB)
}

#[must_use]
pub fn gpu_summary(gpus: &[Gpu]) -> String {
    if gpus.is_empty() {
        return "unknown".to_owned();
    }
    gpus.iter()
        .map(|gpu| {
            let mut entry = gpu.name.trim().to_owned();
            if let Some(vram) = gpu.vram_mb {
                entry.push_str(&format!(" {vram}MB"));
            }
            if let Some(driver) = &gpu.driver {
                entry.push_str(&format!(" driver {driver}"));
            }
            entry
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpus_are_summarised_on_one_line_with_what_is_known() {
        let gpus = [
            Gpu {
                name: " NVIDIA GeForce RTX 3060 ".to_owned(),
                driver: Some("32.0.15.6094".to_owned()),
                vram_mb: Some(12288),
            },
            Gpu {
                name: "Intel(R) UHD Graphics 630".to_owned(),
                driver: None,
                vram_mb: None,
            },
        ];
        assert_eq!(
            gpu_summary(&gpus),
            "NVIDIA GeForce RTX 3060 12288MB driver 32.0.15.6094; Intel(R) UHD Graphics 630"
        );
        assert_eq!(gpu_summary(&[]), "unknown");
    }

    #[test]
    fn the_host_profile_names_the_system_it_runs_on() {
        let profile = host_profile();
        assert!(profile.logical_cpus > 0);
        assert!(profile.os.as_deref().is_some_and(|os| !os.is_empty()));
        assert!(profile.cpu.as_deref().is_some_and(|cpu| !cpu.is_empty()));
        assert!(profile.ram_total_mb.is_some_and(|mb| mb > 0) || cfg!(not(windows)));
    }

    #[test]
    fn this_process_reports_its_cpu_time_and_memory() {
        let usage = process_usage();
        assert!(usage.cpu_ms.is_some());
        assert!(usage.peak_rss_mb.is_some_and(|mb| mb > 0));
    }

    #[test]
    fn the_temp_volume_has_free_space() {
        let usage = volume_usage(&std::env::temp_dir());
        assert!(usage.free_mb.is_some_and(|mb| mb > 0));
    }
}
