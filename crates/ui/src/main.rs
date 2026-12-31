//! 起動時の画面(初回設定・PIN)と設定画面。特権は持たず、操作はすべてkoedadに頼む。
slint::include_modules!();

#[cfg_attr(target_arch = "wasm32", path = "web.rs")]
mod platform;

use koeda_common::schedule::{AfterHours, Break, Schedule, EVERY};
use koeda_common::{valid_pin, AudioCard, BtDevice, Disk, Phase, Request, Settings, Status, WifiNetwork, KEYMAPS, LANGS, SCALES};
use platform::*;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};
use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

const SHORT: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(120);
const INSTALL: Duration = Duration::from_secs(3 * 3600);

/// koedadの識別子を、次に何をすればよいか分かる文にする。
fn explain(code: &str, ja: bool) -> String {
    if let Some(s) = code.strip_prefix("wait:") {
        return if ja { format!("続けて間違えたため、あと{s}秒待ってください。") } else { format!("Too many wrong tries. Wait {s} seconds.") };
    }
    let (j, e) = match code {
        "wrong_pin" => ("PINが違います。", "Wrong PIN."),
        "weak_pin" => ("6文字以上にし、同じ文字の繰り返しや連番は避けてください。", "Use at least 6 characters and avoid repeats or simple sequences."),
        "pin_mismatch" => ("2回のPINが一致しません。", "The two PINs do not match."),
        "bad_schedule" => ("終わりは始まりより後にし、曜日を1つ以上選び、実在する日付にしてください。", "End after the start, pick at least one day, and use real dates."),
        "busy" => ("ほかの処理中です。少し待ってからもう一度お試しください。", "Another task is running. Try again shortly."),
        "bad_passphrase" => ("Wi-Fiのパスワードは8〜63文字の半角文字です。", "Wi-Fi passwords are 8 to 63 ASCII characters."),
        "connect_failed" => ("接続できませんでした。パスワードと電波を確認してください。", "Could not connect. Check the password and signal."),
        "network_gone" => ("そのWi-Fiが見つからなくなりました。再検索してください。", "That network is gone. Rescan."),
        "no_wifi" | "service_unavailable" => ("Wi-Fiの部品が見つかりません。この機種に対応していない可能性があります。", "No Wi-Fi adapter was found. It may not be supported."),
        "no_bluetooth" => ("Bluetoothの部品が見つかりません。", "No Bluetooth adapter was found."),
        "pair_failed" | "device_gone" => ("接続できませんでした。機器を接続待ちの状態にして、もう一度お試しください。", "Could not connect. Put the device in pairing mode and retry."),
        "disk_too_small" => ("容量が足りません。4GB以上のストレージが必要です。", "Not enough space. At least 4 GB is needed."),
        "verify_failed" => ("書き込んだ内容が一致しません。ストレージが故障しているか、ダウンロードが壊れています。", "Written data does not match. The storage or the download may be damaged."),
        "data_damaged" => ("保存領域が壊れていて、自動では直せませんでした。", "The storage is damaged and could not be repaired automatically."),
        "download_failed" => ("ダウンロードできませんでした。通信を確認してください。", "Download failed. Check the connection."),
        "bad_signature" | "bad_manifest" => ("更新の署名が正しくないため、取り込みませんでした。", "The update signature is not valid, so it was not installed."),
        "no_update_key" => ("この版には更新の配布元が設定されていません。", "This build has no update source configured."),
        "up_to_date" => ("最新の状態です。", "KoedaOS is up to date."),
        "not_installed" => ("保存せずに試している間は使えません。", "Not available while trying without saving."),
        "usb_busy" => ("USBメモリを使用中です。開いているファイルを閉じてください。", "The USB drive is in use. Close its files first."),
        "daemon_unreachable" => ("システムの管理機能が応答しません。再起動してください。", "The system service is not responding. Restart the device."),
        other => return if ja { format!("処理できませんでした({other})。") } else { format!("Something went wrong ({other}).") },
    };
    if ja { j } else { e }.to_string()
}

fn ja<C: ComponentHandle>(c: &C) -> bool
where
    for<'a> Tr<'a>: slint::Global<'a, C>,
{
    c.global::<Tr>().get_ja()
}

fn rows(v: Vec<WifiNetwork>) -> ModelRc<NetRow> {
    let v: Vec<NetRow> = v
        .into_iter()
        .map(|n| NetRow {
            ssid: n.ssid.into(),
            secure: n.secure,
            known: n.known,
            connected: n.connected,
            signal: n.signal as i32,
            supported: n.supported,
        })
        .collect();
    ModelRc::new(VecModel::from(v))
}

fn strings(v: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(v.into_iter().map(SharedString::from).collect::<Vec<_>>()))
}

fn unit(req: Request, t: Duration) -> Result<(), String> {
    call::<serde_json::Value>(&req, t).map(drop)
}

fn power(kind: &str) {
    let _ = unit(if kind == "off" { Request::PowerOff } else { Request::Reboot }, SHORT);
}

fn wait_status() -> Result<Status, String> {
    let mut last = Err("daemon_unreachable".into());
    for _ in 0..150 {
        last = call(&Request::Status, SHORT);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    last
}

// ---- 起動時の画面 ----

fn greeter() -> Result<(), slint::PlatformError> {
    // 画面だけが再起動した場合は、もう一度PINを求めずに続ける
    if matches!(call::<Status>(&Request::Status, SHORT), Ok(s) if s.phase == Phase::Ready) {
        return Ok(());
    }
    let ui = Greeter::new()?;
    // なくても動く。解錠後はこの画面ごと終わるので、メモリは残らない
    #[cfg(target_arch = "wasm32")]
    if let Some(img) = image("logo") {
        ui.set_logo(img);
    }
    if let Some(img) = wallpaper() {
        ui.set_wallpaper(img);
    }
    ui.window().set_fullscreen(cfg!(not(target_arch = "wasm32")));
    let settings = Rc::new(RefCell::new(Settings::default()));
    let disks: Rc<RefCell<Vec<Disk>>> = Default::default();

    let (tx, rx) = std::sync::mpsc::channel();
    let w = ui.as_weak();
    background(w, wait_status, move |ui, r| {
        match r {
            Ok(s) => {
                ui.global::<Tr>().set_ja(s.settings.lang == "ja");
                ui.set_version(s.version.clone().into());
                ui.set_removable(s.removable);
                ui.set_step(if s.phase == Phase::Locked { "pin" } else { "lang" }.into());
                let _ = tx.send(s.settings);
            }
            Err(e) => ui.set_error(explain(&e, true).into()),
        }
    });

    let rx = Rc::new(rx);
    let (st, r) = (settings.clone(), rx.clone());
    let w = ui.as_weak();
    ui.on_choose_lang(move |l| {
        let ui = w.unwrap();
        if let Ok(s) = r.try_recv() {
            *st.borrow_mut() = s;
        }
        st.borrow_mut().lang = l.to_string();
        ui.global::<Tr>().set_ja(l == "ja");
        ui.set_step("keymap".into());
    });
    let (w, st) = (ui.as_weak(), settings.clone());
    ui.on_choose_keymap(move |k| {
        let ui = w.unwrap();
        st.borrow_mut().keymap = k.to_string();
        let s = st.borrow().clone();
        ui.set_step(if ui.get_removable() { "mode" } else { "newpin" }.into());
        background(w.clone(), move || unit(Request::SetSettings { settings: s }, SHORT), |ui, r| {
            if let Err(e) = r {
                ui.set_error(explain(&e, ja(&ui)).into());
            }
        });
    });

    let (w, ds) = (ui.as_weak(), disks.clone());
    ui.on_choose_mode(move |m| {
        let ui = w.unwrap();
        match m.as_str() {
            "try" => {
                ui.set_busy(true);
                background(w.clone(), || unit(Request::Try, LONG), after_ready);
            }
            "install" => match call::<Vec<Disk>>(&Request::InstallTargets, SHORT) {
                Ok(v) => {
                    ui.set_disks(strings(v.iter().map(|d| {
                        let gb = d.size_mb as f64 / 1024.0;
                        if d.model.is_empty() { format!("{} / {gb:.1}GB", d.name) } else { format!("{} / {gb:.1}GB / {}", d.name, d.model) }
                    })));
                    *ds.borrow_mut() = v;
                    ui.set_step("disk".into());
                }
                Err(e) => ui.set_error(explain(&e, ja(&ui)).into()),
            },
            _ => ui.set_step("newpin".into()),
        }
    });

    let (w, ds) = (ui.as_weak(), disks.clone());
    ui.on_install(move |i| {
        let ui = w.unwrap();
        let Some(d) = ds.borrow().get(i.max(0) as usize).cloned() else { return };
        ui.set_error("".into());
        ui.set_busy(true);
        ui.set_progress(0.0);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d2 = done.clone();
        watch(w.clone(), 1, move |ui, s| {
            if let Some(p) = s.progress {
                ui.set_progress(p as f32 / 100.0);
            }
            !d2.load(std::sync::atomic::Ordering::Relaxed)
        });
        background(w.clone(), move || {
            let r = unit(Request::Install { disk: d.name }, INSTALL);
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            r
        }, |ui, r| {
            ui.set_busy(false);
            ui.set_progress(-1.0);
            match r {
                Ok(()) => ui.set_step("installed".into()),
                Err(e) => ui.set_error(explain(&e, ja(&ui)).into()),
            }
        });
    });

    let w = ui.as_weak();
    ui.on_set_pin(move |a, b| {
        let ui = w.unwrap();
        let bad = if a != b { Some("pin_mismatch") } else if !valid_pin(&a) { Some("weak_pin") } else { None };
        if let Some(e) = bad {
            ui.set_error(explain(e, ja(&ui)).into());
            return;
        }
        ui.set_error("".into());
        ui.set_busy(true);
        let pin = a.to_string();
        background(w.clone(), move || unit(Request::Setup { pin }, LONG), after_ready);
    });

    let w = ui.as_weak();
    ui.on_unlock(move |p| {
        let ui = w.unwrap();
        ui.set_error("".into());
        ui.set_busy(true);
        let pin = p.to_string();
        background(w.clone(), move || unit(Request::Unlock { pin }, LONG), |ui, r| {
            ui.set_busy(false);
            match r {
                Ok(()) => drop(slint::quit_event_loop()),
                Err(e) => ui.set_error(explain(&e, ja(&ui)).into()),
            }
        });
    });

    let w = ui.as_weak();
    ui.on_wifi_rescan(move || scan(w.clone()));
    let w = ui.as_weak();
    ui.on_wifi_connect(move |s, p| {
        let ui = w.unwrap();
        ui.set_error("".into());
        ui.set_busy(true);
        let (ssid, passphrase) = (s.to_string(), (!p.is_empty()).then(|| p.to_string()));
        background(w.clone(), move || unit(Request::WifiConnect { ssid, passphrase }, LONG), |ui, r| {
            ui.set_busy(false);
            match r {
                Ok(()) => drop(slint::quit_event_loop()),
                Err(e) => ui.set_error(explain(&e, ja(&ui)).into()),
            }
        });
    });
    let w = ui.as_weak();
    ui.on_wifi_forget(move |s| {
        let _ = unit(Request::WifiForget { ssid: s.to_string() }, SHORT);
        scan(w.clone());
    });
    ui.on_finish(|| drop(slint::quit_event_loop()));
    ui.on_power(|k| power(&k));
    ui.run()
}

fn after_ready(ui: Greeter, r: Result<(), String>) {
    ui.set_busy(false);
    if let Err(e) = r {
        ui.set_error(explain(&e, ja(&ui)).into());
        return;
    }
    // 有線でつながっていれば、Wi-Fiの設定は聞かない
    if matches!(call::<Status>(&Request::Status, SHORT), Ok(s) if s.online) {
        let _ = slint::quit_event_loop();
        return;
    }
    ui.set_step("wifi".into());
    scan(ui.as_weak());
}

fn scan(w: Weak<Greeter>) {
    let ui = w.unwrap();
    ui.set_busy(true);
    background(w, || {
        // 起動直後はWi-Fiの準備が間に合わないことがある
        let mut r = Err(String::new());
        for _ in 0..5 {
            r = call::<Vec<WifiNetwork>>(&Request::WifiScan, LONG);
            if r.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        r
    }, |ui, r| {
        ui.set_busy(false);
        match r {
            Ok(v) => ui.set_networks(rows(v)),
            Err(e) => ui.set_error(explain(&e, ja(&ui)).into()),
        }
    });
}

// ---- 設定画面 ----

const LOCKS: [u16; 4] = [5, 10, 30, 0];

/// 時刻の選択肢の間隔(分)
const STEP: u16 = 15;
const AFTER: [AfterHours; 3] = [AfterHours::Screen, AfterHours::Sleep, AfterHours::Off];

fn show_weeks(ui: &SettingsWindow, w: &[u8; 7]) {
    let flags = |f: &dyn Fn(usize) -> bool, n: usize| ModelRc::new(VecModel::from((0..n).map(f).collect::<Vec<_>>()));
    ui.set_sched_cells(flags(&|i| w[i % 7] >> (i / 7) & 1 == 1, 35));
    show_days(ui, w);
}

fn show_days(ui: &SettingsWindow, w: &[u8; 7]) {
    let (all, some) = (ui.get_sched_all(), ui.get_sched_some());
    for (i, w) in w.iter().enumerate() {
        all.set_row_data(i, *w == EVERY);
        some.set_row_data(i, *w != 0);
    }
}

fn read_weeks(ui: &SettingsWindow) -> [u8; 7] {
    let mut w = [0; 7];
    for (i, on) in ui.get_sched_cells().iter().enumerate().take(35) {
        w[i % 7] |= (on as u8) << (i / 7);
    }
    w
}

fn show_schedule(ui: &SettingsWindow, s: &Schedule) {
    let name = |unit: &'static str, n: u16| strings((1..=n).map(|i| format!("{i}{unit}")).collect::<Vec<_>>());
    let (m, d) = if ja(ui) { ("月", "日") } else { ("", "") };
    ui.set_months(name(m, 12));
    ui.set_month_days(name(d, 31));
    ui.set_times(strings((0..=1440 / STEP).map(|i| format!("{}:{:02}", i * STEP / 60, i * STEP % 60)).collect::<Vec<_>>()));
    ui.set_sched_on(s.enabled);
    show_weeks(ui, &s.weeks);
    ui.set_sched_weeks(s.weeks.iter().any(|w| *w != 0 && *w != EVERY));
    ui.set_sched_start((s.start / STEP) as i32);
    ui.set_sched_end((s.end / STEP) as i32);
    ui.set_sched_holidays(s.skip_holidays);
    let at = |v: u16| (v as i32 / 100 - 1, v as i32 % 100 - 1);
    ui.set_breaks(ModelRc::new(VecModel::from(
        s.breaks.iter().map(|b| (at(b.from), at(b.to))).map(|((m1, d1), (m2, d2))| BreakRow { m1, d1, m2, d2 }).collect::<Vec<_>>(),
    )));
    ui.set_sched_after(AFTER.iter().position(|a| *a == s.after).unwrap_or(0) as i32);
    show_next(ui, s);
}

fn read_schedule(ui: &SettingsWindow) -> Schedule {
    let md = |m: i32, d: i32| ((m.max(0) + 1) * 100 + d.max(0) + 1) as u16;
    Schedule {
        enabled: ui.get_sched_on(),
        weeks: read_weeks(ui),
        start: ui.get_sched_start().max(0) as u16 * STEP,
        end: ui.get_sched_end().max(0) as u16 * STEP,
        skip_holidays: ui.get_sched_holidays(),
        breaks: ui.get_breaks().iter().map(|b| Break { from: md(b.m1, b.d1), to: md(b.m2, b.d2) }).collect(),
        after: AFTER[(ui.get_sched_after().max(0) as usize).min(AFTER.len() - 1)],
    }
}

/// 設定が思いどおりか確かめられるよう、次に始まる日時を示す。
fn show_next(ui: &SettingsWindow, s: &Schedule) {
    let j = ja(ui);
    let text = match now().and_then(|n| s.next_start(&n)) {
        Some((t, _)) => {
            let w = t.weekday() as usize;
            let (h, m) = (s.start / 60, s.start % 60);
            if j {
                format!("次の開始: {}年{}月{}日({}) {h}:{m:02}", t.y, t.m, t.d, ["月", "火", "水", "木", "金", "土", "日"][w])
            } else {
                format!("Next start: {} {}-{:02}-{:02} {h}:{m:02}", ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][w], t.y, t.m, t.d)
            }
        }
        None if j => "1年以内に始まる日がありません。".into(),
        None => "No start within a year.".into(),
    };
    ui.set_sched_next(text.into());
}

fn say(ui: &SettingsWindow, r: Result<&str, String>) {
    let j = ja(ui);
    ui.set_message_bad(r.is_err());
    ui.set_message(match r {
        Ok(m) => m.into(),
        Err(e) => {
            ui.set_message_bad(e != "up_to_date");
            explain(&e, j).into()
        }
    });
}

fn settings_window(page: &str) -> Result<(), slint::PlatformError> {
    let ui = SettingsWindow::new()?;
    let st = wait_status();
    let s = st.as_ref().map(|s| s.settings.clone()).unwrap_or_default();
    ui.global::<Tr>().set_ja(s.lang == "ja");
    ui.set_page(page.into());

    let tz: Vec<String> = call(&Request::Timezones, SHORT).unwrap_or_else(|_| vec![s.timezone.clone()]);
    let cards: Vec<AudioCard> = call(&Request::AudioCards, SHORT).unwrap_or_default();
    let pos = |i: Option<usize>| i.map_or(0, |i| i as i32);
    ui.set_timezones(strings(tz.clone()));
    ui.set_tz_index(tz.iter().position(|t| *t == s.timezone).map_or(-1, |i| i as i32));
    ui.set_cards(strings(cards.iter().map(|c| c.name.clone())));
    ui.set_card_index(pos(cards.iter().position(|c| c.id == s.audio_card)));
    ui.set_lang_index(pos(LANGS.iter().position(|l| *l == s.lang)));
    ui.set_keymap_index(pos(KEYMAPS.iter().position(|k| *k == s.keymap)));
    ui.set_scale_index(pos(SCALES.iter().position(|x| *x == s.scale)));
    ui.set_lock_index(pos(LOCKS.iter().position(|x| *x == s.autolock_min)));
    show_schedule(&ui, &s.schedule);
    ui.set_volume(s.volume as f32);
    ui.set_bluetooth(s.bluetooth);
    match &st {
        Ok(st) => show_status(&ui, st),
        Err(e) => say(&ui, Err(e.clone())),
    }
    if let Ok(Status { brightness: Some(b), .. }) = &st {
        ui.set_brightness(*b as f32);
    }

    let current = Rc::new(RefCell::new(s));
    let w = ui.as_weak();
    ui.on_save(move || {
        let ui = w.unwrap();
        let mut n = current.borrow().clone();
        let at = |i: i32| i.max(0) as usize;
        n.lang = LANGS[at(ui.get_lang_index()).min(LANGS.len() - 1)].into();
        n.keymap = KEYMAPS[at(ui.get_keymap_index()).min(KEYMAPS.len() - 1)].into();
        n.scale = SCALES[at(ui.get_scale_index()).min(SCALES.len() - 1)];
        n.autolock_min = LOCKS[at(ui.get_lock_index()).min(LOCKS.len() - 1)];
        n.volume = ui.get_volume().clamp(0.0, 100.0).round() as u8;
        n.bluetooth = ui.get_bluetooth();
        if let Some(t) = usize::try_from(ui.get_tz_index()).ok().and_then(|i| tz.get(i)) {
            n.timezone = t.clone();
        }
        if let Some(c) = cards.get(at(ui.get_card_index())) {
            n.audio_card = c.id.clone();
        }
        n.schedule = read_schedule(&ui);
        show_days(&ui, &n.schedule.weeks);
        if n == *current.borrow() {
            return;
        }
        if n.schedule.validate().is_err() {
            return say(&ui, Err("bad_schedule".into()));
        }
        show_next(&ui, &n.schedule);
        *current.borrow_mut() = n.clone();
        ui.global::<Tr>().set_ja(n.lang == "ja");
        background(w.clone(), move || unit(Request::SetSettings { settings: n }, LONG), |ui, r| {
            let ok = if ja(&ui) { "保存しました。" } else { "Saved." };
            say(&ui, r.map(|_| ok));
        });
    });

    let w = ui.as_weak();
    ui.on_toggle_day(move |d| {
        let ui = w.unwrap();
        let mut v = read_weeks(&ui);
        let Some(x) = v.get_mut(d.max(0) as usize) else { return };
        *x = if *x == EVERY { 0 } else { EVERY };
        show_weeks(&ui, &v);
        ui.invoke_save();
    });
    let w = ui.as_weak();
    ui.on_add_break(move || {
        let ui = w.unwrap();
        let mut v: Vec<BreakRow> = ui.get_breaks().iter().collect();
        v.push(BreakRow { m1: 11, d1: 30, m2: 0, d2: 2 });
        ui.set_breaks(ModelRc::new(VecModel::from(v)));
        ui.invoke_save();
    });
    let w = ui.as_weak();
    ui.on_remove_break(move |i| {
        let ui = w.unwrap();
        let v: Vec<BreakRow> = ui.get_breaks().iter().enumerate().filter(|(k, _)| *k as i32 != i).map(|(_, b)| b).collect();
        ui.set_breaks(ModelRc::new(VecModel::from(v)));
        ui.invoke_save();
    });
    let w = ui.as_weak();
    ui.on_open_page(move |p| if p == "wifi" { s_scan(w.clone()) });
    let w = ui.as_weak();
    ui.on_wifi_rescan(move || s_scan(w.clone()));
    let w = ui.as_weak();
    ui.on_wifi_connect(move |s, p| {
        let (ssid, passphrase) = (s.to_string(), (!p.is_empty()).then(|| p.to_string()));
        work(&w, Request::WifiConnect { ssid, passphrase }, "接続しました。", "Connected.", s_scan);
    });
    let w = ui.as_weak();
    ui.on_wifi_forget(move |s| work(&w, Request::WifiForget { ssid: s.to_string() }, "接続情報を消しました。", "Forgotten.", s_scan));
    let w = ui.as_weak();
    ui.on_bt_scan(move || bt_scan(w.clone()));
    let w = ui.as_weak();
    ui.on_bt_pair(move |a| work(&w, Request::BtPair { address: a.to_string() }, "接続しました。", "Connected.", bt_scan));
    let w = ui.as_weak();
    ui.on_bt_remove(move |a| work(&w, Request::BtRemove { address: a.to_string() }, "削除しました。", "Removed.", bt_scan));
    let w = ui.as_weak();
    ui.on_set_brightness(move |v| {
        if let Err(e) = unit(Request::SetBrightness { percent: v.clamp(5.0, 100.0) as u8 }, SHORT) {
            say(&w.unwrap(), Err(e));
        }
    });
    let w = ui.as_weak();
    ui.on_change_pin(move |o, a, b| {
        let bad = if a != b { Some("pin_mismatch") } else if !valid_pin(&a) { Some("weak_pin") } else { None };
        match bad {
            Some(e) => say(&w.unwrap(), Err(e.into())),
            None => work(&w, Request::ChangePin { old: o.to_string(), new: a.to_string() }, "PINを変更しました。", "PIN changed.", |_| ()),
        }
    });
    let w = ui.as_weak();
    ui.on_reset(move |p| work(&w, Request::FactoryReset { pin: p.to_string() }, "消去しました。再起動します。", "Erased. Restarting.", |_| ()));
    let w = ui.as_weak();
    ui.on_update(move || {
        let ui = w.unwrap();
        ui.set_busy(true);
        ui.set_message_bad(false);
        ui.set_message(if ja(&ui) { "更新を確認しています…" } else { "Checking for updates…" }.into());
        background(w.clone(), || unit(Request::UpdateApply, INSTALL), |ui, r| {
            ui.set_busy(false);
            let ok = if ja(&ui) { "更新の準備ができました。再起動してください。" } else { "The update is ready. Restart the device." };
            say(&ui, r.map(|_| ok));
        });
    });
    let w = ui.as_weak();
    ui.on_eject(move || work(&w, Request::UsbEject, "USBメモリを抜いてかまいません。", "You can remove the USB drive.", |_| ()));
    ui.on_lock(|| {
        lock_screen();
        let _ = slint::quit_event_loop();
    });
    ui.on_power(|k| power(&k));

    if page == "wifi" {
        s_scan(ui.as_weak());
    }
    watch(ui.as_weak(), 2, |ui, st| {
        show_status(ui, &st);
        true
    });
    ui.run()
}

fn show_status(ui: &SettingsWindow, st: &Status) {
    ui.set_ephemeral(st.ephemeral);
    ui.set_removable(st.removable);
    ui.set_wired(st.wired);
    ui.set_usb(st.usb);
    ui.set_wakes(st.wakes);
    ui.set_version(st.version.clone().into());
    ui.set_memory(format!("{} / {} MB", st.mem_total_mb.saturating_sub(st.mem_available_mb), st.mem_total_mb).into());
    ui.set_disk(st.disk_free_mb.map(|m| format!("{:.1} GB", m as f64 / 1024.0)).unwrap_or_default().into());
    ui.set_update_ready(st.update_ready.clone().unwrap_or_default().into());
    ui.set_progress(st.progress.map_or(-1.0, |p| p as f32 / 100.0));
    ui.set_passkey(st.bt_passkey.clone().unwrap_or_default().into());
}

fn work(w: &Weak<SettingsWindow>, req: Request, ok_ja: &'static str, ok_en: &'static str, then: fn(Weak<SettingsWindow>)) {
    let ui = w.unwrap();
    ui.set_busy(true);
    ui.set_message("".into());
    background(w.clone(), move || unit(req, LONG), move |ui, r| {
        ui.set_busy(false);
        let good = r.is_ok();
        say(&ui, r.map(|_| if ja(&ui) { ok_ja } else { ok_en }));
        if good {
            then(ui.as_weak());
        }
    });
}

fn s_scan(w: Weak<SettingsWindow>) {
    let ui = w.unwrap();
    ui.set_busy(true);
    background(w, || call::<Vec<WifiNetwork>>(&Request::WifiScan, LONG), |ui, r| {
        ui.set_busy(false);
        match r {
            Ok(v) => ui.set_networks(rows(v)),
            Err(e) => say(&ui, Err(e)),
        }
    });
}

fn bt_scan(w: Weak<SettingsWindow>) {
    let ui = w.unwrap();
    ui.set_busy(true);
    background(w, || call::<Vec<BtDevice>>(&Request::BtScan, LONG), |ui, r| {
        ui.set_busy(false);
        match r {
            Ok(v) => ui.set_devices(ModelRc::new(VecModel::from(
                v.into_iter()
                    .map(|d| BtRow { address: d.address.into(), name: d.name.into(), paired: d.paired, connected: d.connected })
                    .collect::<Vec<_>>(),
            ))),
            Err(e) => say(&ui, Err(e)),
        }
    });
}

fn main() -> ExitCode {
    let args = args();
    let r = match args.get(1).map(String::as_str) {
        Some("greeter") => greeter(),
        Some("settings") => settings_window(args.get(2).map_or("wifi", String::as_str)),
        _ => {
            eprintln!("usage: koeda-ui greeter | settings [page]");
            return ExitCode::from(2);
        }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn errors_are_translated() {
        assert!(super::explain("wait:12", true).contains("12"));
        assert!(super::explain("wrong_pin", false).contains("PIN"));
        assert!(super::explain("strange", true).contains("strange"));
    }
}
