use std::path::Path;

use bullet_platform::profile;
use tracing::info;

fn known(value: Option<u64>) -> String {
    value.map_or_else(|| "unknown".to_owned(), |n| n.to_string())
}

pub fn log_host_profile() {
    let host = profile::host_profile();
    info!(
        os = host.os.as_deref().unwrap_or("unknown"),
        cpu = host.cpu.as_deref().unwrap_or("unknown"),
        logical_cpus = host.logical_cpus,
        avx2 = host.avx2,
        ram_total_mb = %known(host.ram_total_mb),
        ram_avail_mb = %known(host.ram_avail_mb),
        gpus = %profile::gpu_summary(&host.gpus),
        "Host profile"
    );
}

pub fn log_storage_profile(game_dir: Option<&Path>, data_dir: &Path) {
    let game = game_dir.map(profile::volume_usage);
    let data = profile::volume_usage(data_dir);
    let temp = profile::volume_usage(&std::env::temp_dir());
    info!(
        game_disk = game.map_or("unknown", |v| v.kind.as_str()),
        game_free_mb = %known(game.and_then(|v| v.free_mb)),
        data_disk = data.kind.as_str(),
        data_free_mb = %known(data.free_mb),
        temp_disk = temp.kind.as_str(),
        temp_free_mb = %known(temp.free_mb),
        "Storage profile"
    );
}

pub fn log_resource_sample(at: &'static str) {
    let usage = profile::process_usage();
    info!(
        at,
        rss_mb = %known(usage.rss_mb),
        peak_rss_mb = %known(usage.peak_rss_mb),
        cpu_ms = %known(usage.cpu_ms),
        ram_avail_mb = %known(profile::available_ram_mb()),
        "Resource sample"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_values_are_spelled_out_instead_of_zero() {
        assert_eq!(known(None), "unknown");
        assert_eq!(known(Some(0)), "0");
        assert_eq!(known(Some(2048)), "2048");
    }
}
