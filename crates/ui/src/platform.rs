//! 端末での動作。裏の処理はスレッドで行い、koedadにはソケットで頼む。
pub use koeda_common::call;
pub use koeda_common::schedule::now;
use koeda_common::{Request, Status};
use slint::{ComponentHandle, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 裏で処理し、結果を画面のスレッドへ返す。
pub fn background<C, T>(w: Weak<C>, work: impl FnOnce() -> Result<T, String> + Send + 'static, done: impl FnOnce(C, Result<T, String>) + Send + 'static)
where
    C: ComponentHandle + 'static,
    T: Send + 'static,
{
    std::thread::spawn(move || {
        let r = work();
        let _ = w.upgrade_in_event_loop(move |c| done(c, r));
    });
}

/// 決まった間隔で状態を渡す。falseが返るか、画面が閉じたら終わる。
pub fn watch<C: ComponentHandle + 'static>(w: Weak<C>, secs: u64, f: impl Fn(&C, Status) -> bool + Send + Sync + 'static) {
    let f = std::sync::Arc::new(f);
    let go = std::sync::Arc::new(AtomicBool::new(true));
    std::thread::spawn(move || {
        while go.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(secs));
            let Ok(s) = call::<Status>(&Request::Status, Duration::from_secs(10)) else { continue };
            let (f, g) = (f.clone(), go.clone());
            if w.upgrade_in_event_loop(move |c| if !f(&c, s) { g.store(false, Ordering::Relaxed) }).is_err() {
                return;
            }
        }
    });
}

pub fn wallpaper() -> Option<slint::Image> {
    slint::Image::load_from_path(std::path::Path::new("/usr/share/koeda/wallpaper.jpg")).ok()
}

pub fn lock_screen() {
    let _ = std::process::Command::new("/usr/bin/koeda-panel").arg("lock").spawn();
}

pub fn args() -> Vec<String> {
    std::env::args().collect()
}
