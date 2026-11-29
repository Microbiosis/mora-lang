//! Windows 后端：公开 Winsock2 `WSAPoll` + loopback UDP 唤醒对。
//!
//! `WSAPoll` 是 level-triggered，因此每一轮只把「当前被等待」的 socket 放进数组：
//! 没有等待者的 socket 根本不在集合里，不会自旋。事件交付后该 socket 自然退出下一轮集合。

use std::net::UdpSocket;
use std::os::windows::io::AsRawSocket;
use std::sync::Arc;

use super::Poller;
use crate::error::{MoraError, MoraResult};

const POLLRDNORM: i16 = 0x0100;
const POLLWRNORM: i16 = 0x0010;
const POLLERR: i16 = 0x0001;
const POLLHUP: i16 = 0x0002;

#[repr(C)]
struct WsaPollFd {
    fd: usize,
    events: i16,
    revents: i16,
}

unsafe extern "system" {
    fn WSAPoll(fds: *mut WsaPollFd, nfds: u32, timeout: i32) -> i32;
}

pub(super) struct Backend {
    wake_tx: UdpSocket,
    wake_rx: UdpSocket,
}

impl Backend {
    pub(super) fn new() -> MoraResult<Self> {
        let rx = UdpSocket::bind("127.0.0.1:0")
            .map_err(|e| MoraError::Io(format!("io-reactor wake socket bind failed: {e}")))?;
        let tx = UdpSocket::bind("127.0.0.1:0")
            .map_err(|e| MoraError::Io(format!("io-reactor wake socket bind failed: {e}")))?;
        let rx_addr = rx
            .local_addr()
            .map_err(|e| MoraError::Io(format!("io-reactor wake addr failed: {e}")))?;
        let tx_addr = tx
            .local_addr()
            .map_err(|e| MoraError::Io(format!("io-reactor wake addr failed: {e}")))?;
        rx.connect(tx_addr)
            .map_err(|e| MoraError::Io(format!("io-reactor wake connect failed: {e}")))?;
        tx.connect(rx_addr)
            .map_err(|e| MoraError::Io(format!("io-reactor wake connect failed: {e}")))?;
        rx.set_nonblocking(true)
            .map_err(|e| MoraError::Io(format!("io-reactor wake nonblocking failed: {e}")))?;
        tx.set_nonblocking(true)
            .map_err(|e| MoraError::Io(format!("io-reactor wake nonblocking failed: {e}")))?;
        Ok(Self {
            wake_tx: tx,
            wake_rx: rx,
        })
    }

    pub(super) fn poke(&self) {
        let _ = self.wake_tx.send(&[0u8]);
    }

    pub(super) fn run(self: &Arc<Self>, poller: &Arc<Poller>) {
        let mut scratch = [0u8; 64];
        loop {
            let snapshot = poller.snapshot();
            let mut fds: Vec<WsaPollFd> = Vec::with_capacity(snapshot.len() + 1);
            fds.push(WsaPollFd {
                fd: self.wake_rx.as_raw_socket() as usize,
                events: POLLRDNORM,
                revents: 0,
            });
            for (_, handle, want_read, want_write) in &snapshot {
                let mut events = 0i16;
                if *want_read {
                    events |= POLLRDNORM;
                }
                if *want_write {
                    events |= POLLWRNORM;
                }
                fds.push(WsaPollFd {
                    fd: handle.0 as usize,
                    events,
                    revents: 0,
                });
            }
            // SAFETY: 数组元素按 Winsock 的 WSAPOLLFD 布局构造，长度与指针一致。
            let n = unsafe { WSAPoll(fds.as_mut_ptr(), fds.len() as u32, -1) };
            if n <= 0 {
                continue;
            }
            if fds[0].revents != 0 {
                while self.wake_rx.recv(&mut scratch).is_ok() {}
            }
            for (idx, (token, _, want_read, want_write)) in snapshot.iter().enumerate() {
                let revents = fds[idx + 1].revents;
                if revents == 0 {
                    continue;
                }
                let err = revents & (POLLERR | POLLHUP) != 0;
                let readable = err || (*want_read && revents & POLLRDNORM != 0);
                let writable = err || (*want_write && revents & POLLWRNORM != 0);
                poller.dispatch(*token, readable, writable);
            }
        }
    }
}

pub(super) fn start(backend: Arc<Backend>, poller: std::sync::Weak<Poller>) -> MoraResult<()> {
    std::thread::Builder::new()
        .name("mora-io-reactor".to_string())
        .spawn(move || {
            if let Some(p) = poller.upgrade() {
                backend.run(&p);
            }
        })
        .map(|_| ())
        .map_err(|e| MoraError::Io(format!("failed to spawn io-reactor: {e}")))
}
