//! v0.113.0 E-1：进程级 OS 原生事件底座（零外部依赖）。
//!
//! 职责：把「等待 fd 可读/可写」从 `reactor.rs` 的 `sleep(1ms)` 轮询改为真正的事件等待。
//!
//! 设计要点：
//! - **单一 Poller 线程**（进程级）：Linux `epoll` / macOS `kqueue` / Windows `WSAPoll`。
//! - **兴趣驱动**：只有安装了等待者的 fd 才进入内核等待集；事件送达后立刻清除兴趣，
//!   因此不会 level-triggered 自旋，也不需要 edge-trigger 的排空约定。
//! - **跨线程唤醒**：Linux `eventfd` / macOS `EVFILT_USER` / Windows loopback UDP 对，
//!   用于让 Poller 在注册/注销/新等待者出现时立即重建等待集。
//! - **无隐式语义**：取消与超时仍由 `TaskContext` 承担，本模块只负责就绪。

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::task::{Context, Poll, Waker};

use crate::error::{MoraError, MoraResult};

/// 平台无关的 I/O 句柄（Unix fd / Windows SOCKET），统一收窄为 `i64`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RawIoHandle(pub(crate) i64);

#[cfg(unix)]
impl RawIoHandle {
    pub(crate) fn from_fd(fd: std::os::fd::RawFd) -> Self {
        Self(i64::from(fd))
    }
}

#[cfg(windows)]
impl RawIoHandle {
    pub(crate) fn from_socket(s: std::os::windows::io::RawSocket) -> Self {
        Self(s as i64)
    }
}

impl RawIoHandle {
    /// 从标准库 socket 取句柄，供 %B%reactor.rs%B% 在平台无关处调用。
    #[cfg(unix)]
    pub(crate) fn of_stream(s: &std::net::TcpStream) -> Self {
        use std::os::fd::AsRawFd;
        Self::from_fd(s.as_raw_fd())
    }

    #[cfg(unix)]
    pub(crate) fn of_listener(l: &std::net::TcpListener) -> Self {
        use std::os::fd::AsRawFd;
        Self::from_fd(l.as_raw_fd())
    }

    #[cfg(windows)]
    pub(crate) fn of_stream(s: &std::net::TcpStream) -> Self {
        use std::os::windows::io::AsRawSocket;
        Self::from_socket(s.as_raw_socket())
    }

    #[cfg(windows)]
    pub(crate) fn of_listener(l: &std::net::TcpListener) -> Self {
        use std::os::windows::io::AsRawSocket;
        Self::from_socket(l.as_raw_socket())
    }
}

/// 等待方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Read,
    Write,
}

/// 单个注册项的内部状态：兴趣位 + 就绪位 + 等待者。
#[derive(Default)]
struct SlotState {
    want_read: bool,
    want_write: bool,
    ready_read: bool,
    ready_write: bool,
    read_waker: Option<Waker>,
    write_waker: Option<Waker>,
}

struct Slot {
    handle: RawIoHandle,
    state: Mutex<SlotState>,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, SlotState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

type SlotMap = HashMap<u64, Arc<Slot>>;

/// 进程级 Poller：一个后台线程 + 一张注册表。
struct Poller {
    slots: Mutex<SlotMap>,
    backend: Arc<imp::Backend>,
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static POLLER: OnceLock<Option<Arc<Poller>>> = OnceLock::new();

fn poller() -> MoraResult<&'static Arc<Poller>> {
    POLLER
        .get_or_init(|| {
            let backend = Arc::new(imp::Backend::new().ok()?);
            let poller = Arc::new(Poller {
                slots: Mutex::new(HashMap::new()),
                backend: Arc::clone(&backend),
            });
            imp::start(backend, Arc::downgrade(&poller)).ok()?;
            Some(poller)
        })
        .as_ref()
        .ok_or_else(|| MoraError::Io("failed to start native io poller".to_string()))
}

impl Poller {
    fn snapshot(&self) -> Vec<(u64, RawIoHandle, bool, bool)> {
        let slots = self
            .slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Vec::with_capacity(slots.len());
        for (token, slot) in slots.iter() {
            let st = slot.lock();
            if st.want_read || st.want_write {
                out.push((*token, slot.handle, st.want_read, st.want_write));
            }
        }
        out
    }

    fn dispatch(&self, token: u64, readable: bool, writable: bool) {
        let slot = {
            let slots = self
                .slots
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match slots.get(&token) {
                Some(s) => Arc::clone(s),
                None => return,
            }
        };
        let (read_w, write_w) = {
            let mut st = slot.lock();
            let mut rw = None;
            let mut ww = None;
            if readable && st.want_read {
                st.want_read = false;
                st.ready_read = true;
                rw = st.read_waker.take();
            }
            if writable && st.want_write {
                st.want_write = false;
                st.ready_write = true;
                ww = st.write_waker.take();
            }
            (rw, ww)
        };
        if let Some(w) = read_w {
            w.wake();
        }
        if let Some(w) = write_w {
            w.wake();
        }
    }
}

/// 一个 fd 的事件注册项：析构时自动从 Poller 注销。
pub(crate) struct IoRegistration {
    token: u64,
    slot: Arc<Slot>,
    poller: &'static Arc<Poller>,
    dead: AtomicBool,
}

impl IoRegistration {
    pub(crate) fn new(handle: RawIoHandle) -> MoraResult<Arc<Self>> {
        let poller = poller()?;
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(Slot {
            handle,
            state: Mutex::new(SlotState::default()),
        });
        {
            let mut slots = poller
                .slots
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.insert(token, Arc::clone(&slot));
        }
        Ok(Arc::new(Self {
            token,
            slot,
            poller,
            dead: AtomicBool::new(false),
        }))
    }

    /// 等待可读/可写一次。取消与 deadline 由 `wait_ready` 合流。
    pub(crate) async fn ready(self: &Arc<Self>, direction: Direction) -> MoraResult<()> {
        if self.dead.load(Ordering::Acquire) {
            return Err(MoraError::Io("io registration is closed".to_string()));
        }
        ReadyFuture {
            reg: Arc::clone(self),
            direction,
        }
        .await;
        Ok(())
    }
}

impl Drop for IoRegistration {
    fn drop(&mut self) {
        self.dead.store(true, Ordering::Release);
        {
            let mut slots = self
                .poller
                .slots
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slots.remove(&self.token);
        }
        self.poller.backend.poke();
    }
}

impl std::fmt::Debug for IoRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IoRegistration")
            .field("token", &self.token)
            .field("handle", &self.slot.handle)
            .finish()
    }
}

struct ReadyFuture {
    reg: Arc<IoRegistration>,
    direction: Direction,
}

impl Future for ReadyFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let mut st = this.reg.slot.lock();
        match this.direction {
            Direction::Read if st.ready_read => {
                st.ready_read = false;
                return Poll::Ready(());
            }
            Direction::Write if st.ready_write => {
                st.ready_write = false;
                return Poll::Ready(());
            }
            _ => {}
        }
        match this.direction {
            Direction::Read => {
                st.want_read = true;
                st.read_waker = Some(cx.waker().clone());
            }
            Direction::Write => {
                st.want_write = true;
                st.write_waker = Some(cx.waker().clone());
            }
        }
        drop(st);
        this.reg.poller.backend.poke();
        Poll::Pending
    }
}

/// 就绪 + 取消 + deadline 的统一等待入口。
pub(crate) async fn wait_ready(
    reg: &Arc<IoRegistration>,
    direction: Direction,
    ctx: Option<&crate::runtime::scheduler::TaskContext>,
) -> MoraResult<()> {
    use crate::runtime::scheduler::{Select2, race2, sleep};
    use std::time::Instant;
    let Some(c) = ctx else {
        return reg.ready(direction).await;
    };
    c.status()?;
    match c.deadline() {
        Some(dl) => {
            let now = Instant::now();
            if dl <= now {
                return Err(MoraError::Timeout("task deadline exceeded".to_string()));
            }
            let remaining = dl.saturating_duration_since(now);
            match race2(c.cancelled(), race2(reg.ready(direction), sleep(remaining))).await {
                Select2::First(err) => Err(err),
                Select2::Second(Select2::First(res)) => res,
                Select2::Second(Select2::Second(())) => {
                    Err(MoraError::Timeout("task deadline exceeded".to_string()))
                }
            }
        }
        None => match race2(c.cancelled(), reg.ready(direction)).await {
            Select2::First(err) => Err(err),
            Select2::Second(res) => res,
        },
    }
}

#[cfg(target_os = "linux")]
#[path = "epoll.rs"]
mod imp;

#[cfg(target_os = "macos")]
#[path = "kqueue.rs"]
mod imp;

#[cfg(windows)]
#[path = "wsapoll.rs"]
mod imp;
