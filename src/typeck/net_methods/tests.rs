//! `net_methods` 的单元测试：覆盖四种网络接收者、未登记方法返回 `None`、
//! 大小写敏感、`known_receivers` 的内容与顺序，以及本表与 `dispatch` 签名表的一致性。

use super::{known_receivers, net_method_type};
use crate::common::types::Type;
use crate::typeck::methods;

fn net(receiver: &Type, method: &str) -> Option<Type> {
    net_method_type(receiver, method)
}

fn byte_list() -> Type {
    Type::List(Box::new(Type::Int))
}

const TCP_LISTENER_METHODS: &[&str] = &["accept", "local_addr", "close", "is_closed"];

const TCP_STREAM_METHODS: &[&str] = &[
    "read",
    "read_line",
    "read_bytes",
    "write",
    "write_bytes",
    "shutdown",
    "close",
    "is_closed",
    "local_addr",
    "peer_addr",
];

const TLS_LISTENER_METHODS: &[&str] = &["accept", "local_addr", "close", "is_closed"];

const TLS_STREAM_METHODS: &[&str] = &[
    "read",
    "read_line",
    "read_bytes",
    "write",
    "write_bytes",
    "shutdown",
    "close",
    "is_closed",
    "local_addr",
    "peer_addr",
    "tls_version",
    "cipher_suite",
    "alpn_protocol",
];

#[test]
fn tcp_listener_methods() {
    assert_eq!(net(&Type::TcpListener, "accept"), Some(Type::TcpStream));
    assert_eq!(net(&Type::TcpListener, "local_addr"), Some(Type::String));
    assert_eq!(net(&Type::TcpListener, "close"), Some(Type::Nil));
    assert_eq!(net(&Type::TcpListener, "is_closed"), Some(Type::Bool));
}

#[test]
fn tcp_listener_rejects_stream_methods() {
    for method in [
        "read",
        "read_line",
        "read_bytes",
        "write",
        "write_bytes",
        "shutdown",
        "peer_addr",
        "tls_version",
        "cipher_suite",
        "alpn_protocol",
    ] {
        assert_eq!(
            net(&Type::TcpListener, method),
            None,
            "tcp_listener.{method} 不是监听器的方法"
        );
    }
}

#[test]
fn tcp_stream_read_methods() {
    assert_eq!(net(&Type::TcpStream, "read"), Some(Type::String));
    assert_eq!(net(&Type::TcpStream, "read_line"), Some(Type::String));
    assert_eq!(net(&Type::TcpStream, "read_bytes"), Some(byte_list()));
}

#[test]
fn tcp_stream_write_and_lifecycle_methods() {
    assert_eq!(net(&Type::TcpStream, "write"), Some(Type::Int));
    assert_eq!(net(&Type::TcpStream, "write_bytes"), Some(Type::Int));
    assert_eq!(net(&Type::TcpStream, "shutdown"), Some(Type::Nil));
    assert_eq!(net(&Type::TcpStream, "close"), Some(Type::Nil));
    assert_eq!(net(&Type::TcpStream, "is_closed"), Some(Type::Bool));
}

#[test]
fn tcp_stream_address_methods() {
    assert_eq!(net(&Type::TcpStream, "local_addr"), Some(Type::String));
    assert_eq!(net(&Type::TcpStream, "peer_addr"), Some(Type::String));
}

#[test]
fn listener_accept_returns_matching_stream_type() {
    // TCP 监听器接受连接得到 TCP 流；TLS 监听器接受握手完成的连接得到 TLS 流。
    assert_eq!(net(&Type::TcpListener, "accept"), Some(Type::TcpStream));
    assert_eq!(net(&Type::TlsListener, "accept"), Some(Type::TlsStream));
    assert_ne!(
        net(&Type::TcpListener, "accept"),
        net(&Type::TlsListener, "accept")
    );
    // 流上没有 accept。
    assert_eq!(net(&Type::TcpStream, "accept"), None);
    assert_eq!(net(&Type::TlsStream, "accept"), None);
}

#[test]
fn tls_listener_methods() {
    assert_eq!(net(&Type::TlsListener, "accept"), Some(Type::TlsStream));
    assert_eq!(net(&Type::TlsListener, "local_addr"), Some(Type::String));
    assert_eq!(net(&Type::TlsListener, "close"), Some(Type::Nil));
    assert_eq!(net(&Type::TlsListener, "is_closed"), Some(Type::Bool));
}

#[test]
fn tls_listener_rejects_stream_methods() {
    for method in [
        "read",
        "read_line",
        "read_bytes",
        "write",
        "write_bytes",
        "shutdown",
        "peer_addr",
        "tls_version",
        "cipher_suite",
        "alpn_protocol",
    ] {
        assert_eq!(
            net(&Type::TlsListener, method),
            None,
            "tls_listener.{method} 不是监听器的方法"
        );
    }
}

#[test]
fn tls_stream_read_methods() {
    assert_eq!(net(&Type::TlsStream, "read"), Some(Type::String));
    assert_eq!(net(&Type::TlsStream, "read_line"), Some(Type::String));
    assert_eq!(net(&Type::TlsStream, "read_bytes"), Some(byte_list()));
}

#[test]
fn tls_stream_write_and_lifecycle_methods() {
    assert_eq!(net(&Type::TlsStream, "write"), Some(Type::Int));
    assert_eq!(net(&Type::TlsStream, "write_bytes"), Some(Type::Int));
    assert_eq!(net(&Type::TlsStream, "shutdown"), Some(Type::Nil));
    assert_eq!(net(&Type::TlsStream, "close"), Some(Type::Nil));
    assert_eq!(net(&Type::TlsStream, "is_closed"), Some(Type::Bool));
}

#[test]
fn tls_stream_handshake_metadata_methods() {
    // 地址与协商结果全部是字符串。
    for method in [
        "local_addr",
        "peer_addr",
        "tls_version",
        "cipher_suite",
        "alpn_protocol",
    ] {
        assert_eq!(
            net(&Type::TlsStream, method),
            Some(Type::String),
            "tls_stream.{method}"
        );
    }
}

#[test]
fn tls_metadata_methods_are_not_on_tcp_stream() {
    for method in ["tls_version", "cipher_suite", "alpn_protocol"] {
        assert_eq!(
            net(&Type::TcpStream, method),
            None,
            "tcp_stream.{method} 是 TLS 流专属方法"
        );
    }
}

#[test]
fn unknown_methods_are_none() {
    let receivers = [
        Type::TcpListener,
        Type::TcpStream,
        Type::TlsListener,
        Type::TlsStream,
    ];
    for receiver in &receivers {
        for method in ["no_such_method", "flush", "set_timeout", "peer_certificate"] {
            assert_eq!(
                net(receiver, method),
                None,
                "{receiver:?}.{method} 不应被登记"
            );
        }
    }
}

#[test]
fn len_generic_fallback_is_not_registered() {
    // dispatch 的 `method_signature` 对所有接收者有 `len -> int` 兜底，
    // 该兜底不属于 Tcp*/Tls* 分支，网络接收者也没有对应的运行期方法，
    // 因此本表不登记 `len`。
    for receiver in [
        Type::TcpListener,
        Type::TcpStream,
        Type::TlsListener,
        Type::TlsStream,
    ] {
        assert_eq!(net(&receiver, "len"), None, "{receiver:?}.len");
    }
}

#[test]
fn method_names_are_case_sensitive() {
    let receivers = [
        Type::TcpListener,
        Type::TcpStream,
        Type::TlsListener,
        Type::TlsStream,
    ];
    for receiver in &receivers {
        for method in [
            "Accept",
            "READ",
            "Read_Bytes",
            "Local_Addr",
            "Shutdown",
            "TLS_VERSION",
        ] {
            assert_eq!(
                net(receiver, method),
                None,
                "{receiver:?}.{method} 大小写不匹配，不应命中"
            );
        }
    }
    // 正确大小写仍可命中。
    assert_eq!(net(&Type::TcpStream, "read_bytes"), Some(byte_list()));
    assert_eq!(net(&Type::TlsStream, "tls_version"), Some(Type::String));
}

#[test]
fn known_receivers_is_exact_and_ordered() {
    assert_eq!(
        known_receivers(),
        vec!["tcp_listener", "tcp_stream", "tls_listener", "tls_stream"]
    );
    // 每个声明的接收者名与该接收者 `Display` 名一致，且至少登记了一个方法。
    let probes: [(Type, &str); 4] = [
        (Type::TcpListener, "accept"),
        (Type::TcpStream, "read"),
        (Type::TlsListener, "accept"),
        (Type::TlsStream, "read"),
    ];
    for ((receiver, method), name) in probes.iter().zip(known_receivers()) {
        assert_eq!(receiver.name(), name);
        assert!(net(receiver, method).is_some(), "{name}.{method} 应已登记");
    }
}

#[test]
fn non_net_receivers_are_none() {
    let receivers = [
        Type::String,
        Type::Int,
        Type::Bool,
        Type::Nil,
        Type::Any,
        Type::Context,
        Type::CheckedPath,
        Type::List(Box::new(Type::Int)),
        Type::BuiltinModule("tls".to_string()),
    ];
    for receiver in &receivers {
        for method in ["accept", "read", "write", "tls_version", "close"] {
            assert_eq!(
                net(receiver, method),
                None,
                "{receiver:?}.{method} 不在网络接收者范围内"
            );
        }
    }
}

#[test]
fn net_table_matches_dispatch_signatures() {
    let probes: &[(Type, &[&str])] = &[
        (Type::TcpListener, TCP_LISTENER_METHODS),
        (Type::TcpStream, TCP_STREAM_METHODS),
        (Type::TlsListener, TLS_LISTENER_METHODS),
        (Type::TlsStream, TLS_STREAM_METHODS),
    ];
    for (receiver, methods) in probes {
        for &method in *methods {
            let ours = net(receiver, method);
            assert!(ours.is_some(), "{receiver:?}.{method} 应已登记");
            let dispatched = methods::method_return_type(receiver, method);
            // 接线后 dispatch 可能把该接收者的分支移交给本表；
            // 已移交（dispatch 不再给出具体类型）时跳过比对。
            if matches!(dispatched, Type::Unknown) {
                continue;
            }
            assert_eq!(
                ours,
                Some(dispatched),
                "{receiver:?}.{method} 与 dispatch 签名表不一致"
            );
        }
    }
}

#[test]
fn dispatch_known_methods_are_all_registered() {
    // 反方向核对：候选方法名里凡是 dispatch 对网络接收者给出具体返回类型的，
    // 本表都必须给出同一类型（`len` 的通用兜底除外）。
    // 候选表比本表宽，用于发现漏登记的 dispatch 签名。
    const CANDIDATES: &[&str] = &[
        "accept",
        "local_addr",
        "close",
        "is_closed",
        "read",
        "read_line",
        "read_bytes",
        "write",
        "write_bytes",
        "shutdown",
        "peer_addr",
        "tls_version",
        "cipher_suite",
        "alpn_protocol",
        "flush",
        "set_timeout",
        "set_nodelay",
        "peek",
        "read_exact",
        "write_all",
        "peer_certificate",
        "server_name",
        "handshake",
        "try_read",
        "try_write",
        "recv",
        "send",
        "bind",
        "connect",
        "len",
    ];
    for receiver in [
        Type::TcpListener,
        Type::TcpStream,
        Type::TlsListener,
        Type::TlsStream,
    ] {
        for &method in CANDIDATES {
            if method == "len" {
                // 通用兜底，不属于网络接收者签名。
                continue;
            }
            let dispatched = methods::method_return_type(&receiver, method);
            if matches!(dispatched, Type::Unknown) {
                continue;
            }
            assert_eq!(
                net(&receiver, method),
                Some(dispatched),
                "dispatch 已登记的 {receiver:?}.{method} 未在本表登记"
            );
        }
    }
}
