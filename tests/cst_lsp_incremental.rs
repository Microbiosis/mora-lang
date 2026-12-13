//! Stage C / C4 验收：LSP 增量同步（textDocumentSync = 2）与缓存 CST 格式化。
//!
//! 端到端跑真实 `mora-lsp` 进程：
//! 1. capabilities 声明 `change: 2`（真正的增量同步）；
//! 2. `didChange` 带 range 的编辑被正确应用到文档，且随后的格式化反映新内容；
//! 3. 连续两次增量编辑后仍然只格式化最新文档。

use std::io::{Read, Write};
use std::process::{Command, Stdio};

fn frame(json: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", json.len(), json)
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn bodies(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = raw[cursor..].find("Content-Length: ") {
        let start = cursor + rel + "Content-Length: ".len();
        let Some(nl) = raw[start..].find("\r\n") else {
            break;
        };
        let len: usize = raw[start..start + nl].trim().parse().unwrap_or(0);
        let body_start = start + nl + 4;
        let body_end = body_start + len;
        if body_end > raw.len() {
            break;
        }
        out.push(raw[body_start..body_end].to_string());
        cursor = body_end;
    }
    out
}

fn run_lsp(messages: &[String]) -> Vec<String> {
    let initialize = frame(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let initialized = frame(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    let mut child = Command::new(env!("CARGO_BIN_EXE_mora-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn mora-lsp");
    let framed = messages
        .iter()
        .map(|message| frame(message))
        .collect::<String>();
    let input = format!("{initialize}{initialized}{framed}");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write input");
    drop(child.stdin.take());
    let mut raw = String::new();
    child
        .stdout
        .as_mut()
        .expect("stdout")
        .read_to_string(&mut raw)
        .expect("read stdout");
    let _ = child.wait();
    bodies(&raw)
}

fn formatting_new_text(response: &str) -> String {
    let value = mora::common::json::JsonParser::new(response)
        .parse_value()
        .expect("formatting response JSON");
    let edits = value
        .get("result")
        .and_then(mora::common::json::JsonValue::as_array)
        .expect("formatting result array");
    assert_eq!(
        edits.len(),
        1,
        "expected one whole-document edit: {response}"
    );
    edits[0]
        .get("newText")
        .and_then(mora::common::json::JsonValue::as_str)
        .expect("formatting newText")
        .to_string()
}

#[test]
fn incremental_sync_and_cached_cst_formatting() {
    let uri = "file:///tmp/c4_incremental.mora";
    let open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"mora","version":1,"text":{}}}}}}}"#,
        json_string("let a=1\n")
    );
    let edit1 = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":2}},"contentChanges":[{{"range":{{"start":{{"line":0,"character":6}},"end":{{"line":0,"character":7}}}},"text":"2"}},{{"range":{{"start":{{"line":0,"character":8}},"end":{{"line":0,"character":8}}}},"text":"0"}}]}}}}"#
    );
    let edit2 = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":3}},"contentChanges":[{{"range":{{"start":{{"line":0,"character":8}},"end":{{"line":0,"character":9}}}},"text":"7"}}]}}}}"#
    );
    let request = format!(
        r#"{{"jsonrpc":"2.0","id":77,"method":"textDocument/formatting","params":{{"textDocument":{{"uri":"{uri}"}},"options":{{"tabSize":2,"insertSpaces":true}}}}}}"#
    );
    let input = format!(
        "{}{}{}{}{}{}",
        frame(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#
        ),
        frame(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#),
        frame(&open),
        frame(&edit1),
        frame(&edit2),
        frame(&request),
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_mora-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn mora-lsp");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write input");
    drop(child.stdin.take());
    let mut raw = String::new();
    child
        .stdout
        .as_mut()
        .expect("stdout")
        .read_to_string(&mut raw)
        .expect("read stdout");
    let _ = child.wait();

    let all = bodies(&raw);
    let init = all
        .iter()
        .find(|b| b.contains("\"id\":1,"))
        .expect("initialize response");
    assert!(
        init.contains("\"change\":2") || init.contains("\"change\": 2"),
        "server must advertise incremental sync (change=2):\n{init}"
    );

    let response = all
        .iter()
        .find(|b| b.contains("\"id\":77,"))
        .expect("formatting response");
    // 两次增量编辑后文档应为 "let a=207\n" → 格式化后 "let a = 207"。
    assert!(
        response.contains("let a = 207"),
        "formatting did not reflect the incrementally edited text:\n{response}"
    );
}

#[test]
fn full_document_formatting_uses_cached_v2_cst() {
    let uri = "file:///tmp/c4_v2_formatting.mora";
    let open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"mora","version":1,"text":{}}}}}}}"#,
        json_string("// header\nlet x=--1 // keep\n")
    );
    let request = format!(
        r#"{{"jsonrpc":"2.0","id":78,"method":"textDocument/formatting","params":{{"textDocument":{{"uri":"{uri}"}},"options":{{"tabSize":2,"insertSpaces":true}}}}}}"#
    );
    let all = run_lsp(&[open, request]);
    let response = all
        .iter()
        .find(|body| body.contains("\"id\":78"))
        .unwrap_or_else(|| panic!("missing formatting response 78:\n{all:#?}"));
    assert_eq!(
        formatting_new_text(response),
        "// header\nlet x = - -1 // keep\n"
    );
}

#[test]
fn incremental_edit_updates_v2_formatter_cache() {
    let uri = "file:///tmp/c4_v2_incremental.mora";
    let open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"mora","version":1,"text":{}}}}}}}"#,
        json_string("let x=--1\nlet keep=2\n")
    );
    let change = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":2}},"contentChanges":[{{"range":{{"start":{{"line":0,"character":8}},"end":{{"line":0,"character":9}}}},"text":"3"}}]}}}}"#
    );
    let request = format!(
        r#"{{"jsonrpc":"2.0","id":79,"method":"textDocument/formatting","params":{{"textDocument":{{"uri":"{uri}"}},"options":{{"tabSize":2,"insertSpaces":true}}}}}}"#
    );
    let all = run_lsp(&[open, change, request]);
    let response = all
        .iter()
        .find(|body| body.contains("\"id\":79"))
        .unwrap_or_else(|| panic!("missing formatting response 79:\n{all:#?}"));
    assert_eq!(
        formatting_new_text(response),
        "let x = - -3\nlet keep = 2\n"
    );
}
