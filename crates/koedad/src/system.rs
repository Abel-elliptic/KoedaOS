//! 設定の反映と、端末の状態の読み取り。
use crate::util::*;
use koeda_common::{valid_timezone, AudioCard, Settings};
use std::fs;
use std::path::Path;

pub fn apply_keymap(s: &Settings) -> Res<()> {
    let model = if s.keymap == "jp" { "jp106" } else { "pc105" };
    write_atomic("/run/koeda/labwc.env", format!("XKB_DEFAULT_MODEL={model}\nXKB_DEFAULT_LAYOUT={}\n", s.keymap).as_bytes())
}

pub fn reload_compositor() {
    let _ = systemctl(&["kill", "--kill-whom=main", "-s", "HUP", "koeda-session.service"]);
}

pub fn apply_timezone(tz: &str) -> Res<()> {
    let target = format!("/usr/share/zoneinfo/{tz}");
    if !valid_timezone(tz) || !Path::new(&target).is_file() {
        return Err("bad_timezone".into());
    }
    let tmp = "/etc/localtime.tmp";
    let _ = fs::remove_file(tmp);
    std::os::unix::fs::symlink(target, tmp).ctx("write")?;
    fs::rename(tmp, "/etc/localtime").ctx("write")
}

pub fn write_browser_env(s: &Settings) -> Res<()> {
    let (lang, list) = if s.lang == "ja" { ("ja_JP.UTF-8", "ja:en") } else { ("en_US.UTF-8", "en") };
    write_atomic("/run/koeda/browser.env", format!("LANG={lang}\nLANGUAGE={list}\n").as_bytes())
}

pub fn audio_cards() -> Vec<AudioCard> {
    let Ok(dir) = fs::read_dir("/proc/asound") else { return vec![] };
    let mut v: Vec<(String, AudioCard)> = dir
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let num = n.strip_prefix("card")?.to_string();
            let id = read(&format!("/proc/asound/{n}/id"))?;
            let all = read("/proc/asound/cards").unwrap_or_default();
            let name = all
                .lines()
                .find(|l| l.trim_start().starts_with(&format!("{num} [")))
                .and_then(|l| l.split(" - ").nth(1))
                .unwrap_or(&id)
                .to_string();
            Some((num, AudioCard { id, name }))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, c)| c).collect()
}

pub fn apply_audio(s: &Settings) {
    let cards = audio_cards();
    let Some(card) = cards.iter().find(|c| c.id == s.audio_card).or(cards.first()) else { return };
    let conf = format!(
        "pcm.!default {{\n  type plug\n  slave.pcm \"sysdefault:CARD={0}\"\n}}\nctl.!default {{\n  type hw\n  card \"{0}\"\n}}\n",
        card.id
    );
    if let Err(e) = write_atomic("/etc/asound.conf", conf.as_bytes()) {
        eprintln!("asound.conf: {e}");
    }
    let level = format!("{}%", s.volume);
    // 音量つまみの名前は機種ごとに違うので、あるものだけ動かす
    for ctl in ["Master", "PCM", "Speaker", "Headphone", "HDMI", "Digital"] {
        let _ = run("/usr/bin/amixer", &["-q", "-c", &card.id, "sset", ctl, &level, "unmute"], None);
    }
}

pub fn apply_bluetooth(on: bool) -> Res<()> {
    systemctl(&[if on { "start" } else { "stop" }, "bluetooth.service"]).map(drop)
}

pub fn timezones() -> Vec<String> {
    read("/usr/share/zoneinfo/tzdata.zi")
        .map(|_| ())
        .and_then(|_| read("/usr/share/zoneinfo/zone1970.tab"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .map(str::to_string)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn backlight() -> Option<(String, u64)> {
    let dir = fs::read_dir("/sys/class/backlight").ok()?.flatten().next()?.path();
    let max: u64 = read(&format!("{}/max_brightness", dir.display()))?.parse().ok()?;
    (max > 0).then(|| (format!("{}/brightness", dir.display()), max))
}

pub fn brightness() -> Option<u8> {
    let (path, max) = backlight()?;
    Some((read(&path)?.parse::<u64>().ok()? * 100 / max).min(100) as u8)
}

pub fn set_brightness(percent: u8) -> Res<()> {
    let (path, max) = backlight().ok_or("no_backlight")?;
    // 真っ暗で操作できなくなるのを防ぐ
    let v = max * percent.clamp(5, 100) as u64 / 100;
    fs::write(path, v.max(1).to_string()).ctx("write")
}

pub fn battery() -> (Option<u8>, bool) {
    let Ok(dir) = fs::read_dir("/sys/class/power_supply") else { return (None, false) };
    for e in dir.flatten() {
        let p = e.path().display().to_string();
        let scope = read(&format!("{p}/scope")).unwrap_or_default();
        if read(&format!("{p}/type")).as_deref() == Some("Battery") && scope != "Device" {
            let cap = read(&format!("{p}/capacity")).and_then(|c| c.parse().ok());
            return (cap, read(&format!("{p}/status")).as_deref() == Some("Charging"));
        }
    }
    (None, false)
}

/// (接続中か, 有線か)。既定経路の有無で判断する。
pub fn online() -> (bool, bool) {
    let routes = read("/proc/net/route").unwrap_or_default();
    let v4 = routes.lines().skip(1).find_map(|l| {
        let mut f = l.split_whitespace();
        let iface = f.next()?;
        (f.next()? == "00000000").then(|| iface.to_string())
    });
    let v6 = || {
        let r = read("/proc/net/ipv6_route").unwrap_or_default();
        r.lines().find_map(|l| {
            let f: Vec<_> = l.split_whitespace().collect();
            (f.len() == 10 && f[1] == "00" && f[0].bytes().all(|b| b == b'0') && f[9] != "lo").then(|| f[9].to_string())
        })
    };
    match v4.or_else(v6) {
        Some(i) => (true, !Path::new(&format!("/sys/class/net/{i}/wireless")).exists()),
        None => (false, false),
    }
}

/// 起動してからの秒数
pub fn uptime() -> u64 {
    read("/proc/uptime").and_then(|v| v.split('.').next()?.parse().ok()).unwrap_or(0)
}

pub fn memory() -> (u64, u64) {
    let m = read("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| {
        m.lines()
            .find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            / 1024
    };
    (get("MemTotal:"), get("MemAvailable:"))
}
