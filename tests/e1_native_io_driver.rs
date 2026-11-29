//! v0.113.0 E-1 验收：OS 原生事件底座取代 `1ms` 轮询。
//!
//! 两项断言：
//! 1. **结构门禁**：`reactor.rs` 中不得再出现 `from_millis(1)`（防止回退到轮询）。
//! 2. **语义门禁**：阻塞读必须由内核事件唤醒，且 deadline 在等待期被精确兑现
//!    （旧实现靠 `1ms` 循环重查 `status()`，deadline 精度与 CPU 占用挂钩）。

use std::future::Future;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use mora::runtime::reactor::{AsyncTcpListener, AsyncTcpStream};
use mora::runtime::scheduler::TaskContext;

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
