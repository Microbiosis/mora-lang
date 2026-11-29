//! Linux 后端：`epoll` + `eventfd`。
//!
//! 兴趣驱动：只有安装了等待者的 fd 才带事件掩码进入 epoll 集合；事件交付后立即
//! `EPOLL_CTL_DEL` 移除，因此不存在 level-triggered 自旋，也不需要 edge-trigger 排空约定。

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;

use super::Poller;
use crate::error::{MoraError, MoraResult};

const EPOLL_CTL_ADD: i32 = 1;
const EPOLL_CTL_DEL: i32 = 2;
const EPOLLIN: u32 = 0x001;
const EPOLLOUT: u32 = 0x004;
const EPOLLERR: u32 = 0x008;
const EPOLLHUP: u32 = 0x010;
const EPOLL_CLOEXEC: i32 = 0o2000000;
const EFD_CLOEXEC: i32 = 0o2000000;
const EFD_NONBLOCK: i32 = 0o4000;

// `struct epoll_event` 的 ABI 随架构而变：Linux 内核头里的 `EPOLL_PACKED` 只在
// `__x86_64__` 下定义为 `__attribute__((packed))`，即 x86_64 上 `data` 偏移 4、size 12；
// 其它架构（含 aarch64）上 `data` 按 8 字节对齐落在偏移 8、size 16。
// 写死 packed 会让 aarch64 上的事件回读错位（token 被左移 32 位）并越界写 events 缓冲区。
#[cfg_attr(target_arch = "x86_64", repr(C, packed))]
#[cfg_attr(not(target_arch = "x86_64"), repr(C))]
#[derive(Clone, Copy)]
struct EpollEvent {
    events: u32,
    data: u64,
}

/// 编译期钉住与内核一致的布局，避免将来换架构时静默回归。
const _: () = assert!(
    std::mem::size_of::<EpollEvent>() == if cfg!(target_arch = "x86_64") { 12 } else { 16 }
);

unsafe extern "C" {
    fn epoll_create1(flags: i32) -> i32;
    fn epoll_ctl(epfd: i32, op: i32, fd: i32, event: *mut EpollEvent) -> i32;
    fn epoll_wait(epfd: i32, events: *mut EpollEvent, maxevents: i32, timeout: i32) -> i32;
    fn eventfd(initval: u32, flags: i32) -> i32;
}

pub(super) struct Backend {
    epfd: OwnedFd,
    /// eventfd 以 %B%File%B% 持有，读写走 std::io，避免自行声明 libc read/write 符号。
    wake: std::fs::File,
}

impl Backend {
    pub(super) fn new() -> MoraResult<Self> {
        // SAFETY: 仅创建新的内核对象；失败时返回负 fd 并立即转成错误。
        unsafe {
            let epfd = epoll_create1(EPOLL_CLOEXEC);
            if epfd < 0 {
                return Err(MoraError::Io("epoll_create1 failed".to_string()));
            }
            let wake = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
            if wake < 0 {
                return Err(MoraError::Io("eventfd failed".to_string()));
            }
            let mut ev = EpollEvent {
                events: EPOLLIN,
                data: 0,
            };
            if epoll_ctl(epfd, EPOLL_CTL_ADD, wake, &mut ev) != 0 {
                return Err(MoraError::Io("epoll_ctl(eventfd) failed".to_string()));
            }
            Ok(Self {
                epfd: OwnedFd::from_raw_fd(epfd),
                wake: std::fs::File::from(OwnedFd::from_raw_fd(wake)),
            })
        }
    }

    pub(super) fn poke(&self) {
        use std::io::Write;
        let one = 1u64.to_ne_bytes();
        // 写失败（含计数饱和导致的 EAGAIN）不影响唤醒语义。
        let _ = (&self.wake).write_all(&one);
    }

    pub(super) fn run(self: &Arc<Self>, poller: &Arc<Poller>) {
        let mut armed: std::collections::HashMap<u64, i32> = std::collections::HashMap::new();
        let mut events = vec![EpollEvent { events: 0, data: 0 }; 256];
        loop {
            let snapshot = poller.snapshot();
            for (token, handle, want_read, want_write) in &snapshot {
                let mut flags = 0u32;
                if *want_read {
                    flags |= EPOLLIN;
                }
                if *want_write {
                    flags |= EPOLLOUT;
                }
                if flags == 0 {
                    continue;
                }
                let fd = handle.0 as i32;
                let mut ev = EpollEvent {
                    events: flags,
                    data: *token,
                };
                // SAFETY: fd 来自调用方持有的 socket；事件结构按 C 布局构造。
                unsafe {
                    if epoll_ctl(self.epfd.as_raw_fd(), EPOLL_CTL_ADD, fd, &mut ev) == 0 {
                        armed.insert(*token, fd);
                    }
                }
            }
            let stale: Vec<(u64, i32)> = armed
                .iter()
                .filter(|(t, _)| !snapshot.iter().any(|(token, ..)| token == *t))
                .map(|(t, fd)| (*t, *fd))
                .collect();
            for (token, fd) in stale {
                // SAFETY: 仅移除本线程此前成功加入的 fd。
                unsafe {
                    let mut ev = EpollEvent {
                        events: 0,
                        data: token,
                    };
                    let _ = epoll_ctl(self.epfd.as_raw_fd(), EPOLL_CTL_DEL, fd, &mut ev);
                }
                armed.remove(&token);
            }
            let n = {
                // SAFETY: 缓冲区容量与 maxevents 一致。
                unsafe {
                    epoll_wait(
                        self.epfd.as_raw_fd(),
                        events.as_mut_ptr(),
                        events.len() as i32,
                        -1,
                    )
                }
            };
            if n < 0 {
                // `epoll_wait` 出错（如 EINTR）时退避后用新快照重试：原地空转
                // 会变成热自旋，且一个事件都不再派发。
                std::thread::sleep(std::time::Duration::from_micros(200));
                continue;
            }
            if n == 0 {
                continue;
            }
            for ev in events.iter().take(n as usize) {
                let (mask, data) = (ev.events, ev.data);
                if data == 0 {
                    use std::io::Read;
                    // eventfd 非阻塞：读到 WouldBlock 即为排空完毕。
                    let mut buf = [0u8; 8];
                    while matches!((&self.wake).read(&mut buf), Ok(n) if n > 0) {}
                    continue;
                }
                let err = mask & (EPOLLERR | EPOLLHUP) != 0;
                let readable = err || mask & EPOLLIN != 0;
                let writable = err || mask & EPOLLOUT != 0;
                poller.dispatch(data, readable, writable);
                if let Some(fd) = armed.remove(&data) {
                    // SAFETY: 交付后移除兴趣，等待者重新注册才会再次进入等待集。
                    unsafe {
                        let mut ev0 = EpollEvent { events: 0, data };
                        let _ = epoll_ctl(self.epfd.as_raw_fd(), EPOLL_CTL_DEL, fd, &mut ev0);
                    }
                }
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
