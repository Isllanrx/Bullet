use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_QWORD, REG_SZ, REG_VALUE_TYPE,
    RRF_RT_ANY, RegGetValueW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::core::{HSTRING, PCWSTR};

use super::{Gpu, MB, ProcessUsage};

const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const CPU_KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
const DISPLAY_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const MAX_DISPLAY_KEYS: u32 = 16;
const FIRST_WINDOWS_11_BUILD: u32 = 22000;

enum RegValue {
    Text(String),
    Number(u64),
}

fn read(subkey: &str, name: &str) -> Option<RegValue> {
    let subkey = HSTRING::from(subkey);
    let name = HSTRING::from(name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let probe = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_ANY,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    if probe.is_err() || size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_ANY,
            Some(&mut kind),
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return None;
    }
    data.truncate(size as usize);
    decode(kind, &data)
}

fn decode(kind: REG_VALUE_TYPE, data: &[u8]) -> Option<RegValue> {
    if kind == REG_SZ || kind == REG_EXPAND_SZ {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        return Some(RegValue::Text(String::from_utf16_lossy(&units)));
    }
    if kind == REG_DWORD || kind == REG_QWORD || kind == REG_BINARY {
        return match data.len() {
            4 => Some(RegValue::Number(u64::from(u32::from_le_bytes(
                data.try_into().ok()?,
            )))),
            8 => Some(RegValue::Number(u64::from_le_bytes(data.try_into().ok()?))),
            _ => None,
        };
    }
    None
}

fn text(subkey: &str, name: &str) -> Option<String> {
    match read(subkey, name)? {
        RegValue::Text(value) => {
            let value = value.trim().to_owned();
            (!value.is_empty()).then_some(value)
        }
        RegValue::Number(_) => None,
    }
}

fn number(subkey: &str, name: &str) -> Option<u64> {
    match read(subkey, name)? {
        RegValue::Number(value) => Some(value),
        RegValue::Text(_) => None,
    }
}

pub(super) fn os_name() -> Option<String> {
    let product = text(CURRENT_VERSION, "ProductName")?;
    let build = text(CURRENT_VERSION, "CurrentBuildNumber").and_then(|b| b.parse::<u32>().ok());
    let product = if build.is_some_and(|b| b >= FIRST_WINDOWS_11_BUILD) {
        product.replacen("Windows 10", "Windows 11", 1)
    } else {
        product
    };
    let mut name = product;
    if let Some(release) = text(CURRENT_VERSION, "DisplayVersion") {
        name.push(' ');
        name.push_str(&release);
    }
    if let Some(build) = build {
        match number(CURRENT_VERSION, "UBR") {
            Some(revision) => name.push_str(&format!(" (build {build}.{revision})")),
            None => name.push_str(&format!(" (build {build})")),
        }
    }
    Some(name)
}

pub(super) fn cpu_name() -> Option<String> {
    text(CPU_KEY, "ProcessorNameString")
}

pub(super) fn gpus() -> Vec<Gpu> {
    (0..MAX_DISPLAY_KEYS)
        .filter_map(|index| {
            let key = format!(r"{DISPLAY_CLASS}\{index:04}");
            let name = text(&key, "DriverDesc")?;
            Some(Gpu {
                name,
                driver: text(&key, "DriverVersion"),
                vram_mb: number(&key, "HardwareInformation.qwMemorySize")
                    .or_else(|| number(&key, "HardwareInformation.MemorySize"))
                    .map(|bytes| bytes / MB),
            })
        })
        .collect()
}

pub(super) fn process_usage() -> ProcessUsage {
    let process = unsafe { GetCurrentProcess() };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap_or(0);
    counters.cb = size;
    let memory = unsafe { GetProcessMemoryInfo(process, &mut counters, size) }.is_ok();
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let times =
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }
            .is_ok();
    ProcessUsage {
        rss_mb: memory.then_some(counters.WorkingSetSize as u64 / MB),
        peak_rss_mb: memory.then_some(counters.PeakWorkingSetSize as u64 / MB),
        cpu_ms: times.then_some((filetime_ticks(kernel) + filetime_ticks(user)) / 10_000),
    }
}

fn filetime_ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}
