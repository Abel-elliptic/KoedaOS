//! 署名付きA/B更新。使っていない側に書き、次回起動で試す。
use crate::storage::{self, copy_hashed, SyncedDevice};
use crate::util::*;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use std::fs::File;
use std::io::{Read, Write};
use std::time::Duration;

const KEY: &str = "/usr/share/koeda/update.pub";
const URL: &str = "/usr/share/koeda/update.url";
const VERSION: &str = "/usr/share/koeda/version";
/// 別用途の署名を流用されないための接頭辞
const CONTEXT: &[u8] = b"koedaos-update-v1\n";
const MAX_MANIFEST: u64 = 16 * 1024;

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: String,
    pub root: Item,
    pub kernel: Item,
    pub initrd: Item,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub fn version() -> String {
    read(VERSION).unwrap_or_else(|| "0.0.0".into())
}

fn parse_version(v: &str) -> Option<[u32; 3]> {
    let mut it = v.split('.').map(|p| p.parse().ok());
    let r = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(r)
}

pub fn newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim();
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// 署名を確かめてから中身を読む。
pub fn verify(manifest: &[u8], sig_hex: &str, key_hex: &str) -> Res<Manifest> {
    let key = unhex::<32>(key_hex).and_then(|k| VerifyingKey::from_bytes(&k).ok()).ok_or("no_update_key")?;
    let sig = unhex::<64>(sig_hex).map(|s| Signature::from_bytes(&s)).ok_or("bad_signature")?;
    key.verify_strict(&[CONTEXT, manifest].concat(), &sig).ctx("bad_signature")?;
    let m: Manifest = serde_json::from_slice(manifest).ctx("bad_manifest")?;
    for i in [&m.root, &m.kernel, &m.initrd] {
        let name_ok = !i.name.starts_with('.') && i.name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
        if !name_ok || i.name.is_empty() || i.size == 0 || unhex::<32>(&i.sha256).is_none() {
            return Err("bad_manifest".into());
        }
    }
    if m.root.size > storage::SLOT_MB << 20 || m.kernel.size + m.initrd.size > 100 << 20 {
        return Err("bad_manifest".into());
    }
    Ok(m)
}

pub fn enabled() -> bool {
    read(KEY).is_some_and(|k| unhex::<32>(&k).is_some()) && read(URL).is_some_and(|u| !u.is_empty())
}

fn get(name: &str) -> Res<impl Read> {
    let base = read(URL).ok_or("no_update_key")?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(!base.starts_with("http://10.0.2.2:")) // 仮想マシンでの試験時だけ平文を許す
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into();
    let r = agent.get(format!("{}/{name}", base.trim_end_matches('/'))).call().ctx("download_failed")?;
    Ok(r.into_body().into_reader())
}

fn get_small(name: &str) -> Res<Vec<u8>> {
    let mut v = vec![];
    get(name)?.take(MAX_MANIFEST).read_to_end(&mut v).ctx("download_failed")?;
    Ok(v)
}

/// 新しい版があれば返す。
pub fn check() -> Res<Option<Manifest>> {
    if !enabled() {
        return Err("no_update_key".into());
    }
    let key = read(KEY).ok_or("no_update_key")?;
    let body = get_small("update.json")?;
    let sig = String::from_utf8(get_small("update.json.sig")?).ctx("bad_signature")?;
    let m = verify(&body, &sig, &key)?;
    Ok(newer(&m.version, &version()).then_some(m))
}

pub fn apply(m: &Manifest, mut progress: impl FnMut(u8)) -> Res<()> {
    let slot = if storage::current_slot() == 'a' { 'b' } else { 'a' };
    let dev = storage::part(&storage::boot_disk()?, storage::slot_part(slot));
    let mut out = SyncedDevice::open(&dev)?;
    let size = m.root.size;
    let got = copy_hashed(&mut get(&m.root.name)?, &mut out, size, |n| progress((n * 85 / size) as u8))?;
    out.finish()?;
    if got != m.root.sha256.to_lowercase() {
        return Err("verify_failed".into());
    }
    let f = File::open(&dev).ctx("read")?;
    nix::fcntl::posix_fadvise(&f, 0, size as i64, nix::fcntl::PosixFadviseAdvice::POSIX_FADV_DONTNEED).ctx("read")?;
    let mut f = f;
    if copy_hashed(&mut f, &mut std::io::sink(), size, |_| ())? != got {
        return Err("verify_failed".into());
    }
    progress(90);
    for (item, name) in [(&m.kernel, "vmlinuz"), (&m.initrd, "initrd.img")] {
        let mut buf = Vec::with_capacity(item.size as usize);
        if copy_hashed(&mut get(&item.name)?, &mut buf, item.size, |_| ())? != item.sha256.to_lowercase() {
            return Err("verify_failed".into());
        }
        storage::with_esp(true, |esp| {
            let dir = format!("{esp}/koeda/{slot}");
            std::fs::create_dir_all(&dir).ctx("write")?;
            // FATの空きを節約するため、使っていない側の古い版を先に消す
            let _ = std::fs::remove_file(format!("{dir}/{name}"));
            let mut f = File::create(format!("{dir}/{name}")).ctx("write")?;
            f.write_all(&buf).ctx("write")?;
            f.sync_all().ctx("write")
        })?;
    }
    storage::try_slot(slot)?;
    progress(100);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signed(body: &str) -> (String, String) {
        let sk = SigningKey::from_bytes(&[7; 32]);
        let sig = sk.sign(&[CONTEXT, body.as_bytes()].concat());
        (storage::hex(&sig.to_bytes()), storage::hex(sk.verifying_key().as_bytes()))
    }
    fn body(name: &str, size: u64) -> String {
        let h = "ab".repeat(32);
        format!(r#"{{"version":"1.2.0","root":{{"name":"{name}","size":{size},"sha256":"{h}"}},"kernel":{{"name":"k","size":1,"sha256":"{h}"}},"initrd":{{"name":"i","size":1,"sha256":"{h}"}}}}"#)
    }

    #[test]
    fn accepts_good_and_rejects_tampered() {
        let b = body("root.squashfs", 10);
        let (sig, key) = signed(&b);
        assert_eq!(verify(b.as_bytes(), &sig, &key).unwrap().version, "1.2.0");
        let t = b.replace("1.2.0", "9.9.9");
        assert_eq!(verify(t.as_bytes(), &sig, &key).unwrap_err(), "bad_signature");
        assert_eq!(verify(b.as_bytes(), "zz", &key).unwrap_err(), "bad_signature");
        assert_eq!(verify(b.as_bytes(), &sig, "").unwrap_err(), "no_update_key");
        // 接頭辞なしの署名は無効
        let sk = SigningKey::from_bytes(&[7; 32]);
        let raw = storage::hex(&sk.sign(b.as_bytes()).to_bytes());
        assert_eq!(verify(b.as_bytes(), &raw, &key).unwrap_err(), "bad_signature");
    }

    #[test]
    fn rejects_bad_names_and_sizes() {
        for b in [body("../etc/x", 10), body("", 10), body("r", 0), body("r", (storage::SLOT_MB << 20) + 1)] {
            let (sig, key) = signed(&b);
            assert_eq!(verify(b.as_bytes(), &sig, &key).unwrap_err(), "bad_manifest");
        }
    }

    #[test]
    fn no_downgrade() {
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("1.10.0", "1.9.9"));
        for v in ["1.0.0", "0.9.9", "abc", "1.0", "1.0.0.1", ""] {
            assert!(!newer(v, "1.0.0"));
        }
    }
}
