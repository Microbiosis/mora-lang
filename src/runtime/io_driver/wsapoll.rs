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
/// `POLLNVAL`：socket 无效。**取 Winsock 的值，不是 POSIX 的 0x0020**
/// （Winsock 里 0x0020 是 `POLLWRBAND`）。
const POLLNVAL: i16 = 0x0004;
/// `WSAENOTSOCK`：socket 句柄无效（winsock2.h 的 WSA 错误码，与 errno 空间不同）。
const WSAENOTSOCK: i32 = 10038;

#[repr(C)]
struct WsaPollFd {
    fd: usize,
    events: i16,
    revents: i16,
}

unsafe extern "system" {
    fn WSAPoll(fds: *mut WsaPollFd, nfds: u32, timeout: i32) -> i32;
    fn WSAGetLastError() -> i32;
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
            if n < 0 {
                // `WSAPoll` 与 `poll(2)` 不同：数组里只要有**一个**无效 socket，
                // 整次调用就失败（WSAENOTSOCK），而不是只跳过那一个。在这里原地
                // 空转 `continue` 会变成热自旋，且一个事件都不再派发 —— 进程内后续
                // 所有 IO 等待永久挂起。退避后用新快照重试：失效的注册项已被注销，
                // 下一轮快照不再包含它。
                // SAFETY: `WSAGetLastError` 无参数、无内存访问，取当前线程的最后
                // 一个 Winsock 错误码。
                let err = unsafe { WSAGetLastError() };
                let delay = if err == WSAENOTSOCK { 200 } else { 1000 };
                std::thread::sleep(std::time::Duration::from_micros(delay));
                continue;
            }
            if n == 0 {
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
                // `POLLNVAL` 表示 socket 已失效：当作错误事件唤醒等待者，让它
                // 重试系统调用并拿到真实错误，而不是无声地一直挂着。
                let err = revents & (POLLERR | POLLHUP | POLLNVAL) != 0;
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
