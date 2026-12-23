use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const DEFAULT_CPU_SAMPLE_DELAY: Duration = Duration::from_millis(200);
const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;
const TOP_PROCESSES_LIMIT: usize = 10;

const PSEUDO_FS_TYPES: &[&str] = &[
    "proc",
    "sysfs",
    "devpts",
    "devtmpfs",
    "tmpfs",
    "cgroup",
    "cgroup2",
    "pstore",
    "bpf",
    "debugfs",
    "tracefs",
    "securityfs",
    "configfs",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "ramfs",
    "autofs",
    "nsfs",
    "rpc_pipefs",
    "binfmt_misc",
    "efivarfs",
    "selinuxfs",
];

#[derive(Debug, Clone)]
pub struct SysRoot {
    root: PathBuf,
}

impl SysRoot {
    pub fn system() -> Self {
        Self {
            root: PathBuf::from("/"),
        }
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        let rel_path = rel.as_ref();
        let stripped = rel_path.strip_prefix("/").unwrap_or(rel_path);
        self.root.join(stripped)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeStatus {
    Ok,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceResult<T> {
    pub status: ProbeStatus,
    pub message: Option<String>,
    pub data: Option<T>,
}

impl<T> SourceResult<T> {
    pub fn ok(data: T) -> Self {
        Self {
            status: ProbeStatus::Ok,
            message: None,
            data: Some(data),
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            status: ProbeStatus::Error,
            message: Some(message.into()),
            data: None,
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == ProbeStatus::Ok
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuMetrics {
    pub logical_cores: usize,
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
    pub user_pct: f64,
    pub system_pct: f64,
    pub iowait_pct: f64,
    pub idle_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub buffers_bytes: u64,
    pub cached_bytes: u64,
    pub used_pct: f64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_used_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountInfo {
    pub device: String,
    pub mountpoint: String,
    pub fs_type: String,
    pub total_gb: f64,
    pub used_gb: f64,
    pub free_gb: f64,
    pub used_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockDeviceIo {
    pub device: String,
    pub reads_completed: u64,
    pub writes_completed: u64,
    pub sectors_read: u64,
    pub sectors_written: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskMetrics {
    pub mounts: Vec<MountInfo>,
    pub diskstats: Vec<BlockDeviceIo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostMetrics {
    pub uptime_seconds: f64,
    pub hostname: String,
    pub os_pretty_name: String,
    pub kernel_version: String,
    pub arch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetInterfaceStats {
    pub interface: String,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub rx_errors: u64,
    pub rx_drops: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub tx_errors: u64,
    pub tx_drops: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketStateCounts {
    pub tcp: BTreeMap<String, usize>,
    pub udp: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkMetrics {
    pub interfaces: Vec<NetInterfaceStats>,
    pub sockets: SocketStateCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub rss_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CgroupMetrics {
    pub version: u8,
    pub memory_current_bytes: Option<u64>,
    pub memory_max_bytes: Option<u64>,
    pub cpu_usage_usec: Option<u64>,
    pub cpu_quota_usec: Option<u64>,
    pub cpu_period_usec: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessContainerMetrics {
    pub total_processes: usize,
    pub top_processes: Vec<ProcessInfo>,
    pub cgroup: Option<CgroupMetrics>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceEntry {
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceMetrics {
    pub path: PathBuf,
    pub total_gb: f64,
    pub used_gb: f64,
    pub free_gb: f64,
    pub used_pct: f64,
    pub top_level_entries: Vec<WorkspaceEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalDiscovery {
    pub cpu: SourceResult<CpuMetrics>,
    pub memory: SourceResult<MemoryMetrics>,
    pub disk: SourceResult<DiskMetrics>,
    pub host: SourceResult<HostMetrics>,
    pub network: SourceResult<NetworkMetrics>,
    pub processes: SourceResult<ProcessContainerMetrics>,
    pub workspace: SourceResult<WorkspaceMetrics>,
}

pub fn discover_local(sys_root: &SysRoot, workspace_path: &Path) -> LocalDiscovery {
    discover_local_with_cpu_sample(sys_root, workspace_path, DEFAULT_CPU_SAMPLE_DELAY)
}

pub fn discover_local_with_cpu_sample(
    sys_root: &SysRoot,
    workspace_path: &Path,
    cpu_sample_delay: Duration,
) -> LocalDiscovery {
    LocalDiscovery {
        cpu: probe_cpu(sys_root, cpu_sample_delay),
        memory: probe_memory(sys_root),
        disk: probe_disk(sys_root),
        host: probe_host(sys_root),
        network: probe_network(sys_root),
        processes: probe_processes(sys_root),
        workspace: probe_workspace(workspace_path),
    }
}

fn read_text(sys_root: &SysRoot, rel: &str) -> Result<String, String> {
    let path = sys_root.join(rel);
    fs::read_to_string(&path).map_err(|err| format!("failed to read {}: {err}", path.display()))
}

#[derive(Debug, Clone, Copy, Default)]
struct CpuTimes {
    user: u64,
    nice: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    irq: u64,
    softirq: u64,
    steal: u64,
}

impl CpuTimes {
    fn total(&self) -> u64 {
        self.user
            .saturating_add(self.nice)
            .saturating_add(self.system)
            .saturating_add(self.idle)
            .saturating_add(self.iowait)
            .saturating_add(self.irq)
            .saturating_add(self.softirq)
            .saturating_add(self.steal)
    }

    fn delta_from(&self, prev: &CpuTimes) -> CpuTimes {
        CpuTimes {
            user: self.user.saturating_sub(prev.user),
            nice: self.nice.saturating_sub(prev.nice),
            system: self.system.saturating_sub(prev.system),
            idle: self.idle.saturating_sub(prev.idle),
            iowait: self.iowait.saturating_sub(prev.iowait),
            irq: self.irq.saturating_sub(prev.irq),
            softirq: self.softirq.saturating_sub(prev.softirq),
            steal: self.steal.saturating_sub(prev.steal),
        }
    }

    fn to_percentages(&self) -> (f64, f64, f64, f64) {
        let total = self.total();
        if total == 0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let denom = total as f64;
        let user = self.user.saturating_add(self.nice) as f64 / denom * 100.0;
        let system = self
            .system
            .saturating_add(self.irq)
            .saturating_add(self.softirq)
            .saturating_add(self.steal) as f64
            / denom
            * 100.0;
        let iowait = self.iowait as f64 / denom * 100.0;
        let idle = self.idle as f64 / denom * 100.0;
        (user, system, iowait, idle)
    }
}

fn parse_proc_stat_cpu(content: &str) -> Result<CpuTimes, String> {
    let line = content
        .lines()
        .find(|l| l.starts_with("cpu "))
        .ok_or_else(|| "missing aggregate cpu line in /proc/stat".to_string())?;
    let vals: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|t| t.parse::<u64>().ok())
        .collect();
    if vals.len() < 4 {
        return Err("insufficient fields in /proc/stat cpu line".to_string());
    }
    Ok(CpuTimes {
        user: vals[0],
        nice: vals[1],
        system: vals[2],
        idle: vals[3],
        iowait: vals.get(4).copied().unwrap_or(0),
        irq: vals.get(5).copied().unwrap_or(0),
        softirq: vals.get(6).copied().unwrap_or(0),
        steal: vals.get(7).copied().unwrap_or(0),
    })
}

fn probe_cpu(sys_root: &SysRoot, cpu_sample_delay: Duration) -> SourceResult<CpuMetrics> {
    let loadavg_raw = match read_text(sys_root, "proc/loadavg") {
        Ok(s) => s,
        Err(e) => return SourceResult::err(e),
    };
    let mut parts = loadavg_raw.split_whitespace();
    let (Some(l1), Some(l5), Some(l15)) = (
        parts.next().and_then(|v| v.parse::<f64>().ok()),
        parts.next().and_then(|v| v.parse::<f64>().ok()),
        parts.next().and_then(|v| v.parse::<f64>().ok()),
    ) else {
        return SourceResult::err("failed to parse /proc/loadavg");
    };

    let stat_first = match read_text(sys_root, "proc/stat").and_then(|s| parse_proc_stat_cpu(&s)) {
        Ok(t) => t,
        Err(e) => return SourceResult::err(e),
    };

    let sample = if !cpu_sample_delay.is_zero() {
        thread::sleep(cpu_sample_delay);
        match read_text(sys_root, "proc/stat").and_then(|s| parse_proc_stat_cpu(&s)) {
            Ok(stat_second) => {
                let delta = stat_second.delta_from(&stat_first);
                if delta.total() > 0 {
                    delta
                } else {
                    stat_second
                }
            }
            Err(_) => stat_first,
        }
    } else {
        stat_first
    };

    let (user_pct, system_pct, iowait_pct, idle_pct) = sample.to_percentages();
    let logical_cores = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    SourceResult::ok(CpuMetrics {
        logical_cores,
        load_1m: l1,
        load_5m: l5,
        load_15m: l15,
        user_pct,
        system_pct,
        iowait_pct,
        idle_pct,
    })
}

fn probe_memory(sys_root: &SysRoot) -> SourceResult<MemoryMetrics> {
    let raw = match read_text(sys_root, "proc/meminfo") {
        Ok(s) => s,
        Err(e) => return SourceResult::err(e),
    };

    let mut total_kb = None;
    let mut available_kb = None;
    let mut free_kb = 0_u64;
    let mut buffers_kb = 0_u64;
    let mut cached_kb = 0_u64;
    let mut swap_total_kb = 0_u64;
    let mut swap_free_kb = 0_u64;

    for line in raw.lines() {
        let mut iter = line.split_whitespace();
        let Some(key) = iter.next() else {
            continue;
        };
        let Some(val) = iter.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        match key {
            "MemTotal:" => total_kb = Some(val),
            "MemAvailable:" => available_kb = Some(val),
            "MemFree:" => free_kb = val,
            "Buffers:" => buffers_kb = val,
            "Cached:" => cached_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            _ => {}
        }
    }

    let Some(total_kb) = total_kb else {
        return SourceResult::err("missing MemTotal in /proc/meminfo");
    };
    let available_kb = available_kb.unwrap_or(free_kb);

    let total_bytes = total_kb.saturating_mul(1024);
    let available_bytes = available_kb.saturating_mul(1024);
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    let buffers_bytes = buffers_kb.saturating_mul(1024);
    let cached_bytes = cached_kb.saturating_mul(1024);
    let used_pct = if total_bytes > 0 {
        used_bytes as f64 / total_bytes as f64 * 100.0
    } else {
        0.0
    };

    let swap_total_bytes = swap_total_kb.saturating_mul(1024);
    let swap_free_bytes = swap_free_kb.saturating_mul(1024);
    let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);
    let swap_used_pct = if swap_total_bytes > 0 {
        swap_used_bytes as f64 / swap_total_bytes as f64 * 100.0
    } else {
        0.0
    };

    SourceResult::ok(MemoryMetrics {
        total_bytes,
        available_bytes,
        used_bytes,
        buffers_bytes,
        cached_bytes,
        used_pct,
        swap_total_bytes,
        swap_used_bytes,
        swap_used_pct,
    })
}

fn statvfs_bytes(path: &Path) -> Result<(u64, u64, u64), String> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| format!("invalid path for statvfs: {}", path.display()))?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return Err(format!(
            "statvfs failed for {}: {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let frsize = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    let total = (stat.f_blocks as u64).saturating_mul(frsize);
    let free = (stat.f_bavail as u64).saturating_mul(frsize);
    let used = total.saturating_sub((stat.f_bfree as u64).saturating_mul(frsize));
    Ok((total, used, free))
}

fn probe_disk(sys_root: &SysRoot) -> SourceResult<DiskMetrics> {
    let mounts_raw = match read_text(sys_root, "proc/mounts") {
        Ok(s) => s,
        Err(e) => return SourceResult::err(e),
    };

    let mut mounts = Vec::new();
    for line in mounts_raw.lines() {
        let mut fields = line.split_whitespace();
        let (Some(device), Some(mountpoint), Some(fs_type)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if PSEUDO_FS_TYPES.contains(&fs_type) {
            continue;
        }
        let mp_path = Path::new(mountpoint);
        if let Ok((total, used, free)) = statvfs_bytes(mp_path) {
            if total == 0 {
                continue;
            }
            let total_gb = total as f64 / BYTES_PER_GB;
            let used_gb = used as f64 / BYTES_PER_GB;
            let free_gb = free as f64 / BYTES_PER_GB;
            let used_pct = used as f64 / total as f64 * 100.0;
            mounts.push(MountInfo {
                device: device.to_string(),
                mountpoint: mountpoint.to_string(),
                fs_type: fs_type.to_string(),
                total_gb,
                used_gb,
                free_gb,
                used_pct,
            });
        }
    }

    let mut diskstats = Vec::new();
    if let Ok(ds_raw) = read_text(sys_root, "proc/diskstats") {
        for line in ds_raw.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 {
                continue;
            }
            let Ok(reads_completed) = fields[3].parse::<u64>() else {
                continue;
            };
            let Ok(sectors_read) = fields[5].parse::<u64>() else {
                continue;
            };
            let Ok(writes_completed) = fields[7].parse::<u64>() else {
                continue;
            };
            let Ok(sectors_written) = fields[9].parse::<u64>() else {
                continue;
            };
            diskstats.push(BlockDeviceIo {
                device: fields[2].to_string(),
                reads_completed,
                writes_completed,
                sectors_read,
                sectors_written,
            });
        }
    }

    SourceResult::ok(DiskMetrics { mounts, diskstats })
}

fn probe_host(sys_root: &SysRoot) -> SourceResult<HostMetrics> {
    let uptime_raw = match read_text(sys_root, "proc/uptime") {
        Ok(s) => s,
        Err(e) => return SourceResult::err(e),
    };
    let Some(uptime_seconds) = uptime_raw
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
    else {
        return SourceResult::err("failed to parse /proc/uptime");
    };

    let hostname = read_text(sys_root, "proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    let kernel_version = read_text(sys_root, "proc/version")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    let os_pretty_name = read_text(sys_root, "etc/os-release")
        .ok()
        .and_then(|content| {
            content.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|val| val.trim().trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "Linux".to_string());

    SourceResult::ok(HostMetrics {
        uptime_seconds,
        hostname,
        os_pretty_name,
        kernel_version,
        arch: std::env::consts::ARCH.to_string(),
    })
}

fn socket_state_name(hex: &str) -> &'static str {
    match hex {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECV",
        "04" => "FIN_WAIT1",
        "05" => "FIN_WAIT2",
        "06" => "TIME_WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" | "0a" => "LISTEN",
        "0B" | "0b" => "CLOSING",
        _ => "UNKNOWN",
    }
}

fn parse_socket_file(content: &str, counts: &mut BTreeMap<String, usize>) {
    for line in content.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if let Some(state_hex) = fields.get(3) {
            let label = socket_state_name(state_hex);
            *counts.entry(label.to_string()).or_insert(0) += 1;
        }
    }
}

fn probe_network(sys_root: &SysRoot) -> SourceResult<NetworkMetrics> {
    let dev_raw = match read_text(sys_root, "proc/net/dev") {
        Ok(s) => s,
        Err(e) => return SourceResult::err(e),
    };

    let mut interfaces = Vec::new();
    for line in dev_raw.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        let vals: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|t| t.parse::<u64>().ok())
            .collect();
        if vals.len() < 12 {
            continue;
        }
        interfaces.push(NetInterfaceStats {
            interface: iface.trim().to_string(),
            rx_bytes: vals[0],
            rx_packets: vals[1],
            rx_errors: vals[2],
            rx_drops: vals[3],
            tx_bytes: vals[8],
            tx_packets: vals[9],
            tx_errors: vals[10],
            tx_drops: vals[11],
        });
    }

    let mut sockets = SocketStateCounts::default();
    if let Ok(raw) = read_text(sys_root, "proc/net/tcp") {
        parse_socket_file(&raw, &mut sockets.tcp);
    }
    if let Ok(raw) = read_text(sys_root, "proc/net/tcp6") {
        parse_socket_file(&raw, &mut sockets.tcp);
    }
    if let Ok(raw) = read_text(sys_root, "proc/net/udp") {
        parse_socket_file(&raw, &mut sockets.udp);
    }
    if let Ok(raw) = read_text(sys_root, "proc/net/udp6") {
        parse_socket_file(&raw, &mut sockets.udp);
    }

    SourceResult::ok(NetworkMetrics {
        interfaces,
        sockets,
    })
}

fn probe_cgroup(sys_root: &SysRoot) -> Option<CgroupMetrics> {
    let cg_dir = sys_root.join("sys/fs/cgroup");
    if cg_dir.join("cgroup.controllers").is_file() {
        let memory_current_bytes = fs::read_to_string(cg_dir.join("memory.current"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        let memory_max_bytes = fs::read_to_string(cg_dir.join("memory.max"))
            .ok()
            .and_then(|s| {
                let t = s.trim();
                if t == "max" {
                    None
                } else {
                    t.parse::<u64>().ok()
                }
            });
        let cpu_usage_usec = fs::read_to_string(cg_dir.join("cpu.stat"))
            .ok()
            .and_then(|s| {
                s.lines().find_map(|line| {
                    line.strip_prefix("usage_usec ")
                        .and_then(|v| v.trim().parse::<u64>().ok())
                })
            });
        let (cpu_quota_usec, cpu_period_usec) = fs::read_to_string(cg_dir.join("cpu.max"))
            .ok()
            .map(|s| {
                let mut parts = s.split_whitespace();
                let quota = parts.next().and_then(|v| {
                    if v == "max" {
                        None
                    } else {
                        v.parse::<u64>().ok()
                    }
                });
                let period = parts.next().and_then(|v| v.parse::<u64>().ok());
                (quota, period)
            })
            .unwrap_or((None, None));

        return Some(CgroupMetrics {
            version: 2,
            memory_current_bytes,
            memory_max_bytes,
            cpu_usage_usec,
            cpu_quota_usec,
            cpu_period_usec,
        });
    }

    let v1_mem_cur = cg_dir.join("memory/memory.usage_in_bytes");
    if v1_mem_cur.is_file() {
        let memory_current_bytes = fs::read_to_string(v1_mem_cur)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        let memory_max_bytes = fs::read_to_string(cg_dir.join("memory/memory.limit_in_bytes"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        let cpu_usage_usec = fs::read_to_string(cg_dir.join("cpuacct/cpuacct.usage"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok().map(|ns| ns / 1000));
        let cpu_quota_usec = fs::read_to_string(cg_dir.join("cpu/cpu.cfs_quota_us"))
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|q| *q > 0)
            .map(|q| q as u64);
        let cpu_period_usec = fs::read_to_string(cg_dir.join("cpu/cpu.cfs_period_us"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());

        return Some(CgroupMetrics {
            version: 1,
            memory_current_bytes,
            memory_max_bytes,
            cpu_usage_usec,
            cpu_quota_usec,
            cpu_period_usec,
        });
    }

    None
}

fn parse_process_status(pid: u32, status_content: &str) -> ProcessInfo {
    let mut name = String::new();
    let mut rss_kb = 0_u64;
    for line in status_content.lines() {
        if let Some(rest) = line.strip_prefix("Name:") {
            name = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }
    ProcessInfo {
        pid,
        name,
        rss_bytes: rss_kb.saturating_mul(1024),
    }
}

fn probe_processes(sys_root: &SysRoot) -> SourceResult<ProcessContainerMetrics> {
    let proc_dir = sys_root.join("proc");
    let entries = match fs::read_dir(&proc_dir) {
        Ok(e) => e,
        Err(err) => {
            return SourceResult::err(format!("failed to read {}: {err}", proc_dir.display()))
        }
    };

    let mut total_processes = 0usize;
    let mut procs = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(pid) = file_name.parse::<u32>() else {
            continue;
        };
        total_processes += 1;

        let status_path = entry.path().join("status");
        if let Ok(content) = fs::read_to_string(status_path) {
            let mut info = parse_process_status(pid, &content);
            if info.name.is_empty() {
                if let Ok(stat) = fs::read_to_string(entry.path().join("stat")) {
                    if let (Some(start), Some(end)) = (stat.find('('), stat.rfind(')')) {
                        if end > start {
                            info.name = stat[start + 1..end].to_string();
                        }
                    }
                }
            }
            procs.push(info);
        }
    }

    procs.sort_by(|a, b| b.rss_bytes.cmp(&a.rss_bytes).then_with(|| a.pid.cmp(&b.pid)));
    procs.truncate(TOP_PROCESSES_LIMIT);

    let cgroup = probe_cgroup(sys_root);

    SourceResult::ok(ProcessContainerMetrics {
        total_processes,
        top_processes: procs,
        cgroup,
    })
}

fn dir_size_shallow(path: &Path, depth_remaining: u8) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0_u64;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() && depth_remaining > 0 {
            total = total.saturating_add(dir_size_shallow(&entry.path(), depth_remaining - 1));
        }
    }
    total
}

fn probe_workspace(workspace_path: &Path) -> SourceResult<WorkspaceMetrics> {
    if !workspace_path.exists() {
        return SourceResult::err(format!(
            "workspace path does not exist: {}",
            workspace_path.display()
        ));
    }

    let (total, used, free) = match statvfs_bytes(workspace_path) {
        Ok(vals) => vals,
        Err(err) => return SourceResult::err(err),
    };

    let mut top_level_entries = Vec::new();
    if let Ok(entries) = fs::read_dir(workspace_path) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let is_dir = meta.is_dir();
            let size_bytes = if is_dir {
                dir_size_shallow(&entry.path(), 2)
            } else {
                meta.len()
            };
            top_level_entries.push(WorkspaceEntry {
                name,
                is_dir,
                size_bytes,
            });
        }
    }
    top_level_entries.sort_by(|a, b| a.name.cmp(&b.name));

    let total_gb = total as f64 / BYTES_PER_GB;
    let used_gb = used as f64 / BYTES_PER_GB;
    let free_gb = free as f64 / BYTES_PER_GB;
    let used_pct = if total > 0 {
        used as f64 / total as f64 * 100.0
    } else {
        0.0
    };

    SourceResult::ok(WorkspaceMetrics {
        path: workspace_path.to_path_buf(),
        total_gb,
        used_gb,
        free_gb,
        used_pct,
        top_level_entries,
    })
}
