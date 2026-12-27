//! Environment capture for reproducing a development run.
use crate::{SIGNAL, git_metadata, process, reproduction::redact};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ffi::OsStr, fs, path::Path, process::Command, time::Duration};

#[derive(Serialize)]
pub(crate) struct Environment {
    schema: &'static str,
    signal: &'static str,
    cpu_model: Option<String>,
    cores: Option<usize>,
    ram_bytes: Option<u64>,
    os: String,
    rustc: Option<String>,
    rhumbly_git_sha: Option<String>,
    dirty: Option<bool>,
    tool_versions: BTreeMap<&'static str, Option<String>>,
    cache_state: BTreeMap<&'static str, &'static str>,
    rhumbly_build_profile: &'static str,
    cwd: String,
    system_tools: BTreeMap<&'static str, &'static str>,
    date: String,
}

impl Environment {
    pub(crate) fn capture(
        root: &Path,
        path: &OsStr,
        tool_versions: BTreeMap<&'static str, Option<String>>,
        cwd: String,
        home: Option<&Path>,
        corpus: bool,
    ) -> Self {
        let date = system_command(DATE, &["-u", "+%Y-%m-%dT%H:%M:%SZ"])
            .filter(|date| {
                date.len() == 20
                    && date
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || b"-:TZ".contains(&byte))
            })
            .unwrap_or_else(|| "unavailable".into());
        let (rhumbly_git_sha, dirty) = git_metadata::read(root, path);
        let (cpu_model, ram_bytes) = hardware();
        let cache_state = tool_versions
            .keys()
            .map(|&tool| {
                (
                    tool,
                    match tool {
                        "rhumbly" if corpus => "persistent index per pinned repository",
                        "rhumbly" => "cold index per fixture",
                        _ => "no index; filesystem cache uncontrolled",
                    },
                )
            })
            .collect();
        Self {
            schema: "rhumbly.eval.env.v1",
            signal: SIGNAL,
            cpu_model: cpu_model.map(|value| redact(value, home)),
            cores: std::thread::available_parallelism().ok().map(usize::from),
            ram_bytes,
            os: system_command(UNAME, &["-srm"]).unwrap_or_else(|| "unavailable".into()),
            rustc: process::executable(path, "rustc")
                .and_then(|path| probe(Command::new(path).args(["--version", "--verbose"])))
                .map(|value| redact(value, home)),
            rhumbly_git_sha,
            dirty,
            tool_versions: tool_versions
                .into_iter()
                .map(|(name, version)| (name, version.map(|value| redact(value, home))))
                .collect(),
            cache_state,
            rhumbly_build_profile: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            cwd,
            system_tools: system_tools(),
            date,
        }
    }

    pub(crate) fn directory_name(&self) -> String {
        let date = self.date.split('T').next().unwrap_or_default();
        let sha = self
            .rhumbly_git_sha
            .as_deref()
            .and_then(|sha| sha.get(..7))
            .unwrap_or("unknown");
        format!("{date}-{sha}")
    }
}

fn hardware() -> (Option<String>, Option<u64>) {
    if cfg!(target_os = "macos") {
        let cpu = system_command(SYSCTL, &["-n", "machdep.cpu.brand_string"]);
        let ram =
            system_command(SYSCTL, &["-n", "hw.memsize"]).and_then(|value| value.parse().ok());
        if (cpu.is_none() || ram.is_none())
            && let Some(fallback) = mac_hardware()
        {
            return (cpu.or(fallback.cpu), ram.or(fallback.ram));
        }
        return (cpu, ram);
    }
    let cpu = fs::read_to_string("/proc/cpuinfo").ok().and_then(|text| {
        named_value(&text, "model name")
            .or_else(|| named_value(&text, "Hardware"))
            .map(str::to_owned)
    });
    let ram = fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
        let kib = named_value(&text, "MemTotal")?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?;
        kib.checked_mul(1024)
    });
    (cpu, ram)
}

#[derive(Deserialize)]
struct HardwareProfile {
    #[serde(rename = "SPHardwareDataType")]
    hardware: Vec<MacHardware>,
}

#[derive(Deserialize)]
struct MacHardware {
    chip_type: Option<String>,
    cpu_type: Option<String>,
    physical_memory: String,
}

struct HardwareFallback {
    cpu: Option<String>,
    ram: Option<u64>,
}

fn mac_hardware() -> Option<HardwareFallback> {
    let report = system_command(
        SYSTEM_PROFILER,
        &["SPHardwareDataType", "-detailLevel", "mini", "-json"],
    )?;
    let profile: HardwareProfile = serde_json::from_str(&report).ok()?;
    let hardware = profile.hardware.into_iter().next()?;
    Some(HardwareFallback {
        cpu: hardware.chip_type.or(hardware.cpu_type),
        ram: memory_bytes(&hardware.physical_memory),
    })
}

fn memory_bytes(text: &str) -> Option<u64> {
    let (amount, unit) = text.split_once(' ')?;
    let multiplier = match unit.trim() {
        "MB" => 1_u64 << 20,
        "GB" => 1_u64 << 30,
        "TB" => 1_u64 << 40,
        _ => return None,
    };
    let bytes = amount.parse::<f64>().ok()? * multiplier as f64;
    (0.0 < bytes && bytes < u64::MAX as f64).then_some(bytes as u64)
}

fn named_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(name, value)| (name.trim() == key).then(|| value.trim()))
}

const DATE: &[&str] = &["/bin/date", "/usr/bin/date"];
const UNAME: &[&str] = &["/usr/bin/uname", "/bin/uname"];
const SYSCTL: &[&str] = &["/usr/sbin/sysctl"];
const SYSTEM_PROFILER: &[&str] = &["/usr/sbin/system_profiler"];

fn system_path(paths: &[&'static str]) -> Option<&'static str> {
    paths
        .iter()
        .copied()
        .find(|path| process::is_executable(Path::new(path)))
}

fn system_command(paths: &[&'static str], args: &[&str]) -> Option<String> {
    probe(
        Command::new(system_path(paths)?)
            .env_clear()
            .env("LC_ALL", "C")
            .args(args),
    )
}

fn system_tools() -> BTreeMap<&'static str, &'static str> {
    [
        ("date", DATE),
        ("uname", UNAME),
        ("sysctl", SYSCTL),
        ("system_profiler", SYSTEM_PROFILER),
    ]
    .into_iter()
    .map(|(name, paths)| (name, system_path(paths).unwrap_or("unavailable")))
    .collect()
}

pub(crate) fn probe(command: &mut Command) -> Option<String> {
    let (status, bytes) = process::capture(command, Duration::from_secs(3), 256 * 1024).ok()?;
    if !status.success() {
        return None;
    }
    Some(String::from_utf8(bytes).ok()?.trim_end().to_owned())
}
