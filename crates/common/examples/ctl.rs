//! 試験用。標準入力のJSONをkoedadへ送り、応答を表示する(配布するイメージには入れない)。
use std::io::{Read, Write};
fn main() {
    let mut req = String::new();
    std::io::stdin().read_to_string(&mut req).unwrap();
    let mut s = std::os::unix::net::UnixStream::connect(koeda_common::SOCKET).unwrap();
    s.write_all(req.trim_end().as_bytes()).unwrap();
    s.write_all(b"\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    println!("{}", out.trim_end());
}
