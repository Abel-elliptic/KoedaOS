//! ブラウザ専用のWayland接続口。画面の撮影や他の窓への入力など、強い権限の機能が使えない。
use crate::Panel;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use wayland_client::QueueHandle;
use wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1;

const PATH: &str = "/run/koeda-web/wayland-0";

pub fn open(m: &WpSecurityContextManagerV1, qh: &QueueHandle<Panel>) -> std::io::Result<OwnedFd> {
    let _ = std::fs::remove_file(PATH);
    let l = UnixListener::bind(PATH)?;
    // 親ディレクトリがwebグループ専用なので、ほかの利用者は届かない
    std::fs::set_permissions(PATH, std::fs::Permissions::from_mode(0o660))?;
    let (close, keep) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    let ctx = m.create_listener(l.as_fd(), close.as_fd(), qh, ());
    ctx.set_sandbox_engine("org.koedaos".into());
    ctx.set_app_id("browser".into());
    ctx.set_instance_id("browser".into());
    ctx.commit();
    ctx.destroy();
    Ok(keep)
}
