//! v0.113.0 E-1 验收：OS 原生事件底座取代 `1ms` 轮询。
//!
//! 两项断言：
//! 1. **结构门禁**：`reactor.rs` 中不得再出现 `from_millis(1)`（防止回退到轮询）。
//! 2. **语义门禁**：阻塞读必须由内核事件唤醒，且 deadline 在等待期被精确兑现
//!    （旧实现靠 `1ms` 循环重查 `status()`，deadline 精度与 CPU 占用挂钩）。

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use mora::runtime::reactor::{AsyncTcpListener, AsyncTcpStream};
use mora::runtime::scheduler::TaskContext;
use mora::runtime::value::Value;
use mora::runtime::vm::execute_program;

fn reactor_source() -> &'static str {
    include_str!("../src/runtime/reactor.rs")
}

#[test]
fn reactor_has_no_millisecond_polling() {
    let src = reactor_source();
    assert!(
        !src.contains("from_millis(1)"),
        "reactor.rs 仍含 1ms 轮询退避，E-1 被回退"
    );
    assert!(
        src.contains("wait_ready("),
        "reactor.rs 未接入 io_driver::wait_ready"
    );
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut cx = Context::from_waker(Waker::noop());
    let mut fut = std::pin::pin!(future);
    loop {
        if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::yield_now();
    }
}

async fn connected_pair() -> (AsyncTcpListener, AsyncTcpStream, AsyncTcpStream) {
    let listener = AsyncTcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let client = AsyncTcpStream::connect(&addr.to_string(), None, None)
        .await
        .expect("connect");
    let (server, _peer) = listener.accept(None).await.expect("accept");
    (listener, client, server)
}

#[test]
fn blocked_read_is_woken_by_kernel_event() {
    block_on(async {
        let (_l, mut client, mut server) = connected_pair().await;
        client.write_all(b"ping", None).await.expect("write");
        let ctx = TaskContext::root().with_timeout(Duration::from_secs(5));
        let mut buf = [0u8; 8];
        let n = server.read(&mut buf, Some(&ctx)).await.expect("read");
        assert_eq!(&buf[..n], b"ping");
    });
}

#[test]
fn blocked_read_honors_deadline_while_waiting() {
    block_on(async {
        let (_l, _client, mut server) = connected_pair().await;
        // 对端不发数据：读必须挂起在内核事件上，并由 deadline 唤醒。
        let ctx = TaskContext::root().with_timeout(Duration::from_millis(40));
        let started = Instant::now();
        let mut buf = [0u8; 8];
        let err = server
            .read(&mut buf, Some(&ctx))
            .await
            .expect_err("silent peer must hit the deadline");
        let elapsed = started.elapsed();
        assert!(
            matches!(err, mora::error::MoraError::Timeout(_)),
            "unexpected error: {err}"
        );
        assert!(
            elapsed >= Duration::from_millis(30),
            "deadline fired too early: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "deadline not honored while waiting on kernel event: {elapsed:?}"
        );
    });
}

#[test]
fn cancellation_wakes_a_blocked_read() {
    block_on(async {
        let (_l, _client, mut server) = connected_pair().await;
        let ctx = TaskContext::root();
        let started = Instant::now();
        let canceller = {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                ctx.cancel("test cancel");
            })
        };
        let mut buf = [0u8; 8];
        let err = server
            .read(&mut buf, Some(&ctx))
            .await
            .expect_err("cancelled read must fail");
        canceller.join().expect("canceller thread");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel was not prompt"
        );
        let msg = format!("{err}");
        assert!(msg.contains("test cancel"), "unexpected error: {msg}");
    });
}

/// 跑一段 Mora 脚本并返回程序值。
fn run_script(src: &str) -> Value {
    let (prog, witnesses) = mora::test_support::pipeline::compile(src)
        .unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "unexpected type errors:\n{src}\n{errs:?}");
    let mut core = mora::test_support::pipeline::runtime();
    let (val, _) = execute_program(Arc::new(prog), &mut core)
        .unwrap_or_else(|e| panic!("runtime error:\n{src}\nerr: {e}"));
    val
}

/// 同一 socket 上的多个并发读**必须都能被唤醒**。
///
/// 回归：`Slot` 每个方向原本只保存**一个** waker，后来者会覆盖先到者，事件派发
/// 只唤醒被保留下来的那一个 —— 先到的等待者永远收不到唤醒（丢唤醒 → 永久挂起）。
/// 修前该脚本稳定返回 `[false, true]`（一个读永久挂起），修后稳定 `[true, true]`。
#[test]
fn concurrent_readers_on_one_stream_are_all_woken() {
    let src = r#"
let listener = tcp_listen("127.0.0.1:0")
let addr = listener.local_addr()
let server = spawn fn() {
  let c = listener.accept()
  let h1 = spawn fn() { return c.read_line() }
  let h2 = spawn fn() { return c.read_line() }
  sleep(800)
  return [h1.is_done(), h2.is_done()]
}
let client = tcp_connect(addr)
sleep(250)
client.write("a\n")
sleep(200)
client.write("b\n")
server.join()
"#;
    let val = run_script(src);
    let Value::List(items) = val else {
        panic!("expected list of reader states, got {val:?}");
    };
    let items = items.to_vec();
    assert_eq!(items.len(), 2, "expected two reader states, got {items:?}");
    assert_eq!(
        items[0],
        Value::Bool(true),
        "first reader must be woken, got {items:?}"
    );
    assert_eq!(
        items[1],
        Value::Bool(true),
        "second reader must be woken, got {items:?}"
    );
}

/// 关闭一条连接后，同进程内的后续 I/O 必须仍然可用。
///
/// 回归：`tcp_stream.close()` 原先只关 socket、保留注册项，已关闭的 socket 会继续
/// 留在内核等待集里。Linux 的 epoll 只把这一项跳过（`epoll_ctl` 返回 `EBADF`），
/// 而 Windows 的 `WSAPoll` 遇到数组里的无效 socket 会**整次失败**（`WSAENOTSOCK`），
/// reactor 于是不再派发任何事件 → 同进程后续 I/O 全部挂起。
#[test]
fn io_still_works_after_a_stream_is_closed() {
    let src = r#"
let listener = tcp_listen("127.0.0.1:0")
let addr = listener.local_addr()
let s1 = tcp_connect(addr)
let c1 = listener.accept()
s1.write("x\n")
let first = c1.read_line()
s1.close()
// 关闭之后再做一次完整的 I/O 往返
let s2 = tcp_connect(addr)
let c2 = listener.accept()
s2.write("y\n")
let second = c2.read_line()
first + second
"#;
    let val = run_script(src);
    assert_eq!(
        val,
        Value::String("x\ny\n".to_string()),
        "I/O after close must still round-trip"
    );
}
