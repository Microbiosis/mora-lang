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
///
/// 每个方向存**等待者队列**而不是单个 waker：同一个 fd 上可能同时有多个等待者
/// （例如两个任务同时读同一条连接）。只存一个 waker 时，后来者会覆盖先到者，
/// 而事件派发只唤醒被保留下来的那一个 —— 先到的等待者永远收不到唤醒，
/// 直接变成挂起。
#[derive(Default)]
struct SlotState {
    want_read: bool,
    want_write: bool,
    ready_read: bool,
    ready_write: bool,
    read_wakers: Vec<Waiter>,
    write_wakers: Vec<Waiter>,
}

/// 一个等待者：唯一 id + 它的 waker。
///
/// 带 id 是为了精确摘除：同一个任务可能并发等同一个 fd（两个 future 共享同一个
/// waker），按 waker 比较会让一个 future 的析构误删另一个的条目。
struct Waiter {
    id: u64,
    waker: Waker,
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
        let (read_ws, write_ws) = {
            let mut st = slot.lock();
            let mut rw = Vec::new();
            let mut ww = Vec::new();
            if readable && st.want_read {
                st.want_read = false;
                st.ready_read = true;
                rw = std::mem::take(&mut st.read_wakers);
            }
            if writable && st.want_write {
                st.want_write = false;
                st.ready_write = true;
                ww = std::mem::take(&mut st.write_wakers);
            }
            (rw, ww)
        };
        for w in read_ws {
            w.waker.wake();
        }
        for w in write_ws {
            w.waker.wake();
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
            id: NEXT_WAITER_ID.fetch_add(1, Ordering::Relaxed),
        }
        .await;
        Ok(())
    }

    /// 主动注销：底层 socket 即将关闭时调用，把注册项从 poller 摘掉。
    ///
    /// 不注销的话，已关闭的 socket 会继续留在内核等待集里。Linux 的 epoll 只把
    /// 这一项跳过（`epoll_ctl` 返回 `EBADF`），而 Windows 的 `WSAPoll` 遇到数组里
    /// 的无效 socket 会整次失败（`WSAENOTSOCK`），reactor 于是不再派发任何事件。
    pub(crate) fn unregister(&self) {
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
    /// 本等待者的唯一 id：`Drop` 时据此只摘掉自己那一条。
    id: u64,
}

/// 等待者 id 的全局计数器（进程内唯一）。
static NEXT_WAITER_ID: AtomicU64 = AtomicU64::new(1);

/// 把等待者追加到队列；同一个 id 只保留一条（重新 poll 时更新 waker）。
fn push_waker(queue: &mut Vec<Waiter>, id: u64, waker: &Waker) {
    if let Some(slot) = queue.iter_mut().find(|s| s.id == id) {
        slot.waker = waker.clone();
        return;
    }
    queue.push(Waiter {
        id,
        waker: waker.clone(),
    });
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
                push_waker(&mut st.read_wakers, this.id, cx.waker());
            }
            Direction::Write => {
                st.want_write = true;
                push_waker(&mut st.write_wakers, this.id, cx.waker());
            }
        }
        drop(st);
        this.reg.poller.backend.poke();
        Poll::Pending
    }
}

/// 等待被放弃（取消 / 超时 / close 唤醒 / 任务被丢弃）时收尾：
/// 摘掉**自己那一个** waker，并在没有别的等待者时复位兴趣位。
///
/// 兴趣位不复位的后果：被放弃的 fd 会永久留在内核等待集里。Linux 的 epoll
/// 只把这一项跳过（`epoll_ctl` 返回 `EBADF`），而 Windows 的 `WSAPoll` 遇到
/// 数组里的无效 socket 会**整次失败**，导致 reactor 不再派发任何事件。
impl Drop for ReadyFuture {
    fn drop(&mut self) {
        let mut st = self.reg.slot.lock();
        match self.direction {
            Direction::Read => {
                if let Some(pos) = st.read_wakers.iter().position(|s| s.id == self.id) {
                    st.read_wakers.remove(pos);
                }
                if st.read_wakers.is_empty() {
                    st.want_read = false;
                }
            }
            Direction::Write => {
                if let Some(pos) = st.write_wakers.iter().position(|s| s.id == self.id) {
                    st.write_wakers.remove(pos);
                }
                if st.write_wakers.is_empty() {
                    st.want_write = false;
                }
            }
        }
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
