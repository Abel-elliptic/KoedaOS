//! ブラウザで画面だけを試すための動作。端末と同じ画面を使い、koedadの代わりにページ側のJavaScriptが答える。
use koeda_common::schedule::{Date, Now};
use koeda_common::{parse, Request, Status};
use slint::{ComponentHandle, Weak};
use std::time::Duration;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// 要求と応答は、端末のソケットと同じJSON
    fn koeda_call(req: &str) -> String;
    fn koeda_args() -> String;
    /// 年 月 日 時 分
    fn koeda_now() -> Vec<i32>;
    /// 幅と高さ(4バイトずつ)に続けてRGBA
    fn koeda_image(name: &str) -> Vec<u8>;
    fn koeda_lock();
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn koeda_panic(text: &str);
}

pub fn call<T: serde::de::DeserializeOwned>(req: &Request, _: Duration) -> Result<T, String> {
    parse(&koeda_call(&serde_json::to_string(req).map_err(|e| e.to_string())?))
}

pub fn now() -> Option<Now> {
    let &[y, m, d, h, min] = koeda_now().as_slice() else { return None };
    Some(Now { date: Date { y, m: m as u32, d: d as u32 }, minute: (h * 60 + min) as u16 })
}

pub fn background<C, T>(w: Weak<C>, work: impl FnOnce() -> Result<T, String> + Send + 'static, done: impl FnOnce(C, Result<T, String>) + Send + 'static)
where
    C: ComponentHandle + 'static,
    T: Send + 'static,
{
    slint::Timer::single_shot(Duration::from_millis(450), move || {
        let r = work();
        if let Some(c) = w.upgrade() {
            done(c, r);
        }
    });
}

pub fn watch<C: ComponentHandle + 'static>(w: Weak<C>, secs: u64, f: impl Fn(&C, Status) -> bool + Send + Sync + 'static) {
    slint::Timer::single_shot(Duration::from_secs(secs), move || {
        let Some(c) = w.upgrade() else { return };
        if call::<Status>(&Request::Status, Duration::ZERO).map_or(true, |s| f(&c, s)) {
            watch(w, secs, f);
        }
    });
}

pub fn wallpaper() -> Option<slint::Image> {
    image("wallpaper")
}

/// ブラウザでは部品側で画像を読めないので、ページから画素の並びで受け取る。
pub fn image(name: &str) -> Option<slint::Image> {
    let b = koeda_image(name);
    let n = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let (w, h) = (n(0)?, n(4)?);
    if b.len() - 8 != w as usize * h as usize * 4 {
        return None;
    }
    Some(slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(&b[8..], w, h)))
}

pub fn lock_screen() {
    koeda_lock();
}

pub fn args() -> Vec<String> {
    std::panic::set_hook(Box::new(|i| koeda_panic(&i.to_string())));
    koeda_args().split(' ').map(str::to_string).collect()
}
