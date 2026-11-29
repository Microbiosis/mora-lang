//! macOS 后端：`kqueue` + `EVFILT_USER` 唤醒。
//!
//! 每个等待方向对应一个 kevent 过滤器，使用 `EV_ONESHOT`：交付后内核自动移除该过滤器，
//! 因此不存在 level-triggered 自旋；等待者重新注册时再次 `EV_ADD`。

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;

use super::Poller;
use crate::error::{MoraError, MoraResult};

const EV_ADD: u16 = 0x0001;
const EV_ONESHOT: u16 = 0x0010;
const EV_CLEAR: u16 = 0x0020;
const EVFILT_READ: i16 = -1;
const EVFILT_WRITE: i16 = -2;
const EVFILT_USER: i16 = -10;
const NOTE_TRIGGER: u32 = 0x0100_0000;
const WAKE_IDENT: usize = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Kevent {
    ident: usize,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: i64,
    udata: *mut std::ffi::c_void,
}

unsafe extern "C" {
    fn kqueue() -> i32;
    fn kevent(
        kq: i32,
        changelist: *const Kevent,
        nchanges: i32,
        eventlist: *mut Kevent,
        nevents: i32,
        timeout: *const std::ffi::c_void,
    ) -> i32;
}

fn ev(ident: usize, filter: i16, flags: u16, fflags: u32, data: i64) -> Kevent {
    Kevent {
        ident,
        filter,
        flags,
        fflags,
        data,
        udata: std::ptr::null_mut(),
    }
}

pub(super) struct Backend {
    kq: OwnedFd,
}

impl Backend {
    pub(super) fn new() -> MoraResult<Self> {
        // SAFETY: kqueue() 仅创建新的内核对象。
        unsafe {
            let kq = kqueue();
            if kq < 0 {
                return Err(MoraError::Io("kqueue failed".to_string()));
            }
            let backend = Self {
                kq: OwnedFd::from_raw_fd(kq),
            };
            backend.trigger_user_filter(false);
            Ok(backend)
        }
    }

    fn trigger_user_filter(&self, trigger: bool) {
        let flags = if trigger { EV_ADD } else { EV_ADD };
        let fflags = if trigger { NOTE_TRIGGER } else { 0 };
        let changelist = [ev(WAKE_IDENT, EVFILT_USER, flags, fflags, 0)];
        // SAFETY: changelist 元素按 kevent 布局构造，长度一致。
        unsafe {
            let _ = kevent(
                self.kq.as_raw_fd(),
                changelist.as_ptr(),
                changelist.len() as i32,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            );
        }
    }

    pub(super) fn poke(&self) {
        self.trigger_user_filter(true);
    }

    pub(super) fn run(self: &Arc<Self>, poller: &Arc<Poller>) {
        let mut events = [ev(0, 0, 0, 0, 0); 256];
        loop {
            let snapshot = poller.snapshot();
            let mut changes: Vec<Kevent> = Vec::with_capacity(snapshot.len() * 2);
            changes.push(ev(WAKE_IDENT, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0));
            for (token, handle, want_read, want_write) in &snapshot {
                let fd = handle.0 as usize;
                if *want_read {
                    let mut change = ev(fd, EVFILT_READ, EV_ADD | EV_ONESHOT, 0, 0);
                    change.udata = *token as usize as *mut std::ffi::c_void;
                    changes.push(change);
                }
                if *want_write {
                    let mut change = ev(fd, EVFILT_WRITE, EV_ADD | EV_ONESHOT, 0, 0);
                    change.udata = *token as usize as *mut std::ffi::c_void;
                    changes.push(change);
                }
            }
            // SAFETY: 变更数组与事件数组都按 kevent 布局构造，长度参数一致。
            let n = unsafe {
                kevent(
                    self.kq.as_raw_fd(),
                    changes.as_ptr(),
                    changes.len() as i32,
                    events.as_mut_ptr(),
                    events.len() as i32,
                    std::ptr::null(),
                )
            };
            if n < 0 {
                // `kevent` 出错时（如变更列表里有已关闭的 fd → EBADF）退避后用新
                // 快照重试：原地空转会变成热自旋，且一个事件都不再派发。
                std::thread::sleep(std::time::Duration::from_micros(200));
                continue;
            }
            if n == 0 {
                continue;
            }
            for event in events.iter().take(n as usize) {
                if event.filter == EVFILT_USER {
                    continue;
                }
                let token = event.udata as usize as u64;
                if token == 0 {
                    continue;
                }
                let readable = event.filter == EVFILT_READ;
                let writable = event.filter == EVFILT_WRITE;
                let err = event.flags & 0x4000 != 0;
                poller.dispatch(token, readable || err, writable || err);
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
