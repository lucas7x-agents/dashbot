//! STDD QA_RED test suite for DB-04:
//! Local OS and workspace discovery probes with injectable `SysRoot`.
//!
//! Spec references: SPEC §3, §5.1, AC-1.
//!
//! Expected public API in `src/lib.rs` (`pub mod discovery;`), `src/discovery/mod.rs`,
//! and `src/discovery/local.rs` (accessible via `dashbot::discovery::local`):
//! - `pub struct SysRoot`
//!   - `SysRoot::system() -> Self` (defaults to `/`)
//!   - `SysRoot::new(root: impl Into<PathBuf>) -> Self`
//!   - `SysRoot::root(&self) -> &Path`
//!   - `SysRoot::join(&self, rel: impl AsRef<Path>) -> PathBuf`
//! - `pub enum ProbeStatus { Ok, Error }` (serde lowercase: `"ok" | "error"`)
//! - `pub struct SourceResult<T> { pub status: ProbeStatus, pub message: Option<String>, pub data: Option<T> }`
//!   - `SourceResult::is_ok(&self) -> bool`
//! - `pub struct CpuMetrics { pub logical_cores: usize, pub load_1m: f64, pub load_5m: f64, pub load_15m: f64, pub user_pct: f64, pub system_pct: f64, pub iowait_pct: f64, pub idle_pct: f64 }`
//! - `pub struct MemoryMetrics { pub total_bytes: u64, pub available_bytes: u64, pub used_bytes: u64, pub buffers_bytes: u64, pub cached_bytes: u64, pub used_pct: f64, pub swap_total_bytes: u64, pub swap_used_bytes: u64, pub swap_used_pct: f64 }`
//! - `pub struct MountInfo { pub device: String, pub mountpoint: String, pub fs_type: String, pub total_gb: f64, pub used_gb: f64, pub free_gb: f64, pub used_pct: f64 }`
//! - `pub struct BlockDeviceIo { pub device: String, pub reads_completed: u64, pub writes_completed: u64, pub sectors_read: u64, pub sectors_written: u64 }`
//! - `pub struct DiskMetrics { pub mounts: Vec<MountInfo>, pub diskstats: Vec<BlockDeviceIo> }`
//! - `pub struct HostMetrics { pub uptime_seconds: f64, pub hostname: String, pub os_pretty_name: String, pub kernel_version: String, pub arch: String }`
//! - `pub struct NetInterfaceStats { pub interface: String, pub rx_bytes: u64, pub rx_packets: u64, pub rx_errors: u64, pub rx_drops: u64, pub tx_bytes: u64, pub tx_packets: u64, pub tx_errors: u64, pub tx_drops: u64 }`
//! - `pub struct SocketStateCounts { pub tcp: BTreeMap<String, usize>, pub udp: BTreeMap<String, usize> }`
//! - `pub struct NetworkMetrics { pub interfaces: Vec<NetInterfaceStats>, pub sockets: SocketStateCounts }`
//! - `pub struct ProcessInfo { pub pid: u32, pub name: String, pub rss_bytes: u64 }`
//! - `pub struct CgroupMetrics { pub version: u8, pub memory_current_bytes: Option<u64>, pub memory_max_bytes: Option<u64>, pub cpu_usage_usec: Option<u64>, pub cpu_quota_usec: Option<u64>, pub cpu_period_usec: Option<u64> }`
//! - `pub struct ProcessContainerMetrics { pub total_processes: usize, pub top_processes: Vec<ProcessInfo>, pub cgroup: Option<CgroupMetrics> }`
//! - `pub struct WorkspaceEntry { pub name: String, pub is_dir: bool, pub size_bytes: u64 }`
//! - `pub struct WorkspaceMetrics { pub path: PathBuf, pub total_gb: f64, pub used_gb: f64, pub free_gb: f64, pub used_pct: f64, pub top_level_entries: Vec<WorkspaceEntry> }`
//! - `pub struct LocalDiscovery { pub cpu: SourceResult<CpuMetrics>, pub memory: SourceResult<MemoryMetrics>, pub disk: SourceResult<DiskMetrics>, pub host: SourceResult<HostMetrics>, pub network: SourceResult<NetworkMetrics>, pub processes: SourceResult<ProcessContainerMetrics>, pub workspace: SourceResult<WorkspaceMetrics> }`
//! - `pub fn discover_local(sys_root: &SysRoot, workspace_path: &Path) -> LocalDiscovery`
//! - `pub fn discover_local_with_cpu_sample(sys_root: &SysRoot, workspace_path: &Path, cpu_sample_delay: Duration) -> LocalDiscovery`

use std::fs;
use std::path::Path;
use std::time::Duration;

use dashbot::discovery::local::{
    discover_local, discover_local_with_cpu_sample, ProbeStatus, SysRoot,
};
use serde_json::Value;
use tempfile::TempDir;

fn write_file(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(full, content).unwrap();
}

/// Builds a complete, deterministic synthetic `/proc`, `/etc`, and `/sys/fs/cgroup`
/// fixture tree plus a populated workspace directory.
fn build_complete_fixture(sys_dir: &Path, ws_dir: &Path) {
    // CPU: /proc/loadavg & /proc/stat
    write_file(sys_dir, "proc/loadavg", "0.42 0.85 1.15 2/310 12345\n");
    write_file(
        sys_dir,
        "proc/stat",
        "cpu  2000 100 500 7000 400 0 0 0 0 0\ncpu0 1000 50 250 3500 200 0 0 0 0 0\n",
    );

    // Memory: /proc/meminfo (values in kB)
    write_file(
        sys_dir,
        "proc/meminfo",
        "\
MemTotal:       16384000 kB
MemFree:         2048000 kB
MemAvailable:    8192000 kB
Buffers:          512000 kB
Cached:          4096000 kB
SwapTotal:       4096000 kB
SwapFree:        3072000 kB
",
    );

    // Disk: /proc/mounts (real existing ws_dir as ext4 + pseudo-filesystems to filter)
    let mounts = format!(
        "\
proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0
sysfs /sys sysfs rw,nosuid,nodev,noexec,relatime 0 0
devpts /dev/pts devpts rw,nosuid,noexec,relatime 0 0
cgroup2 /sys/fs/cgroup cgroup2 rw,nosuid,nodev,noexec,relatime 0 0
/dev/sda1 {} ext4 rw,relatime 0 0
",
        ws_dir.display()
    );
    write_file(sys_dir, "proc/mounts", &mounts);

    // Disk I/O: /proc/diskstats
    write_file(
        sys_dir,
        "proc/diskstats",
        "\
   8       0 sda 1234 0 56780 100 4321 0 98760 200 0 50 300
 259       0 nvme0n1 500 0 10000 20 800 0 20000 40 0 10 60
   7       0 loop0 0 0 0 0 0 0 0 0 0 0 0
",
    );

    // Uptime & Host
    write_file(sys_dir, "proc/uptime", "86412.50 172000.00\n");
    write_file(sys_dir, "proc/sys/kernel/hostname", "openbot-test-node\n");
    write_file(
        sys_dir,
        "proc/version",
        "Linux version 6.8.0-test (gcc 13.2.0) #1 SMP PREEMPT_DYNAMIC\n",
    );
    write_file(
        sys_dir,
        "etc/os-release",
        "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nVERSION_ID=\"24.04\"\n",
    );

    // Network: /proc/net/dev, /proc/net/tcp, /proc/net/udp
    write_file(
        sys_dir,
        "proc/net/dev",
        "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo:   10000     100    0    0    0     0          0         0    10000     100    0    0    0     0       0          0
  eth0: 1048576    2048    2    1    0     0          0         0   524288    1024    0    3    0     0       0          0
",
    );
    // TCP states: 01 = ESTABLISHED, 0A = LISTEN, 06 = TIME_WAIT
    write_file(
        sys_dir,
        "proc/net/tcp",
        "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1001 1 0000000000000000 100 0 0 10 0
   1: 0A000005:C350 0A000001:2382 01 00000000:00000000 00:00000000 00000000     0        0 1002 1 0000000000000000 100 0 0 10 0
   2: 0A000005:C351 0A000001:2382 01 00000000:00000000 00:00000000 00000000     0        0 1003 1 0000000000000000 100 0 0 10 0
   3: 0A000005:C352 0A000001:2382 06 00000000:00000000 00:00000000 00000000     0        0 1004 1 0000000000000000 100 0 0 10 0
",
    );
    // UDP state: 07 = CLOSE (unconnected listening UDP socket)
    write_file(
        sys_dir,
        "proc/net/udp",
        "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
   0: 00000000:0035 00000000:0000 07 00000000:00000000 00:00000000 00000000     0        0 2001 2 0000000000000000 0
",
    );

    // Processes: /proc/<pid>/stat & /proc/<pid>/status
    write_file(sys_dir, "proc/1/stat", "1 (systemd) S 0 1 1 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 1 0 0\n");
    write_file(sys_dir, "proc/1/status", "Name:\tsystemd\nVmRSS:\t   12000 kB\n");

    write_file(sys_dir, "proc/42/stat", "42 (prometheus) S 1 42 42 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 4 0 10 0 0\n");
    write_file(sys_dir, "proc/42/status", "Name:\tprometheus\nVmRSS:\t  256000 kB\n");

    write_file(sys_dir, "proc/105/stat", "105 (dashbot) R 1 105 105 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 20 0 0\n");
    write_file(sys_dir, "proc/105/status", "Name:\tdashbot\nVmRSS:\t    4096 kB\n");

    // Cgroup v2
    write_file(sys_dir, "sys/fs/cgroup/cgroup.controllers", "cpu memory io\n");
    write_file(sys_dir, "sys/fs/cgroup/memory.current", "536870912\n");
    write_file(sys_dir, "sys/fs/cgroup/memory.max", "2147483648\n");
    write_file(
        sys_dir,
        "sys/fs/cgroup/cpu.stat",
        "usage_usec 12345678\nuser_usec 9000000\nsystem_usec 3345678\n",
    );
    write_file(sys_dir, "sys/fs/cgroup/cpu.max", "200000 100000\n");

    // Workspace entries
    write_file(ws_dir, "README.md", "hello dashbot workspace");
    write_file(ws_dir, "projects/a.txt", "1234567890");
    write_file(ws_dir, "projects/nested/b.txt", "12345");
}

// ============================================================================
// 1. SysRoot Path Injection Semantics
// ============================================================================

#[test]
fn sys_root_joins_relative_and_leading_slash_paths_safely() {
    let tmp = TempDir::new().unwrap();
    let root = SysRoot::new(tmp.path());

    assert_eq!(root.root(), tmp.path());
    assert_eq!(root.join("proc/meminfo"), tmp.path().join("proc/meminfo"));
    assert_eq!(root.join("/proc/meminfo"), tmp.path().join("proc/meminfo"));
    assert_eq!(SysRoot::system().root(), Path::new("/"));
}

// ============================================================================
// 2. Complete Fixture Discovery Across All 7 Categories (SPEC §5.1, AC-1)
// ============================================================================

#[test]
fn discover_local_catalogs_all_seven_categories_from_complete_fixture() {
    let sys_tmp = TempDir::new().unwrap();
    let ws_tmp = TempDir::new().unwrap();
    build_complete_fixture(sys_tmp.path(), ws_tmp.path());

    let sys_root = SysRoot::new(sys_tmp.path());
    let report = discover_local_with_cpu_sample(&sys_root, ws_tmp.path(), Duration::from_millis(0));

    // CPU
    assert_eq!(report.cpu.status, ProbeStatus::Ok);
    let cpu = report.cpu.data.as_ref().expect("cpu data present");
    assert!(cpu.logical_cores >= 1);
    assert!((cpu.load_1m - 0.42).abs() < 1e-6);
    assert!((cpu.load_5m - 0.85).abs() < 1e-6);
    assert!((cpu.load_15m - 1.15).abs() < 1e-6);
    assert!(cpu.user_pct.is_finite() && cpu.idle_pct.is_finite());

    // Memory & Swap
    assert_eq!(report.memory.status, ProbeStatus::Ok);
    let mem = report.memory.data.as_ref().expect("memory data present");
    assert_eq!(mem.total_bytes, 16_384_000 * 1024);
    assert_eq!(mem.available_bytes, 8_192_000 * 1024);
    assert_eq!(mem.used_bytes, (16_384_000 - 8_192_000) * 1024);
    assert!((mem.used_pct - 50.0).abs() < 0.01);
    assert_eq!(mem.buffers_bytes, 512_000 * 1024);
    assert_eq!(mem.cached_bytes, 4_096_000 * 1024);
    assert_eq!(mem.swap_total_bytes, 4_096_000 * 1024);
    assert_eq!(mem.swap_used_bytes, 1_024_000 * 1024);
    assert!((mem.swap_used_pct - 25.0).abs() < 0.01);

    // Disk & Mounts (pseudo-filesystems filtered out, ext4 kept)
    assert_eq!(report.disk.status, ProbeStatus::Ok);
    let disk = report.disk.data.as_ref().expect("disk data present");
    assert_eq!(disk.mounts.len(), 1, "pseudo-filesystems must be filtered out");
    assert_eq!(disk.mounts[0].mountpoint, ws_tmp.path().display().to_string());
    assert_eq!(disk.mounts[0].fs_type, "ext4");
    assert!(disk.mounts[0].total_gb > 0.0);
    assert!(disk.mounts[0].used_pct >= 0.0 && disk.mounts[0].used_pct <= 100.0);
    assert!(disk.diskstats.iter().any(|d| d.device == "sda" && d.reads_completed == 1234 && d.writes_completed == 4321));
    assert!(disk.diskstats.iter().any(|d| d.device == "nvme0n1" && d.reads_completed == 500));

    // Host & Uptime
    assert_eq!(report.host.status, ProbeStatus::Ok);
    let host = report.host.data.as_ref().expect("host data present");
    assert!((host.uptime_seconds - 86412.50).abs() < 1e-3);
    assert_eq!(host.hostname, "openbot-test-node");
    assert_eq!(host.os_pretty_name, "Ubuntu 24.04.1 LTS");
    assert!(host.kernel_version.contains("6.8.0-test"));
    assert_eq!(host.arch, std::env::consts::ARCH);

    // Network & Sockets
    assert_eq!(report.network.status, ProbeStatus::Ok);
    let net = report.network.data.as_ref().expect("network data present");
    let eth0 = net
        .interfaces
        .iter()
        .find(|i| i.interface == "eth0")
        .expect("eth0 must be discovered");
    assert_eq!(eth0.rx_bytes, 1_048_576);
    assert_eq!(eth0.rx_packets, 2048);
    assert_eq!(eth0.rx_errors, 2);
    assert_eq!(eth0.rx_drops, 1);
    assert_eq!(eth0.tx_bytes, 524_288);
    assert_eq!(eth0.tx_packets, 1024);
    assert_eq!(eth0.tx_drops, 3);
    assert_eq!(net.sockets.tcp.get("ESTABLISHED").copied(), Some(2));
    assert_eq!(net.sockets.tcp.get("LISTEN").copied(), Some(1));
    assert_eq!(net.sockets.tcp.get("TIME_WAIT").copied(), Some(1));
    assert!(!net.sockets.udp.is_empty());

    // Processes & Container (cgroup v2)
    assert_eq!(report.processes.status, ProbeStatus::Ok);
    let procs = report.processes.data.as_ref().expect("processes data present");
    assert_eq!(procs.total_processes, 3);
    assert!(!procs.top_processes.is_empty());
    // Sorted descending by RSS: prometheus (256000 kB) first
    assert_eq!(procs.top_processes[0].name, "prometheus");
    assert_eq!(procs.top_processes[0].pid, 42);
    assert_eq!(procs.top_processes[0].rss_bytes, 256_000 * 1024);
    let cg = procs.cgroup.as_ref().expect("cgroup v2 must be detected");
    assert_eq!(cg.version, 2);
    assert_eq!(cg.memory_current_bytes, Some(536_870_912));
    assert_eq!(cg.memory_max_bytes, Some(2_147_483_648));
    assert_eq!(cg.cpu_usage_usec, Some(12_345_678));
    assert_eq!(cg.cpu_quota_usec, Some(200_000));
    assert_eq!(cg.cpu_period_usec, Some(100_000));

    // Workspace
    assert_eq!(report.workspace.status, ProbeStatus::Ok);
    let ws = report.workspace.data.as_ref().expect("workspace data present");
    assert_eq!(ws.path, ws_tmp.path());
    assert!(ws.total_gb > 0.0);
    assert!(ws.top_level_entries.iter().any(|e| e.name == "README.md" && !e.is_dir));
    assert!(ws.top_level_entries.iter().any(|e| e.name == "projects" && e.is_dir));
}

// ============================================================================
// 3. Graceful Degradation When Optional /proc or /sys Files Are Missing (AC-1)
// ============================================================================

#[test]
fn partial_missing_files_degrade_per_category_without_aborting_discovery() {
    let sys_tmp = TempDir::new().unwrap();
    let ws_tmp = TempDir::new().unwrap();

    // Only provide /proc/meminfo and workspace; omit CPU, disk, host, net, processes, cgroup
    write_file(
        sys_tmp.path(),
        "proc/meminfo",
        "MemTotal: 1000000 kB\nMemAvailable: 600000 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
    );

    let report = discover_local_with_cpu_sample(
        &SysRoot::new(sys_tmp.path()),
        ws_tmp.path(),
        Duration::from_millis(0),
    );

    // Memory and workspace succeed
    assert!(report.memory.is_ok());
    assert!(report.workspace.is_ok());

    // Missing categories record status = "error" with a concise message (no panic)
    for missing in [
        (&report.cpu.status, &report.cpu.message),
        (&report.disk.status, &report.disk.message),
        (&report.host.status, &report.host.message),
        (&report.network.status, &report.network.message),
    ] {
        assert_eq!(*missing.0, ProbeStatus::Error);
        assert!(
            missing.1.as_deref().is_some_and(|m| !m.trim().is_empty()),
            "error status must include a concise diagnostic message"
        );
    }
}

#[test]
fn missing_cgroup_does_not_fail_process_discovery() {
    let sys_tmp = TempDir::new().unwrap();
    let ws_tmp = TempDir::new().unwrap();
    write_file(sys_tmp.path(), "proc/10/stat", "10 (init) S 0 10 10 0 0 0 0 0 0 0 0 0 0 0 20 0 1 0 1 0 0\n");
    write_file(sys_tmp.path(), "proc/10/status", "Name:\tinit\nVmRSS:\t 2048 kB\n");

    let report = discover_local_with_cpu_sample(
        &SysRoot::new(sys_tmp.path()),
        ws_tmp.path(),
        Duration::from_millis(0),
    );
    assert!(report.processes.is_ok());
    let procs = report.processes.data.as_ref().unwrap();
    assert_eq!(procs.total_processes, 1);
    assert!(procs.cgroup.is_none());
}

#[test]
fn nonexistent_workspace_records_error_without_panicking() {
    let sys_tmp = TempDir::new().unwrap();
    let missing_ws = sys_tmp.path().join("does-not-exist-workspace");

    let report = discover_local_with_cpu_sample(
        &SysRoot::new(sys_tmp.path()),
        &missing_ws,
        Duration::from_millis(0),
    );
    assert_eq!(report.workspace.status, ProbeStatus::Error);
    assert!(report.workspace.data.is_none());
    assert!(report.workspace.message.as_deref().is_some_and(|m| !m.is_empty()));
}

// ============================================================================
// 4. JSON Serialization Contract & Real-Host Smoke Check (SPEC §5.1, §5.3)
// ============================================================================

#[test]
fn local_discovery_serializes_status_as_lowercase_ok_or_error() {
    let sys_tmp = TempDir::new().unwrap();
    let ws_tmp = TempDir::new().unwrap();
    write_file(
        sys_tmp.path(),
        "proc/meminfo",
        "MemTotal: 2048 kB\nMemAvailable: 1024 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
    );

    let report = discover_local_with_cpu_sample(
        &SysRoot::new(sys_tmp.path()),
        ws_tmp.path(),
        Duration::from_millis(0),
    );
    let json: Value = serde_json::to_value(&report).expect("LocalDiscovery must serialize to JSON");

    assert_eq!(json["memory"]["status"], "ok");
    assert_eq!(json["cpu"]["status"], "error");
    assert_eq!(json["workspace"]["status"], "ok");
}

#[test]
fn discover_local_runs_cleanly_against_real_linux_host() {
    let ws_tmp = TempDir::new().unwrap();
    let report = discover_local(&SysRoot::system(), ws_tmp.path());

    // On any Linux host, CPU, memory, host, and workspace must be readable without sudo
    assert!(report.cpu.is_ok(), "real host cpu probe failed: {:?}", report.cpu.message);
    assert!(report.memory.is_ok(), "real host memory probe failed: {:?}", report.memory.message);
    assert!(report.host.is_ok(), "real host uptime/host probe failed: {:?}", report.host.message);
    assert!(report.workspace.is_ok(), "real host workspace probe failed: {:?}", report.workspace.message);
}
