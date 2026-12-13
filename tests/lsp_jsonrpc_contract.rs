//! JSON-RPC wire behavior regressions for the LSP message loop.

use std::io::Cursor;

use mora::lsp::server::Server;
use mora::lsp::transport::write_message;

#[test]
fn malformed_json_is_skipped_and_later_response_keeps_exact_wire_contract() {
    let mut input = Vec::new();
    write_message(
        &mut input,
        r#"{"jsonrpc":"2.0","id":6,"method":"shutdown","params":"#,
    )
    .unwrap();
    write_message(
        &mut input,
        r#"{"jsonrpc":"2.0","id":"id\"\n😀","method":"shutdown"}"#,
    )
    .unwrap();

    let mut output = Vec::new();
    Server::new()
        .run_with_io(&mut Cursor::new(input), &mut output)
        .unwrap();

    let body = r#"{"id":"id\"\n😀","jsonrpc":"2.0","result":null}"#;
    let expected = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
    assert_eq!(String::from_utf8(output).unwrap(), expected);
}
