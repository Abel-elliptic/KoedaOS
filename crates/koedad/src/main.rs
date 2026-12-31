//! KoedaOSの管理デーモン。特権が要る操作はすべてここに集め、決まった種類の要求だけを受ける。
mod net;
mod storage;
mod system;
mod update;
mod util;
mod wake;

use koeda_common::schedule::{self, AfterHours, Schedule};
use koeda_common::*;
use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};
use util::*;
use zeroize::Zeroize;

const NO_PROGRESS: u8 = 255;
const MAX_CLIENTS: usize = 16;

struct State {
    phase: Phase,
    ephemeral: bool,
    settings: Settings,
    update_ready: Option<String>,
    failures: u32,
    retry_at: Instant,
}

struct Daemon {
    state: Mutex<State>,
    /// ディスクや鍵に触る操作は同時に1つだけ
    heavy: Mutex<()>,
    /// PINの照合は同時に1つだけ(並列の総当たりを防ぐ)
    pin: Mutex<()>,
    progress: AtomicU8,
    passkey: net::Passkey,
    clients: AtomicUsize,
    removable: bool,
}

fn json<T: Serialize>(v: T) -> Res<serde_json::Value> {
    serde_json::to_value(v).ctx("encode")
}

/// 失敗するたびに待ち時間を延ばす(最長5分)。
fn backoff(failures: u32) -> Duration {
    match failures {
        0..=2 => Duration::ZERO,
        n => Duration::from_secs((5u64 << (n - 3).min(6)).min(300)),
    }
}

impl Daemon {
    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn begin(&self) -> Res<MutexGuard<'_, ()>> {
        match self.heavy.try_lock() {
            Ok(g) => Ok(g),
            Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => Err("busy".into()),
        }
    }

    fn need(&self, phase: Phase) -> Res<()> {
        if self.st().phase == phase { Ok(()) } else { Err("wrong_phase".into()) }
    }

    /// PINを使う操作の共通の入口。回数制限をかける。
    fn with_pin<T>(&self, f: impl FnOnce() -> Res<T>) -> Res<T> {
        let _g = self.pin.try_lock().map_err(|_| "busy".to_string())?;
        let left = self.st().retry_at.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return Err(format!("wait:{}", left.as_secs() + 1));
        }
        let r = f();
        let mut s = self.st();
        match &r {
            Ok(_) => s.failures = 0,
            Err(e) if e == "wrong_pin" => {
                s.failures += 1;
                s.retry_at = Instant::now() + backoff(s.failures);
            }
            Err(_) => {}
        }
        r
    }

    fn ready(&self, ephemeral: bool) {
        let bt = {
            let mut s = self.st();
            s.phase = Phase::Ready;
            s.ephemeral = ephemeral;
            s.settings.bluetooth
        };
        let _ = systemctl(&["start", "--no-block", "iwd.service"]);
        if bt {
            let _ = systemctl(&["start", "--no-block", "bluetooth.service"]);
        }
    }

    fn set_progress(&self, p: u8) {
        self.progress.store(p, Ordering::Relaxed);
    }

    fn status(&self) -> Status {
        let (settings, phase, ephemeral, update_ready) = {
            let s = self.st();
            (s.settings.clone(), s.phase, s.ephemeral, s.update_ready.clone())
        };
        let (online, wired) = system::online();
        let (battery, charging) = system::battery();
        let (mem_total_mb, mem_available_mb) = system::memory();
        let p = self.progress.load(Ordering::Relaxed);
        Status {
            ssid: if online && !wired { net::wifi_current() } else { None },
            phase,
            ephemeral,
            removable: self.removable,
            version: update::version(),
            settings,
            online,
            wired,
            battery,
            charging,
            brightness: system::brightness(),
            usb: storage::usb_present(),
            mem_total_mb,
            mem_available_mb,
            disk_free_mb: (phase == Phase::Ready && !ephemeral).then(storage::disk_free_mb).flatten(),
            update_ready,
            progress: (p != NO_PROGRESS).then_some(p),
            wakes: wake::supported(),
            bt_passkey: self.passkey.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    fn set_settings(&self, new: Settings) -> Res<()> {
        new.validate().map_err(|e| format!("bad_{e}"))?;
        let old = self.st().settings.clone();
        if new == old {
            return Ok(());
        }
        if new.timezone != old.timezone {
            system::apply_timezone(&new.timezone)?;
        }
        if new.keymap != old.keymap {
            system::apply_keymap(&new)?;
            system::reload_compositor();
        }
        if new.lang != old.lang {
            system::write_browser_env(&new)?;
        }
        if new.volume != old.volume || new.audio_card != old.audio_card {
            system::apply_audio(&new);
        }
        if new.bluetooth != old.bluetooth && self.st().phase == Phase::Ready {
            system::apply_bluetooth(new.bluetooth)?;
        }
        // 先に保存する。失敗したのに「変更なし」と扱って成功に見せないため
        storage::save_settings(&new)?;
        self.st().settings = new.clone();
        wake::arm(&new.schedule);
        Ok(())
    }

    fn apply_update(&self) -> Res<()> {
        let _g = self.begin()?;
        if self.st().ephemeral {
            return Err("not_installed".into());
        }
        let m = update::check()?.ok_or("up_to_date")?;
        if self.st().update_ready.as_deref() == Some(&m.version) {
            return Ok(());
        }
        self.set_progress(0);
        let r = update::apply(&m, |p| self.set_progress(p));
        self.set_progress(NO_PROGRESS);
        r?;
        self.st().update_ready = Some(m.version);
        Ok(())
    }

    fn handle(self: &Arc<Self>, req: Request) -> Res<serde_json::Value> {
        const NULL: serde_json::Value = serde_json::Value::Null;
        match req {
            Request::Status => return json(self.status()),
            Request::Setup { mut pin } => {
                let r = (|| {
                    self.need(Phase::Setup)?;
                    if !valid_pin(&pin) {
                        return Err("weak_pin".into());
                    }
                    let _g = self.begin()?;
                    storage::create_data(&pin)
                })();
                pin.zeroize();
                r?;
                self.ready(false);
            }
            Request::Try => {
                self.need(Phase::Setup)?;
                let _g = self.begin()?;
                storage::mount_ephemeral()?;
                self.ready(true);
            }
            Request::Unlock { mut pin } => {
                let r = self.need(Phase::Locked).and_then(|_| self.with_pin(|| storage::unlock(&pin)));
                pin.zeroize();
                r?;
                self.ready(false);
            }
            Request::VerifyPin { mut pin } => {
                let ok = self.st().phase == Phase::Ready && !self.st().ephemeral;
                let r = if ok { self.with_pin(|| storage::verify_pin(&pin)) } else { Err("wrong_phase".into()) };
                pin.zeroize();
                r?;
            }
            Request::ChangePin { mut old, mut new } => {
                let r = (|| {
                    self.need(Phase::Ready)?;
                    if self.st().ephemeral {
                        return Err("not_installed".into());
                    }
                    if !valid_pin(&new) {
                        return Err("weak_pin".into());
                    }
                    let _g = self.begin()?;
                    self.with_pin(|| storage::change_pin(&old, &new))
                })();
                old.zeroize();
                new.zeroize();
                r?;
            }
            Request::SessionReady => {
                self.need(Phase::Ready)?;
                systemctl(&["start", "--no-block", "koeda-browser.service"])?;
                if let Err(e) = storage::confirm_slot() {
                    eprintln!("confirm slot: {e}");
                }
            }
            Request::SetSettings { settings } => self.set_settings(settings)?,
            Request::WifiScan => {
                self.need(Phase::Ready)?;
                return json(net::wifi_scan()?);
            }
            Request::WifiConnect { ssid, mut passphrase } => {
                let r = self.need(Phase::Ready).and_then(|_| net::wifi_connect(&ssid, passphrase.as_deref()));
                passphrase.zeroize();
                r?;
            }
            Request::WifiForget { ssid } => net::wifi_forget(&ssid)?,
            Request::BtScan => return json(net::bt_scan()?),
            Request::BtPair { address } => net::bt_pair(&address, self.passkey.clone())?,
            Request::BtRemove { address } => net::bt_remove(&address)?,
            Request::SetBrightness { percent } => system::set_brightness(percent)?,
            Request::Timezones => return json(system::timezones()),
            Request::AudioCards => return json(system::audio_cards()),
            Request::InstallTargets => return json(storage::install_targets()?),
            Request::Install { disk } => {
                // 起動ディスクが内蔵のときに、ほかの内蔵ディスクを消させない
                if !self.removable {
                    return Err("not_removable".into());
                }
                let _g = self.begin()?;
                self.set_progress(0);
                let r = storage::install(&disk, |p| self.set_progress(p));
                self.set_progress(NO_PROGRESS);
                r?;
            }
            Request::UsbEject => storage::usb_eject()?,
            Request::UpdateCheck => {
                self.need(Phase::Ready)?;
                return json(update::check()?.map(|m| m.version));
            }
            Request::UpdateApply => self.apply_update()?,
            Request::FactoryReset { mut pin } => {
                let r = self.need(Phase::Ready).and_then(|_| {
                    if self.st().ephemeral {
                        return Err("not_installed".into());
                    }
                    let _g = self.begin()?;
                    self.with_pin(|| storage::factory_reset(&pin))
                });
                pin.zeroize();
                r?;
                systemctl(&["reboot", "--no-block"])?;
            }
            Request::Suspend => {
                self.need(Phase::Ready)?;
                let d = self.clone();
                std::thread::spawn(move || wake::sleep(|| d.st().settings.schedule.clone()));
            }
            Request::PowerOff => systemctl(&["poweroff", "--no-block"]).map(drop)?,
            Request::Reboot => systemctl(&["reboot", "--no-block"]).map(drop)?,
        }
        Ok(NULL)
    }

    fn serve(self: &Arc<Self>, mut s: UnixStream) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        let mut line = vec![];
        let r = match BufReader::new((&s).take(MAX_MESSAGE)).read_until(b'\n', &mut line) {
            Ok(_) if line.last() == Some(&b'\n') => match serde_json::from_slice::<Request>(&line) {
                Ok(req) => self.handle(req),
                Err(_) => Err("bad_request".into()),
            },
            _ => Err("bad_request".into()),
        };
        line.zeroize();
        let resp = match r {
            Ok(data) => Response { ok: true, error: None, data },
            Err(e) => Response { ok: false, error: Some(e), data: serde_json::Value::Null },
        };
        if let Ok(mut out) = serde_json::to_vec(&resp) {
            out.push(b'\n');
            let _ = s.write_all(&out);
        }
    }
}

fn peer_uid(s: &UnixStream) -> Option<u32> {
    nix::sys::socket::getsockopt(s, nix::sys::socket::sockopt::PeerCredentials).ok().map(|c| c.uid())
}

/// 1日1回、更新を確かめて裏で取り込む。反映は次の再起動時。
fn update_loop(d: Arc<Daemon>) {
    if !update::enabled() {
        return;
    }
    std::thread::sleep(Duration::from_secs(300));
    loop {
        let (ready, eph) = {
            let s = d.st();
            (s.phase == Phase::Ready, s.ephemeral)
        };
        let done = ready && !eph && system::online().0 && match d.apply_update() {
            Ok(()) => true,
            Err(e) => e == "up_to_date",
        };
        std::thread::sleep(Duration::from_secs(if done { 86400 } else { 1800 }));
    }
}

/// 業務時間外で、次の開始まで3分より長い。
fn closed_for_long(s: &Schedule) -> bool {
    schedule::now().is_some_and(|n| s.enabled && !s.is_open(&n) && s.next_start(&n).is_some_and(|(_, w)| w > 3))
}

fn notify_ready() -> std::io::Result<()> {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let Ok(path) = std::env::var("NOTIFY_SOCKET") else { return Ok(()) };
    let addr = match path.strip_prefix('@') {
        Some(name) => SocketAddr::from_abstract_name(name)?,
        None => SocketAddr::from_pathname(&path)?,
    };
    UnixDatagram::unbound()?.send_to_addr(b"READY=1", &addr).map(drop)
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("usb-mount") {
        return match storage::usb_mount(args.get(2).map(String::as_str).unwrap_or("")) {
            Ok(()) => 0.into(),
            Err(_) => 1.into(),
        };
    }

    let settings = storage::load_settings();
    for (what, r) in [
        ("keymap", system::apply_keymap(&settings)),
        ("timezone", system::apply_timezone(&settings.timezone)),
        ("browser env", system::write_browser_env(&settings)),
    ] {
        if let Err(e) = r {
            eprintln!("{what}: {e}");
        }
    }
    let audio = settings.clone();
    std::thread::spawn(move || system::apply_audio(&audio));

    // koedadだけが再起動した場合は、利用中の状態を引き継ぐ
    let (phase, ephemeral) = match storage::mounted_data() {
        Some(ephemeral) => (Phase::Ready, ephemeral),
        None if storage::has_data() => (Phase::Locked, false),
        None => (Phase::Setup, false),
    };
    let d = Arc::new(Daemon {
        state: Mutex::new(State {
            phase,
            ephemeral,
            settings,
            update_ready: None,
            failures: 0,
            retry_at: Instant::now(),
        }),
        heavy: Mutex::new(()),
        pin: Mutex::new(()),
        progress: AtomicU8::new(NO_PROGRESS),
        passkey: Default::default(),
        clients: AtomicUsize::new(0),
        removable: storage::removable(),
    });

    let allowed = nix::unistd::User::from_name("koeda").ok().flatten().map(|u| u.uid.as_raw());
    let _ = std::fs::remove_file(SOCKET);
    let listener = UnixListener::bind(SOCKET).expect("bind");
    let _ = nix::unistd::chown(SOCKET, None, nix::unistd::Group::from_name("koeda").ok().flatten().map(|g| g.gid));
    std::fs::set_permissions(SOCKET, std::fs::Permissions::from_mode(0o660)).expect("chmod");
    if let Err(e) = notify_ready() {
        eprintln!("notify: {e}");
    }

    // 電源ボタンで切られても次の業務開始に起きるよう、常に予約しておく
    let w = d.clone();
    std::thread::spawn(move || loop {
        let (s, locked) = {
            let s = w.st();
            (s.settings.schedule.clone(), s.phase == Phase::Locked)
        };
        wake::arm(&s);
        // 中継ぎで電源が入っただけなら、PIN画面のまま5分で切り、次に備える
        let up = system::uptime();
        if locked && s.after == AfterHours::Off && up > 300 && closed_for_long(&s) && w.pin.try_lock().is_ok() {
            let _ = systemctl(&["poweroff", "--no-block"]);
        }
        std::thread::sleep(Duration::from_secs(60));
    });

    let u = d.clone();
    std::thread::spawn(move || update_loop(u));

    for s in listener.incoming().flatten() {
        let uid = peer_uid(&s);
        if uid != Some(0) && (uid.is_none() || uid != allowed) {
            continue;
        }
        if d.clients.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            d.clients.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let d = d.clone();
        std::thread::spawn(move || {
            d.serve(s);
            d.clients.fetch_sub(1, Ordering::SeqCst);
        });
    }
    1.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_is_capped() {
        assert_eq!(backoff(2), Duration::ZERO);
        assert_eq!(backoff(3), Duration::from_secs(5));
        assert_eq!(backoff(4), Duration::from_secs(10));
        assert_eq!(backoff(1000), Duration::from_secs(300));
    }
}
