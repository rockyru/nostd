use serde::{Deserialize, Serialize};

use crate::error::AppError;

pub const LINUX_READONLY_METRICS_CMD: &str =
    "printf '__NOSTD_STAT1__\\n'; head -n 1 /proc/stat; sleep 0.25; \
     printf '__NOSTD_STAT2__\\n'; head -n 1 /proc/stat; \
     printf '__NOSTD_MEMINFO__\\n'; cat /proc/meminfo; \
     printf '__NOSTD_UPTIME__\\n'; cat /proc/uptime; \
     printf '__NOSTD_DF__\\n'; df -P -T -k 2>/dev/null || df -P -k";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiskMount {
    pub filesystem: String,
    pub fs_type: Option<String>,
    pub mount_point: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinuxMetricsSnapshot {
    pub cpu_pct: f64,
    pub mem_total_bytes: u64,
    pub mem_available_bytes: u64,
    pub mem_free_bytes: u64,
    pub uptime_secs: f64,
    pub disks: Vec<DiskMount>,
    pub observed_at_ms: u64,
    pub stale: bool,
}

#[derive(Debug, Clone, Copy)]
struct CpuTimes {
    idle: u64,
    total: u64,
}

pub fn parse_linux_metrics_snapshot(
    raw: &str,
    observed_at_ms: u64,
) -> Result<LinuxMetricsSnapshot, AppError> {
    let stat1_line = extract_section(raw, "__NOSTD_STAT1__", "__NOSTD_STAT2__")?;
    let stat2_line = extract_section(raw, "__NOSTD_STAT2__", "__NOSTD_MEMINFO__")?;
    let meminfo_sec = extract_section(raw, "__NOSTD_MEMINFO__", "__NOSTD_UPTIME__")?;
    let uptime_sec = extract_section(raw, "__NOSTD_UPTIME__", "__NOSTD_DF__")?;
    let df_sec = extract_tail_section(raw, "__NOSTD_DF__")?;

    let cpu1 = parse_cpu_line(stat1_line)?;
    let cpu2 = parse_cpu_line(stat2_line)?;
    let total_delta = cpu2.total.saturating_sub(cpu1.total);
    let idle_delta = cpu2.idle.saturating_sub(cpu1.idle);
    let cpu_pct = if total_delta == 0 {
        0.0
    } else {
        let active = total_delta.saturating_sub(idle_delta);
        ((active as f64 / total_delta as f64) * 1000.0).round() / 10.0
    };

    let (mem_total_bytes, mem_available_bytes, mem_free_bytes) = parse_meminfo(meminfo_sec)?;
    let uptime_secs = uptime_sec
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .ok_or_else(|| AppError::SshError("Failed parsing /proc/uptime".into()))?;
    let disks = parse_df(df_sec);

    Ok(LinuxMetricsSnapshot {
        cpu_pct,
        mem_total_bytes,
        mem_available_bytes,
        mem_free_bytes,
        uptime_secs,
        disks,
        observed_at_ms,
        stale: false,
    })
}

fn extract_section<'a>(raw: &'a str, start_tag: &str, end_tag: &str) -> Result<&'a str, AppError> {
    let s = raw
        .find(start_tag)
        .map(|i| i + start_tag.len())
        .ok_or_else(|| AppError::SshError(format!("Missing metric marker {start_tag}")))?;
    let e = raw[s..]
        .find(end_tag)
        .map(|rel| s + rel)
        .ok_or_else(|| AppError::SshError(format!("Missing metric marker {end_tag}")))?;
    Ok(raw[s..e].trim())
}

fn extract_tail_section<'a>(raw: &'a str, start_tag: &str) -> Result<&'a str, AppError> {
    let s = raw
        .find(start_tag)
        .map(|i| i + start_tag.len())
        .ok_or_else(|| AppError::SshError(format!("Missing metric marker {start_tag}")))?;
    Ok(raw[s..].trim())
}

fn parse_cpu_line(section: &str) -> Result<CpuTimes, AppError> {
    let cpu_line = section
        .lines()
        .find(|l| l.trim_start().starts_with("cpu "))
        .ok_or_else(|| AppError::SshError("Missing cpu line in /proc/stat".into()))?;
    let nums: Vec<u64> = cpu_line
        .split_whitespace()
        .skip(1)
        .filter_map(|p| p.parse::<u64>().ok())
        .collect();
    if nums.len() < 4 {
        return Err(AppError::SshError(
            "Incomplete /proc/stat cpu columns".into(),
        ));
    }
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    let total: u64 = nums.iter().sum();
    Ok(CpuTimes { idle, total })
}

fn parse_meminfo(section: &str) -> Result<(u64, u64, u64), AppError> {
    let mut mem_total = None;
    let mut mem_available = None;
    let mut mem_free = None;

    for line in section.lines() {
        if let Some(kb) = parse_mem_kb(line, "MemTotal:") {
            mem_total = Some(kb * 1024);
        } else if let Some(kb) = parse_mem_kb(line, "MemAvailable:") {
            mem_available = Some(kb * 1024);
        } else if let Some(kb) = parse_mem_kb(line, "MemFree:") {
            mem_free = Some(kb * 1024);
        }
    }

    let total = mem_total.ok_or_else(|| AppError::SshError("Missing MemTotal".into()))?;
    let free = mem_free.ok_or_else(|| AppError::SshError("Missing MemFree".into()))?;
    let available = mem_available.unwrap_or(free);
    Ok((total, available, free))
}

fn parse_mem_kb(line: &str, prefix: &str) -> Option<u64> {
    let rest = line.strip_prefix(prefix)?.trim();
    rest.split_whitespace().next()?.parse::<u64>().ok()
}

fn is_excluded_fs(fs_name: &str, fs_type: Option<&str>) -> bool {
    const EXCLUDED: &[&str] = &[
        "tmpfs", "devtmpfs", "overlay", "squashfs", "proc", "sysfs", "cgroup", "cgroup2", "devpts",
    ];
    if let Some(t) = fs_type {
        if EXCLUDED.contains(&t) {
            return true;
        }
    }
    EXCLUDED.contains(&fs_name)
}

fn parse_df(section: &str) -> Vec<DiskMount> {
    let mut mounts = Vec::new();
    let mut lines = section.lines();
    let header = lines.next().unwrap_or_default();
    let has_type = header.contains("Type");

    for line in lines {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if has_type && cols.len() >= 7 {
            let fs_name = cols[0];
            let fs_type = Some(cols[1]);
            if is_excluded_fs(fs_name, fs_type) {
                continue;
            }
            if let (Ok(total_k), Ok(used_k), Ok(avail_k)) = (
                cols[2].parse::<u64>(),
                cols[3].parse::<u64>(),
                cols[4].parse::<u64>(),
            ) {
                mounts.push(DiskMount {
                    filesystem: fs_name.to_string(),
                    fs_type: fs_type.map(ToString::to_string),
                    mount_point: cols[6].to_string(),
                    total_bytes: total_k * 1024,
                    used_bytes: used_k * 1024,
                    available_bytes: avail_k * 1024,
                });
            }
        } else if !has_type && cols.len() >= 6 {
            let fs_name = cols[0];
            if is_excluded_fs(fs_name, None) {
                continue;
            }
            if let (Ok(total_k), Ok(used_k), Ok(avail_k)) = (
                cols[1].parse::<u64>(),
                cols[2].parse::<u64>(),
                cols[3].parse::<u64>(),
            ) {
                mounts.push(DiskMount {
                    filesystem: fs_name.to_string(),
                    fs_type: None,
                    mount_point: cols[5].to_string(),
                    total_bytes: total_k * 1024,
                    used_bytes: used_k * 1024,
                    available_bytes: avail_k * 1024,
                });
            }
        }
    }
    mounts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cpu_delta_mem_available_and_filters_virtual_mounts() {
        let sample = "\
__NOSTD_STAT1__
cpu  100 0 50 850 0 0 0 0 0 0
__NOSTD_STAT2__
cpu  130 0 70 900 0 0 0 0 0 0
__NOSTD_MEMINFO__
MemTotal:       2000000 kB
MemFree:         200000 kB
MemAvailable:   1200000 kB
__NOSTD_UPTIME__
4321.50 8100.20
__NOSTD_DF__
Filesystem     Type     1024-blocks    Used Available Capacity Mounted on
tmpfs          tmpfs        1000000   10000    990000       1% /run
overlay        overlay     10000000 2000000   8000000      20% /
/dev/vda1      ext4        50000000 1000000  49000000       2% /data
";
        let snap = parse_linux_metrics_snapshot(sample, 123456).expect("parse sample");
        // total delta = 100, idle delta = 50 => 50.0%
        assert!((snap.cpu_pct - 50.0).abs() < 0.01);
        assert_eq!(snap.mem_total_bytes, 2_000_000 * 1024);
        assert_eq!(snap.mem_free_bytes, 200_000 * 1024);
        assert_eq!(snap.mem_available_bytes, 1_200_000 * 1024);
        assert!((snap.uptime_secs - 4321.5).abs() < 0.01);
        assert_eq!(snap.disks.len(), 1);
        assert_eq!(snap.disks[0].mount_point, "/data");
    }
}
