//! Contract tests for the neutral version identity and embedded std source resolver.

use mora::common::source::resolve_std_module;
use mora::common::version::VERSION;

#[test]
fn version_matches_the_cargo_package_version() {
    assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
}

#[test]
fn embedded_std_modules_resolve_canonical_and_file_specifiers() {
    let modules = [
        ("std/net/http", include_str!("../std/net/http.mora")),
        ("std/net/tls", include_str!("../std/net/tls.mora")),
        ("std/mcp", include_str!("../std/mcp.mora")),
        ("std/math/bigint", include_str!("../std/math/bigint.mora")),
        ("std/testing", include_str!("../std/testing.mora")),
        (
            "std/nn/safetensors",
            include_str!("../std/nn/safetensors.mora"),
        ),
        ("std/nn/gguf", include_str!("../std/nn/gguf.mora")),
        ("std/nn/layers", include_str!("../std/nn/layers.mora")),
        ("std/nn/optim", include_str!("../std/nn/optim.mora")),
        ("std/nn/tokenizer", include_str!("../std/nn/tokenizer.mora")),
        ("std/nn/serving", include_str!("../std/nn/serving.mora")),
        ("std/trace", include_str!("../std/trace.mora")),
        ("std/proc", include_str!("../std/proc.mora")),
        ("std/json", include_str!("../std/json.mora")),
        ("std/os", include_str!("../std/os.mora")),
        ("std/io", include_str!("../std/io.mora")),
    ];

    for (spec, expected) in modules {
        assert_eq!(
            resolve_std_module(spec),
            Some(expected),
            "canonical specifier {spec} must resolve to its embedded source"
        );
        assert_eq!(
            resolve_std_module(&format!("{spec}.mora")),
            Some(expected),
            "file specifier {spec}.mora must resolve to the same embedded source"
        );
    }
}

#[test]
fn std_spec_normalization_preserves_trim_and_backslash_behavior() {
    let expected = include_str!("../std/net/http.mora");
    for spec in [
        " std/net/http ",
        "\tstd/net/http.mora\n",
        r"std\net\http",
        r" std\net\http.mora ",
    ] {
        assert_eq!(
            resolve_std_module(spec),
            Some(expected),
            "normalized specifier {spec:?} must resolve to std/net/http"
        );
    }

    for spec in [
        "",
        "std/net/http.txt",
        "./std/net/http",
        "std//net/http",
        "std/net/http.mora.mora",
    ] {
        assert_eq!(
            resolve_std_module(spec),
            None,
            "unsupported specifier {spec:?} must not resolve"
        );
    }
}
