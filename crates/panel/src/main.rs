//! 画面下の細いバー。時計と状態を示し、設定画面を開く。
//! あわせて、ブラウザ専用に権限を絞ったWayland接続口を用意する。
mod draw;
mod sandbox;

use draw::{Canvas, Font};
use koeda_common::{call, Phase, Request, Status};
use rustix::event::{poll, PollFd, PollFlags};
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use wayland_client::protocol::{wl_buffer, wl_compositor, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{delegate_noop, globals::GlobalListContents, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::security_context::v1::client::{wp_security_context_manager_v1, wp_security_context_v1};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

const HEIGHT: u32 = 30;
const BTN_LEFT: u32 = 0x110;
const TICK: Duration = Duration::from_secs(5);

struct Panel {
    shm: wl_shm::WlShm,
    surface: wl_surface::WlSurface,
    qh: QueueHandle<Panel>,
    font: Font,
    size: (u32, u32),
    scale: u32,
    configured: bool,
    dirty: bool,
    closed: bool,
    pointer: Option<wl_pointer::WlPointer>,
    x: f64,
    /// クリックできる範囲と、開く設定ページ
    zones: Vec<(f32, f32, &'static str)>,
    status: Option<Status>,
    clock: String,
    settings: Option<Child>,
}

impl Panel {
    fn draw(&mut self) {
        if !self.configured || self.size.0 == 0 {
            return;
        }
        self.dirty = false;
        let (w, h) = (self.size.0 * self.scale, self.size.1 * self.scale);
        let mut c = Canvas::new(w, h, 0x1b1b1b);
        let s = self.scale as f32;
        let (px, pad) = (14.0 * s, 14.0 * s);
        self.zones.clear();
        let ja = self.status.as_ref().is_none_or(|s| s.settings.lang == "ja");
        let t = |j: &'static str, e: &'static str| if ja { j } else { e };

        let mut left: Vec<(String, &'static str, u32)> = vec![(t("設定", "Settings").into(), "screen", 0xffffff)];
        let mut right: Vec<(String, &'static str, u32)> = vec![(t("電源", "Power").into(), "power", 0xffffff), (self.clock.clone(), "region", 0xffffff)];
        if let Some(st) = &self.status {
            if let Some(b) = st.battery {
                let color = if b <= 15 && !st.charging { 0xffb4a8 } else { 0xffffff };
                right.push((format!("{}{b}%", if st.charging { t("充電中 ", "Charging ") } else { t("電池 ", "Battery ") }), "about", color));
            }
            right.push((format!("{}{}", t("音量 ", "Vol "), st.settings.volume), "screen", 0xffffff));
            right.push(match (&st.ssid, st.online, st.wired) {
                (_, true, true) => (t("有線接続", "Wired").into(), "wifi", 0xffffff),
                (Some(n), true, _) => (n.chars().take(20).collect(), "wifi", 0xffffff),
                (None, true, _) => (t("接続中", "Online").into(), "wifi", 0xffffff),
                _ => (t("未接続", "Offline").into(), "wifi", 0xffb4a8),
            });
            if st.usb {
                left.push((t("USBを取り外す", "Eject USB").into(), "about", 0xffffff));
            }
            if st.update_ready.is_some() {
                left.push((t("更新あり: 再起動で反映", "Update ready: restart").into(), "about", 0xa8e6bf));
            }
            if st.ephemeral {
                left.push((t("お試し中(保存されません)", "Trial (nothing is saved)").into(), "about", 0xffe08a));
            }
        }
        let base = self.font.baseline(px, h as f32);
        let mut x = 0.0;
        for (text, page, color) in left {
            let tw = self.font.width(&text, px);
            self.font.draw(&mut c, &text, px, x + pad, base, color);
            self.zones.push((x / s, (x + tw + pad * 2.0) / s, page));
            x += tw + pad * 2.0;
        }
        let mut r = w as f32;
        for (text, page, color) in right {
            let tw = self.font.width(&text, px);
            let start = r - tw - pad * 2.0;
            if start < x {
                break; // 狭い画面では、重ねずに省く
            }
            self.font.draw(&mut c, &text, px, start + pad, base, color);
            self.zones.push((start / s, r / s, page));
            r = start;
        }
        if let Err(e) = self.present(&c) {
            eprintln!("draw: {e}");
        }
    }

    fn present(&self, c: &Canvas) -> std::io::Result<()> {
        let fd = rustix::fs::memfd_create("koeda-panel", rustix::fs::MemfdFlags::CLOEXEC)?;
        let mut f = std::fs::File::from(fd);
        f.write_all(c.bytes())?;
        let (w, h) = (c.w as i32, c.h as i32);
        let pool = self.shm.create_pool(f.as_fd(), w * h * 4, &self.qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, &self.qh, ());
        pool.destroy();
        self.surface.set_buffer_scale(self.scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, w, h);
        self.surface.commit();
        Ok(())
    }

    fn click(&mut self) {
        let Some((_, _, page)) = self.zones.iter().find(|(a, b, _)| (self.x as f32) >= *a && (self.x as f32) < *b).copied() else { return };
        // 開いている設定画面があれば閉じて、選んだページで開き直す
        if let Some(mut c) = self.settings.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.settings = Command::new("/usr/bin/koeda-ui").args(["settings", page]).spawn().ok();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Panel {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_surface::WlSurface, ()> for Panel {
    fn event(p: &mut Self, _: &wl_surface::WlSurface, e: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_surface::Event::PreferredBufferScale { factor } = e {
            let f = factor.clamp(1, 4) as u32;
            if f != p.scale {
                p.scale = f;
                p.dirty = true;
            }
        }
    }
}
impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Panel {
    fn event(p: &mut Self, s: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, e: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                s.ack_configure(serial);
                p.size = (width.min(16384), if height == 0 { HEIGHT } else { height.min(256) });
                p.configured = true;
                p.dirty = true;
            }
            zwlr_layer_surface_v1::Event::Closed => p.closed = true,
            _ => {}
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for Panel {
    fn event(p: &mut Self, s: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e {
            if c.contains(wl_seat::Capability::Pointer) {
                p.pointer.get_or_insert_with(|| s.get_pointer(qh, ()));
            } else if let Some(old) = p.pointer.take() {
                old.release();
            }
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Panel {
    fn event(p: &mut Self, _: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            wl_pointer::Event::Enter { surface_x, .. } | wl_pointer::Event::Motion { surface_x, .. } => p.x = surface_x,
            wl_pointer::Event::Button { button: BTN_LEFT, state: WEnum::Value(wl_pointer::ButtonState::Released), .. } => p.click(),
            _ => {}
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, ()> for Panel {
    fn event(_: &mut Self, b: &wl_buffer::WlBuffer, e: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = e {
            b.destroy();
        }
    }
}
delegate_noop!(Panel: ignore wl_compositor::WlCompositor);
delegate_noop!(Panel: ignore wl_shm::WlShm);
delegate_noop!(Panel: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Panel: ignore wl_region::WlRegion);
delegate_noop!(Panel: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Panel: ignore wp_security_context_manager_v1::WpSecurityContextManagerV1);
delegate_noop!(Panel: ignore wp_security_context_v1::WpSecurityContextV1);

/// dateコマンドを使い、時間帯の変更に追従する。
fn clock(ja: bool) -> String {
    let (loc, fmt) = if ja { ("ja_JP.UTF-8", "+%-m月%-d日(%a) %H:%M") } else { ("en_US.UTF-8", "+%a %b %-d %H:%M") };
    Command::new("/usr/bin/date")
        .arg(fmt)
        .env("LC_ALL", loc)
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn apply_scale(percent: u16) {
    let Ok(o) = Command::new("/usr/bin/wlr-randr").output() else { return };
    let scale = format!("{:.2}", percent as f32 / 100.0);
    for name in String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.starts_with(' ')).filter_map(|l| l.split(' ').next()) {
        let _ = Command::new("/usr/bin/wlr-randr").args(["--output", name, "--scale", &scale]).status();
    }
}

/// 無操作での画面消灯とロック。設定が変わるたびに起動し直す。
fn idle(minutes: u16, ephemeral: bool) -> Option<Child> {
    let mut c = Command::new("/usr/bin/swayidle");
    c.arg("-w");
    let off = "/usr/bin/wlopm --off '*'";
    let on = "/usr/bin/wlopm --on '*'";
    let secs = if minutes == 0 { 900 } else { minutes as u32 * 60 };
    if minutes != 0 && !ephemeral {
        c.args(["timeout", &secs.to_string(), "/usr/bin/koeda-panel lock"]);
    }
    c.args(["timeout", &(secs + 10).to_string(), off, "resume", on]);
    if !ephemeral {
        c.args(["before-sleep", "/usr/bin/koeda-panel lock"]);
    }
    c.spawn().ok()
}

fn lock() -> ExitCode {
    match call::<Status>(&Request::Status, Duration::from_secs(5)) {
        // PINがないお試し中にロックすると開けられなくなる
        Ok(s) if s.phase == Phase::Ready && !s.ephemeral => {
            let e = Command::new("/usr/bin/swaylock").args(["-f", "-C", "/etc/swaylock/config"]).exec();
            eprintln!("swaylock: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

/// PAMから呼ばれ、標準入力のPINをkoedadに照合させる。
fn verify_pin() -> ExitCode {
    let mut b = vec![];
    if std::io::stdin().take(1024).read_to_end(&mut b).is_err() {
        return ExitCode::FAILURE;
    }
    while matches!(b.last(), Some(0 | b'\n')) {
        b.pop();
    }
    let Ok(pin) = String::from_utf8(b) else { return ExitCode::FAILURE };
    match call::<()>(&Request::VerifyPin { pin }, Duration::from_secs(60)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn status_thread(wake: OwnedFd) -> mpsc::Receiver<(Status, String)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        if let Ok(s) = call::<Status>(&Request::Status, Duration::from_secs(10)) {
            let c = clock(s.settings.lang == "ja");
            if tx.send((s, c)).is_err() || rustix::io::write(&wake, b"x").is_err() {
                return;
            }
        }
        std::thread::sleep(TICK);
    });
    rx
}

fn panel() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = wayland_client::globals::registry_queue_init::<Panel>(&conn)?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ())?;
    let shm = globals.bind(&qh, 1..=1, ())?;
    let _seat: wl_seat::WlSeat = globals.bind(&qh, 5..=7, ())?;
    let guard: wp_security_context_manager_v1::WpSecurityContextManagerV1 = globals.bind(&qh, 1..=1, ())?;

    let surface = compositor.create_surface(&qh, ());
    let layer = shell.get_layer_surface(&surface, None, zwlr_layer_shell_v1::Layer::Top, "koeda-panel".into(), &qh, ());
    layer.set_size(0, HEIGHT);
    layer.set_anchor(zwlr_layer_surface_v1::Anchor::Bottom | zwlr_layer_surface_v1::Anchor::Left | zwlr_layer_surface_v1::Anchor::Right);
    layer.set_exclusive_zone(HEIGHT as i32);
    surface.commit();

    // この口を閉じるまで有効。パネルが終わるとブラウザの新しい接続も止まる
    let _alive = sandbox::open(&guard, &qh)?;

    let (rd, wr) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    let rx = status_thread(wr);
    let mut p = Panel {
        shm,
        surface,
        qh,
        font: Font::load()?,
        size: (0, 0),
        scale: 1,
        configured: false,
        dirty: false,
        closed: false,
        pointer: None,
        x: 0.0,
        zones: vec![],
        status: None,
        clock: String::new(),
        settings: None,
    };
    queue.roundtrip(&mut p)?;
    call::<()>(&Request::SessionReady, Duration::from_secs(20)).map_err(|e| format!("session_ready: {e}"))?;

    let mut idle_child: Option<Child> = None;
    let mut applied: Option<(u16, u16, bool)> = None;
    while !p.closed {
        queue.dispatch_pending(&mut p)?;
        if p.dirty {
            p.draw();
        }
        conn.flush()?;
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [PollFd::new(&conn, PollFlags::IN), PollFd::new(&rd, PollFlags::IN)];
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            r => r?,
        };
        let (wl, st) = (fds[0].revents(), fds[1].revents());
        if wl.contains(PollFlags::IN) {
            guard.read()?;
        } else if wl.intersects(PollFlags::HUP | PollFlags::ERR) {
            return Err("compositor closed".into());
        }
        if st.contains(PollFlags::IN) {
            let _ = rustix::io::read(&rd, &mut [0u8; 16]);
            while let Ok((s, clock)) = rx.try_recv() {
                let now = (s.settings.scale, s.settings.autolock_min, s.ephemeral);
                if applied != Some(now) {
                    if applied.is_none_or(|a| a.0 != now.0) {
                        apply_scale(now.0);
                    }
                    if let Some(mut c) = idle_child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    idle_child = idle(now.1, now.2);
                    applied = Some(now);
                }
                p.dirty |= p.clock != clock || p.status.as_ref().is_none_or(|o| shown(o) != shown(&s));
                p.clock = clock;
                p.status = Some(s);
            }
            // 閉じられた設定画面の後始末
            if p.settings.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
                p.settings = None;
            }
        }
    }
    Ok(())
}

/// 表示に関わる部分だけを比べ、無駄な再描画を避ける。
fn shown(s: &Status) -> (bool, bool, Option<&str>, Option<u8>, bool, bool, Option<&str>, u8, &str) {
    (s.online, s.wired, s.ssid.as_deref(), s.battery, s.charging, s.usb, s.update_ready.as_deref(), s.settings.volume, &s.settings.lang)
}

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("lock") => lock(),
        Some("verify-pin") => verify_pin(),
        None => match panel() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("panel: {e}");
                ExitCode::FAILURE
            }
        },
        _ => ExitCode::from(2),
    }
}
