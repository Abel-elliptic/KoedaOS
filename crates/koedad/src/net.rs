//! Wi-Fi(iwd)とBluetooth(BlueZ)をD-Bus経由で扱う。
use crate::util::*;
use koeda_common::{BtDevice, WifiNetwork};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::{connection, Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

fn bus(timeout: u64) -> Res<Connection> {
    connection::Builder::system()
        .and_then(|b| b.method_timeout(Duration::from_secs(timeout)).build())
        .ctx("dbus")
}

fn objects(c: &Connection, service: &str) -> Res<Objects> {
    Proxy::new(c, service.to_string(), "/", "org.freedesktop.DBus.ObjectManager")
        .and_then(|p| p.call("GetManagedObjects", &()))
        .ctx("service_unavailable")
}

fn text(props: &HashMap<String, OwnedValue>, k: &str) -> String {
    props.get(k).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string()
}
fn flag(props: &HashMap<String, OwnedValue>, k: &str) -> bool {
    props.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}

const IWD: &str = "net.connman.iwd";
const IWD_STATE: &str = "/var/lib/iwd";

fn station(objs: &Objects) -> Res<(OwnedObjectPath, bool)> {
    objs.iter()
        .find_map(|(p, i)| i.get("net.connman.iwd.Station").map(|s| (p.clone(), flag(s, "Scanning"))))
        .ok_or_else(|| "no_wifi".into())
}

fn order(c: &Connection, st: &OwnedObjectPath) -> Res<Vec<(OwnedObjectPath, i16)>> {
    Proxy::new(c, IWD, st.clone(), "net.connman.iwd.Station")
        .and_then(|p| p.call("GetOrderedNetworks", &()))
        .ctx("scan_failed")
}

pub fn wifi_scan() -> Res<Vec<WifiNetwork>> {
    let c = bus(10)?;
    let (st, scanning) = station(&objects(&c, IWD)?)?;
    let p = Proxy::new(&c, IWD, st.clone(), "net.connman.iwd.Station").ctx("scan_failed")?;
    if !scanning {
        let _: Result<(), _> = p.call("Scan", &());
    }
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(200));
        if !station(&objects(&c, IWD)?)?.1 {
            break;
        }
    }
    let objs = objects(&c, IWD)?;
    let mut out = vec![];
    for (path, dbm100) in order(&c, &st)? {
        let Some(n) = objs.get(&path).and_then(|i| i.get("net.connman.iwd.Network")) else { continue };
        let kind = text(n, "Type");
        out.push(WifiNetwork {
            ssid: text(n, "Name"),
            secure: kind != "open",
            known: n.contains_key("KnownNetwork"),
            connected: flag(n, "Connected"),
            signal: signal_percent(dbm100),
            supported: kind == "open" || kind == "psk",
        });
    }
    Ok(out)
}

/// -50dBm以上を100%、-100dBmを0%とみなす。
fn signal_percent(dbm100: i16) -> u8 {
    ((dbm100 as i32 / 100 + 100) * 2).clamp(0, 100) as u8
}

pub fn wifi_current() -> Option<String> {
    let c = bus(2).ok()?;
    objects(&c, IWD).ok()?.values().find_map(|i| {
        let n = i.get("net.connman.iwd.Network")?;
        flag(n, "Connected").then(|| text(n, "Name"))
    })
}

/// iwdの規則に合わせたファイル名。英数字・空白・_- 以外を含むSSIDは16進にする。
pub fn iwd_file(ssid: &str, kind: &str) -> String {
    let plain = !ssid.is_empty() && ssid.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'));
    let base = if plain { ssid.to_string() } else { format!("={}", crate::storage::hex(ssid.as_bytes())) };
    format!("{base}.{kind}")
}

/// iwdの設定ファイル形式に合わせて、先頭の空白と逆スラッシュを保護する。
pub fn iwd_escape(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            ' ' if i == 0 => out.push_str("\\s"),
            c => out.push(c),
        }
    }
    out
}

pub fn valid_passphrase(p: &str) -> bool {
    (8..=63).contains(&p.len()) && p.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

fn valid_ssid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32
}

pub fn wifi_connect(ssid: &str, pass: Option<&str>) -> Res<()> {
    if !valid_ssid(ssid) {
        return Err("bad_ssid".into());
    }
    let mut saved = None;
    if let Some(p) = pass {
        if !valid_passphrase(p) {
            return Err("bad_passphrase".into());
        }
        let path = format!("{IWD_STATE}/{}", iwd_file(ssid, "psk"));
        let _ = fs::remove_file(&path);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).ctx("write")?;
        use std::io::Write;
        write!(f, "[Security]\nPassphrase={}\n", iwd_escape(p)).ctx("write")?;
        saved = Some(path);
        std::thread::sleep(Duration::from_millis(500)); // iwdが読み込むのを待つ
    }
    let r = (|| {
        let c = bus(45)?;
        let objs = objects(&c, IWD)?;
        let (st, _) = station(&objs)?;
        let net = order(&c, &st)?
            .into_iter()
            .map(|(p, _)| p)
            .find(|p| objs.get(p).and_then(|i| i.get("net.connman.iwd.Network")).is_some_and(|n| text(n, "Name") == ssid))
            .ok_or("network_gone")?;
        Proxy::new(&c, IWD, net, "net.connman.iwd.Network")
            .and_then(|p| p.call::<_, _, ()>("Connect", &()))
            .ctx("connect_failed")
    })();
    if r.is_err() {
        if let Some(p) = saved {
            let _ = fs::remove_file(p);
        }
    }
    r
}

pub fn wifi_forget(ssid: &str) -> Res<()> {
    let c = bus(10)?;
    for (path, i) in objects(&c, IWD)? {
        if i.get("net.connman.iwd.KnownNetwork").is_some_and(|k| text(k, "Name") == ssid) {
            return Proxy::new(&c, IWD, path, "net.connman.iwd.KnownNetwork")
                .and_then(|p| p.call::<_, _, ()>("Forget", &()))
                .ctx("forget_failed");
        }
    }
    Ok(())
}

// ---- Bluetooth ----

const BLUEZ: &str = "org.bluez";
pub type Passkey = Arc<Mutex<Option<String>>>;

struct Agent(Passkey);

/// 表示だけを行うエージェント。番号の確認を求める方式は受け付けない。
#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}
    fn cancel(&self) {
        *self.0.lock().unwrap() = None;
    }
    #[zbus(name = "DisplayPasskey")]
    fn display_passkey(&self, _device: ObjectPath<'_>, passkey: u32, _entered: u16) {
        *self.0.lock().unwrap() = Some(format!("{passkey:06}"));
    }
    #[zbus(name = "DisplayPinCode")]
    fn display_pin_code(&self, _device: ObjectPath<'_>, pincode: String) {
        *self.0.lock().unwrap() = Some(pincode);
    }
}

fn adapter(c: &Connection) -> Res<(OwnedObjectPath, Objects)> {
    let objs = objects(c, BLUEZ)?;
    let a = objs.iter().find(|(_, i)| i.contains_key("org.bluez.Adapter1")).map(|(p, _)| p.clone()).ok_or("no_bluetooth")?;
    Ok((a, objs))
}

fn devices(objs: &Objects) -> Vec<(OwnedObjectPath, BtDevice)> {
    objs.iter()
        .filter_map(|(p, i)| {
            let d = i.get("org.bluez.Device1")?;
            let name = text(d, "Name");
            (!name.is_empty()).then(|| {
                (p.clone(), BtDevice { address: text(d, "Address"), name, paired: flag(d, "Paired"), connected: flag(d, "Connected") })
            })
        })
        .collect()
}

pub fn bt_scan() -> Res<Vec<BtDevice>> {
    let c = bus(10)?;
    let (a, _) = adapter(&c)?;
    let p = Proxy::new(&c, BLUEZ, a, "org.bluez.Adapter1").ctx("no_bluetooth")?;
    p.set_property("Powered", true).ctx("no_bluetooth")?;
    let _: Result<(), _> = p.call("StartDiscovery", &());
    std::thread::sleep(Duration::from_secs(8));
    let objs = objects(&c, BLUEZ)?;
    let _: Result<(), _> = p.call("StopDiscovery", &());
    let mut v: Vec<_> = devices(&objs).into_iter().map(|(_, d)| d).collect();
    v.sort_by(|a, b| (!a.paired, &a.name).cmp(&(!b.paired, &b.name)));
    Ok(v)
}

pub fn bt_pair(address: &str, passkey: Passkey) -> Res<()> {
    let agent_path = "/org/koeda/agent";
    let c = connection::Builder::system()
        .and_then(|b| b.method_timeout(Duration::from_secs(60)).serve_at(agent_path, Agent(passkey.clone()))?.build())
        .ctx("dbus")?;
    let agent = ObjectPath::try_from(agent_path).ctx("dbus")?;
    let m = Proxy::new(&c, BLUEZ, "/org/bluez", "org.bluez.AgentManager1").ctx("no_bluetooth")?;
    m.call::<_, _, ()>("RegisterAgent", &(&agent, "DisplayOnly")).ctx("pair_failed")?;
    m.call::<_, _, ()>("RequestDefaultAgent", &(&agent,)).ctx("pair_failed")?;
    let r = (|| {
        let (_, objs) = adapter(&c)?;
        let (path, d) = devices(&objs).into_iter().find(|(_, d)| d.address == address).ok_or("device_gone")?;
        let p = Proxy::new(&c, BLUEZ, path, "org.bluez.Device1").ctx("pair_failed")?;
        if !d.paired {
            p.call::<_, _, ()>("Pair", &()).ctx("pair_failed")?;
        }
        p.set_property("Trusted", true).ctx("pair_failed")?;
        p.call::<_, _, ()>("Connect", &()).ctx("pair_failed")
    })();
    *passkey.lock().unwrap() = None;
    r
}

pub fn bt_remove(address: &str) -> Res<()> {
    let c = bus(10)?;
    let (a, objs) = adapter(&c)?;
    let (path, _) = devices(&objs).into_iter().find(|(_, d)| d.address == address).ok_or("device_gone")?;
    Proxy::new(&c, BLUEZ, a, "org.bluez.Adapter1")
        .and_then(|p| p.call::<_, _, ()>("RemoveDevice", &(path,)))
        .ctx("remove_failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iwd_names_cannot_escape_the_directory() {
        assert_eq!(iwd_file("Home WiFi_1", "psk"), "Home WiFi_1.psk");
        assert_eq!(iwd_file("../x", "psk"), "=2e2e2f78.psk");
        assert_eq!(iwd_file("喫茶", "psk"), "=e596abe88cb6.psk");
    }

    #[test]
    fn passphrases() {
        assert!(valid_passphrase("password"));
        assert!(!valid_passphrase("short"));
        assert!(!valid_passphrase("pass\nword1"));
        assert_eq!(iwd_escape(" a\\b c"), "\\sa\\\\b c");
    }

    #[test]
    fn signal() {
        assert_eq!(signal_percent(-4000), 100);
        assert_eq!(signal_percent(-7500), 50);
        assert_eq!(signal_percent(-12000), 0);
    }
}
