//! LSP server 核心：消息循环 + 路由
//!
//! 设计：
//! - 单线程同步循环：read → parse → dispatch → write response
//! - DocumentState 持有打开文档（uri → 文本 + 版本号 + 最新分析快照）；
//!   所有前端分析只在 didOpen / didChange 时构建，请求期只读快照
//! - 路由表：method 字符串 → handler 函数
//!
//! 不实现：cancel（v1 协议太复杂）、progress（用不上）、window/workDoneProgress。

use std::io::{self, BufReader, Read, Write};
use std::sync::Mutex;

use super::analysis::CachedDocumentTree;
pub use super::analysis::Diagnostic;
use super::document::DocumentTree;
use super::error::LspProtocolError;
use super::providers::position::LspPositionIndex;
use super::transport;
use crate::common::json::{JsonParser as Parser, JsonValue as Value};
use crate::common::lock::lock_or_recover;
use crate::common::type_error::TypeError;

pub struct Server {
    docs: Mutex<CachedDocumentTree>,
    shutdown: Mutex<bool>,
}

/// 一份打开文档的内部状态。
///
/// tree 是 didOpen / didChange 时一次性构建的缓存前端树（CST + HIR + 分析快照）；
/// 请求期只读它，不重新解析 / 推断。
pub struct DocumentState {
    pub uri: String,
    pub text: String,
    pub version: i64,
    /// 缓存前端树。
    pub tree: DocumentTree,
    /// 本模块自打开以来的 CST 构建次数（含增量重解析）。
    pub parse_calls: u64,
}

impl DocumentState {
    /// 测试用构造：走与 didOpen 相同的构建路径（CST + HIR + 分析快照 + 诊断）。
    ///
    /// 集成测试直接调用 provider 时不再手工拼 DocumentTree；CST 这类内部
    /// 字段不出现在测试代码里。
    pub fn for_test(uri: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let tree = DocumentTree::build(&text);
        Self {
            uri: uri.into(),
            text,
            version: 1,
            parse_calls: 1,
            tree,
        }
    }
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    pub fn new() -> Self {
        Self {
            docs: Mutex::new(CachedDocumentTree::default()),
            shutdown: Mutex::new(false),
        }
    }

    /// LSP 工作线程的显式栈预算。
    ///
    /// 前端是递归树（CST -> HIR -> HM 推断），与 CLI 的 16 MiB 工作线程同一口径
    /// （见 `src/main.rs`）。LSP 进程可能由编辑器在任意栈大小的线程上启动
    /// （Windows 主线程默认 1 MiB），因此消息循环不依赖调用方栈：一律放到带预算
    /// 的工作线程上执行，外层栈只负责创建线程与 join。
    const LSP_STACK_BYTES: usize = 16 * 1024 * 1024;

    /// 在显式栈预算的工作线程上执行 `body`（结果原样返回）。
    ///
    /// 使用 scoped 线程：`body` 可以借用主循环的读写端与 `Server` 自身，
    /// 不需要任何所有权搬移，也不会把 LSP 状态复制两份。
    fn with_lsp_stack<T: Send>(body: impl FnOnce() -> T + Send) -> io::Result<T> {
        std::thread::scope(|scope| {
            let handle = std::thread::Builder::new()
                .name("mora-lsp-worker".to_string())
                .stack_size(Self::LSP_STACK_BYTES)
                .spawn_scoped(scope, body)
                .map_err(|error| {
                    io::Error::other(format!("failed to spawn LSP worker thread: {error}"))
                })?;
            handle
                .join()
                .map_err(|_| io::Error::other("LSP worker thread panicked"))
        })
    }

    /// 主循环（绑定进程标准输入输出）
    pub fn run(&mut self) -> io::Result<()> {
        let this = &mut *self;
        Self::with_lsp_stack(move || {
            let stdin = io::stdin();
            let mut reader = BufReader::new(stdin);
            let stdout = io::stdout();
            let mut writer = stdout.lock();
            this.run_loop(&mut reader, &mut writer)
        })?
    }

    /// 通用 JSON-RPC 2.0 主循环（支持任意 `Read` / `Write` 传输流，便于确定性测试与嵌入）
    pub fn run_with_io<R: Read + Send, W: Write + Send>(
        &mut self,
        reader: &mut R,
        writer: &mut W,
    ) -> io::Result<()> {
        let this = &mut *self;
        Self::with_lsp_stack(move || this.run_loop(reader, writer))?
    }

    /// 消息循环本体：在工作线程的 16 MiB 栈上逐条读、分派、写响应。
    fn run_loop<R: Read, W: Write>(&mut self, reader: &mut R, writer: &mut W) -> io::Result<()> {
        loop {
            let raw = match transport::read_message(reader)? {
                Some(s) => s,
                None => return Ok(()), // EOF
            };
            let msg = match Parser::new(&raw).parse_value() {
                Ok(v) => v,
                Err(e) => {
                    eprintln!(
                        "[mora-lsp] failed to parse incoming message: serialization error: {}",
                        e
                    );
                    continue;
                }
            };
            self.handle_message_to(msg, writer)?;
            if *lock_or_recover(&self.shutdown, "lsp_shutdown") {
                break;
            }
        }
        Ok(())
    }

    fn handle_message_to<W: Write>(&mut self, msg: Value, writer: &mut W) -> io::Result<()> {
        let method = msg
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        // notification：没有 id 的消息
        if id.is_none() {
            return self.handle_notification_to(&method, params, writer);
        }

        // request：必须回复（成功或错误）
        if let Some(id) = id {
            match self.handle_request(&method, params) {
                Ok(result) => self.send_response_to(id, Some(result), None, writer)?,
                Err(err) => self.send_response_to(id, None, Some(&err), writer)?,
            }
        }
        Ok(())
    }

    fn handle_notification_to<W: Write>(
        &mut self,
        method: &str,
        params: Value,
        writer: &mut W,
    ) -> io::Result<()> {
        match method {
            "initialized" => {
                // 客户端握手完成标志；什么都不做
            }
            "exit" => {
                *lock_or_recover(&self.shutdown, "lsp_shutdown") = true;
            }
            "textDocument/didOpen" => {
                let Some(td) = params.get("textDocument") else {
                    return Ok(());
                };
                let Some(uri) = td.get("uri").and_then(Value::as_str) else {
                    return Ok(());
                };
                let Some(text) = td.get("text").and_then(Value::as_str) else {
                    return Ok(());
                };
                let version = td.get("version").and_then(Value::as_i64).unwrap_or(0);
                let mut docs = lock_or_recover(&self.docs, "lsp_docs");
                docs.open_document(uri, text.to_string(), version);
                let diags = docs
                    .get(uri)
                    .map(|document| document.tree.snapshot.diagnostics.clone())
                    .unwrap_or_default();
                drop(docs);
                let _ = self.publish_diagnostics_to(uri, &diags, writer);
            }
            "textDocument/didChange" => {
                if let Some((uri, version, changes)) = parse_change_params(&params) {
                    // v0.104.6 D194：变更要**基于当前文档**应用 —— 增量变更
                    // 必须拿到现有文本才能按 `range` 拼接（修前取最后一条的
                    // `text` 当整份文档，增量编辑会丢掉整个文件）。
                    let base = {
                        let docs = lock_or_recover(&self.docs, "lsp_docs");
                        docs.get(&uri).map(|d| d.text.clone()).unwrap_or_default()
                    };
                    let text = apply_content_changes(&base, &changes);
                    // CST 只重解析脏区间；HIR / 类型 / LSP 投影在文档更新时原子重建。
                    let diags = {
                        let mut docs = lock_or_recover(&self.docs, "lsp_docs");
                        docs.did_change_with_version(uri.clone(), text, version);
                        docs.get(&uri)
                            .map(|document| document.tree.snapshot.diagnostics.clone())
                            .unwrap_or_default()
                    };
                    let _ = self.publish_diagnostics_to(&uri, &diags, writer);
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                {
                    let mut docs = lock_or_recover(&self.docs, "lsp_docs");
                    docs.remove(uri);
                }
            }
            "textDocument/didSave" => {
                if let Some(uri) = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                {
                    // 保存不改变文本：直接复用文档缓存树里的诊断，不重新构建。
                    let diags = lock_or_recover(&self.docs, "lsp_docs")
                        .get(uri)
                        .map(|d| d.tree.snapshot.diagnostics.clone());
                    if let Some(diags) = diags {
                        let _ = self.publish_diagnostics_to(uri, &diags, writer);
                    }
                }
            }
            _ => {
                // 忽略未知 notification
            }
        }
        Ok(())
    }

    fn handle_request(&mut self, method: &str, params: Value) -> Result<Value, LspProtocolError> {
        match method {
            "initialize" => Ok(self.handle_initialize(params)),
            "shutdown" => {
                *lock_or_recover(&self.shutdown, "lsp_shutdown") = true;
                Ok(Value::Null)
            }
            "textDocument/hover" => self.handle_hover(params),
            "textDocument/completion" => self.handle_completion(params),
            "textDocument/definition" => self.handle_definition(params),
            "textDocument/references" => self.handle_references(params),
            "textDocument/documentSymbol" => self.handle_document_symbol(params),
            "textDocument/formatting" => self.handle_formatting(params, false),
            "textDocument/rangeFormatting" => self.handle_formatting(params, true),
            "textDocument/rename" => self.handle_rename(params),
            "textDocument/semanticTokens/full" => self.handle_semantic_tokens(params),
            "textDocument/foldingRange" => self.handle_folding_range(params),
            _ => Err(LspProtocolError::new(format!(
                "method not supported: {}",
                method
            ))),
        }
    }

    // ============================================================
    // initialize
    // ============================================================
    fn handle_initialize(&self, _params: Value) -> Value {
        // 报告 server 能力
        let mut capabilities: std::collections::BTreeMap<String, Value> =
            std::collections::BTreeMap::new();

        // textDocumentSync
        let mut tds = std::collections::BTreeMap::new();
        tds.insert("openClose".to_string(), Value::Bool(true));
        tds.insert("change".to_string(), Value::Number(2.0));
        tds.insert("save".to_string(), Value::Bool(true));
        capabilities.insert("textDocumentSync".to_string(), Value::Object(tds));

        capabilities.insert("hoverProvider".to_string(), Value::Bool(true));

        // completionProvider
        let mut cp = std::collections::BTreeMap::new();
        // v0.104.6 D195：撤掉 `":"` 这个 triggerCharacter。
        //
        // 此前 capabilities 声明 `triggerCharacters: [":"]` —— 告诉编辑器
        // 「用户一打冒号就向我请求补全」。而实测**在那个位置返回空**：
        //
        // ```text
        // 普通位置 print(x) 的 →  →  35 条
        // 紧跟 `let x: `            →   0 条
        // with 块内缩进行            →   0 条
        // ```
        //
        // 即**宣称会在某个位置提供补全，却在那里什么都不给** ——
        // 与 D175 的 `methods_of` 空集、D186 的 MCP 名字目录同族。
        // 用户每打一个冒号（类型标注 / dict 字面量 / `with` 块）都会
        // 闪一个空列表。
        //
        // **撤声明而不是补实现**：真正兑现这个触发需要一份「类型名清单」，
        // 而那必然是**第三份**要维护的名字表（已有 `Type` 枚举与
        // `typeck` 的类型名映射），正是 D175/D189 记过的那种漂移陷阱。
        // 等真要做补全时连同内容一起加，并把这行注释改回去。
        //
        // 判据 `tests/lsp_completion_trigger_honesty.rs` 是**自适应**的：
        // 它允许将来重新声明 `":"` —— 条件是那时在冒号后**确实**返回条目。
        cp.insert("triggerCharacters".to_string(), Value::Array(Vec::new()));
        capabilities.insert("completionProvider".to_string(), Value::Object(cp));

        capabilities.insert("definitionProvider".to_string(), Value::Bool(true));
        capabilities.insert("referencesProvider".to_string(), Value::Bool(true));
        capabilities.insert("documentSymbolProvider".to_string(), Value::Bool(true));
        capabilities.insert("documentFormattingProvider".to_string(), Value::Bool(true));
        capabilities.insert(
            "documentRangeFormattingProvider".to_string(),
            Value::Bool(true),
        );
        capabilities.insert("renameProvider".to_string(), Value::Bool(true));
        capabilities.insert("foldingRangeProvider".to_string(), Value::Bool(true));

        // semanticTokensProvider
        // v0.104.6 D201：legend 与 semantic.rs 里的索引**同源** ——
        // 此前两边各写各的，服务器发出的索引全部越界。
        let mut token_types = Vec::new();
        for t in super::providers::semantic::TOKEN_TYPES {
            token_types.push(Value::String_(t.to_string()));
        }
        let mut token_mods = Vec::new();
        for t in ["declaration", "definition"] {
            token_mods.push(Value::String_(t.to_string()));
        }
        let mut legend = std::collections::BTreeMap::new();
        legend.insert("tokenTypes".to_string(), Value::Array(token_types));
        legend.insert("tokenModifiers".to_string(), Value::Array(token_mods));
        let mut stp = std::collections::BTreeMap::new();
        stp.insert("legend".to_string(), Value::Object(legend));
        stp.insert("full".to_string(), Value::Bool(true));
        capabilities.insert("semanticTokensProvider".to_string(), Value::Object(stp));

        let mut server_info = std::collections::BTreeMap::new();
        server_info.insert("name".to_string(), Value::String_("mora-lsp".to_string()));
        server_info.insert(
            "version".to_string(),
            Value::String_(crate::common::version::VERSION.to_string()),
        );

        let mut result = std::collections::BTreeMap::new();
        result.insert("capabilities".to_string(), Value::Object(capabilities));
        result.insert("serverInfo".to_string(), Value::Object(server_info));
        Value::Object(result)
    }

    // ============================================================
    // 各 LSP method 的转发 — 真正逻辑在 providers 模块
    // ============================================================
    fn handle_hover(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        super::providers::hover_v3(&docs, &params)
    }

    fn handle_completion(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::completion_v3(&docs, &params))
    }

    fn handle_definition(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::definition_v3(&docs, &params))
    }

    fn handle_references(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::references_v3(&docs, &params))
    }

    fn handle_document_symbol(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::document_symbol_v3(&docs, &params))
    }

    fn handle_formatting(&self, params: Value, range: bool) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::formatting(&docs, &params, range))
    }

    fn handle_rename(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::rename_v3(&docs, &params))
    }

    fn handle_semantic_tokens(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::semantic_tokens_v3(&docs, &params))
    }

    fn handle_folding_range(&self, params: Value) -> Result<Value, LspProtocolError> {
        let docs = lock_or_recover(&self.docs, "lsp_docs");
        Ok(super::providers::folding_range_v3(&docs, &params))
    }

    // ============================================================
    // Diagnostics（typeck → LSP Diagnostic）
    // ============================================================

    fn publish_diagnostics_to<W: Write>(
        &self,
        uri: &str,
        diags: &[Diagnostic],
        writer: &mut W,
    ) -> io::Result<()> {
        let mut params = std::collections::BTreeMap::new();
        params.insert("uri".to_string(), Value::String_(uri.to_string()));
        let arr: Vec<Value> = diags
            .iter()
            .map(|d| {
                let mut m = std::collections::BTreeMap::new();
                m.insert(
                    "range".to_string(),
                    Value::Object({
                        let mut r = std::collections::BTreeMap::new();
                        r.insert(
                            "start".to_string(),
                            Value::Object({
                                let mut p = std::collections::BTreeMap::new();
                                p.insert("line".to_string(), Value::Number(d.line as f64));
                                p.insert("character".to_string(), Value::Number(d.column as f64));
                                p
                            }),
                        );
                        r.insert(
                            "end".to_string(),
                            Value::Object({
                                let mut p = std::collections::BTreeMap::new();
                                p.insert("line".to_string(), Value::Number(d.end_line as f64));
                                p.insert(
                                    "character".to_string(),
                                    Value::Number(d.end_column as f64),
                                );
                                p
                            }),
                        );
                        r
                    }),
                );
                m.insert("severity".to_string(), Value::Number(d.severity as f64));
                m.insert("source".to_string(), Value::String_(d.source.clone()));
                m.insert("message".to_string(), Value::String_(d.message.clone()));
                Value::Object(m)
            })
            .collect();
        params.insert("diagnostics".to_string(), Value::Array(arr));

        let mut notif = std::collections::BTreeMap::new();
        notif.insert("jsonrpc".to_string(), Value::String_("2.0".to_string()));
        notif.insert(
            "method".to_string(),
            Value::String_("textDocument/publishDiagnostics".to_string()),
        );
        notif.insert("params".to_string(), Value::Object(params));
        let body = Value::Object(notif).to_string();
        transport::write_message(writer, &body)
    }

    fn send_response_to<W: Write>(
        &self,
        id: Value,
        result: Option<Value>,
        err: Option<&LspProtocolError>,
        writer: &mut W,
    ) -> io::Result<()> {
        let mut msg = std::collections::BTreeMap::new();
        msg.insert("jsonrpc".to_string(), Value::String_("2.0".to_string()));
        msg.insert("id".to_string(), id);
        match (result, err) {
            (Some(r), None) => {
                msg.insert("result".to_string(), r);
            }
            (None, Some(e)) => {
                let mut err_obj = std::collections::BTreeMap::new();
                err_obj.insert("code".to_string(), Value::Number(-32603.0));
                err_obj.insert(
                    "message".to_string(),
                    Value::String_(e.message().to_string()),
                );
                msg.insert("error".to_string(), Value::Object(err_obj));
            }
            _ => {
                msg.insert("result".to_string(), Value::Null);
            }
        }
        let body = Value::Object(msg).to_string();
        transport::write_message(writer, &body)
    }
}

pub fn parse_doc_params(params: &Value) -> Option<DocumentState> {
    let td = params.get("textDocument")?;
    let uri = td.get("uri")?.as_str()?.to_string();
    let text = td.get("text")?.as_str()?.to_string();
    let version = td.get("version").and_then(|v| v.as_i64()).unwrap_or(0);
    let tree = DocumentTree::build(&text);
    Some(DocumentState {
        uri,
        text,
        version,
        parse_calls: 1,
        tree,
    })
}

/// 从 `contentChanges` 的某一条里取出 `(line, character)`。
fn pos_of(v: Option<&Value>) -> (usize, usize) {
    let p = match v {
        Some(p) => p,
        None => return (0, 0),
    };
    super::providers::position::pos_of(p.get("line"), p.get("character"))
}

/// v0.104.6 D194：按 LSP 规范应用 `contentChanges`。
///
/// 服务器在 capabilities 里声明 `textDocumentSync.change: 1`（**Incremental**），
/// 于是**带 `range` 的变更必须按范围拼接**。
///
/// 修前 `parse_change_params` 只取**最后一条**的 `text` 当作整份文档
/// （注释还写着「Full sync: 只取最后一条」）—— 全量同步下碰巧正确，
/// 但增量同步下**每个字符都会把整个文件替换掉**。实测（真实 `mora-lsp.exe`）：
///
/// ```text
/// didOpen  "let a = 1\nprint(a)\n"
/// didChange range=(0,8)-(0,9) text="2"      ← 只把 '1' 改成 '2'
///   → 文档实际变成 "2"
///   → documentSymbol 返回 []（编辑前返回 [a]）
///   → hover 在 (0,4) 报 "variable 2"
/// ```
///
/// 而全量变更（无 `range`）一切正常 —— 于是「只在真实编辑里出现」。
/// 影响：任何按声明使用增量同步的编辑器，**敲第一个键就丢掉整个文件**，
/// 之后 hover / 符号 / 诊断 / 补全全部空转。
pub fn apply_content_changes(base: &str, changes: &[Value]) -> String {
    use crate::lsp::providers::position::position_to_offset;
    let mut text = base.to_string();
    for ch in changes {
        let new_text = ch.get("text").and_then(|t| t.as_str()).unwrap_or("");
        match ch.get("range") {
            // 增量：按范围拼接
            Some(r) => {
                let (sl, sc) = pos_of(r.get("start"));
                let (el, ec) = pos_of(r.get("end"));
                let s = position_to_offset(&text, sl, sc);
                let e = position_to_offset(&text, el, ec).max(s);
                text.replace_range(s..e, new_text);
            }
            // 全量：整份替换（规范允许同一次请求里混合）
            None => text = new_text.to_string(),
        }
    }
    text
}

/// v0.104.6 D194：返回 `(uri, version, contentChanges 原样)`。
///
/// 变更**怎么应用**交给 `apply_content_changes` —— 它要按 `range` 拼接，
/// 而拼接必须基于当前文档，不能在这里就把文本定死。
pub fn parse_change_params(params: &Value) -> Option<(String, i64, Vec<Value>)> {
    let td = params.get("textDocument")?;
    let uri = td.get("uri")?.as_str()?.to_string();
    let version = td.get("version").and_then(|v| v.as_i64()).unwrap_or(0);
    let changes = params.get("contentChanges")?.as_array()?.clone();
    Some((uri, version, changes))
}

/// 消息位置中的列口径：前置闸按 Unicode scalar 计数，HIR 按字节偏移计数。
#[derive(Clone, Copy)]
enum ErrorPositionUnit {
    UnicodeScalar,
    Byte,
}

/// 把 CST / HIR 翻译阶段的语法错误消息转成一条 LSP Diagnostic。
///
/// 同时接受前置闸的 `at line L, column C` 与 HIR 的 `at L:C` 两种位置后缀，
/// 并统一映射为 LSP 的 UTF-16 列。
fn parse_error_diagnostic(msg: &str, text: &str, positions: &LspPositionIndex) -> Diagnostic {
    let (line_1, column_1, unit) = error_position(msg).unwrap_or((1, 1, ErrorPositionUnit::Byte));
    let line_0 = line_1.saturating_sub(1);
    let (start_byte, end_byte) = match unit {
        ErrorPositionUnit::UnicodeScalar => (
            positions.byte_at_scalar_column(text, line_0, column_1.saturating_sub(1)),
            positions.byte_at_scalar_column(text, line_0, column_1),
        ),
        ErrorPositionUnit::Byte => {
            let line_start = positions.line_start(line_0, text.len());
            let start = positions
                .floor_char_boundary(text, line_start.saturating_add(column_1.saturating_sub(1)));
            let end = positions.next_char_boundary(text, line_start.saturating_add(column_1));
            (start, end.max(start))
        }
    };
    let (line, column) = positions.position(start_byte);
    let (end_line, end_column) = positions.position(end_byte);
    Diagnostic {
        line,
        column,
        end_line,
        end_column,
        severity: 1, // Error
        message: msg.to_string(),
        source: "mora-parser".to_string(),
        structured: None,
    }
}

fn error_position(message: &str) -> Option<(usize, usize, ErrorPositionUnit)> {
    if let Some(index) = message.find("at line ") {
        let rest = &message[index + "at line ".len()..];
        let line = leading_number(rest)?;
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        let rest = rest.strip_prefix(',')?.trim_start();
        let rest = rest.strip_prefix("column ")?;
        return Some((
            line,
            leading_number(rest)?,
            ErrorPositionUnit::UnicodeScalar,
        ));
    }
    if let Some(index) = message.rfind(" at ") {
        let rest = &message[index + " at ".len()..];
        let line = leading_number(rest)?;
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        let column = leading_number(rest.strip_prefix(':')?)?;
        return Some((line, column, ErrorPositionUnit::Byte));
    }
    let line = ["line ", "第 "]
        .iter()
        .find_map(|marker| leading_number(&message[message.find(marker)? + marker.len()..]))?;
    Some((line, 1, ErrorPositionUnit::UnicodeScalar))
}

fn leading_number(text: &str) -> Option<usize> {
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty())
        .then(|| digits.parse::<usize>().ok())
        .flatten()
}

fn diagnostic_body(message: &str) -> &str {
    let message = message.strip_prefix("E1001: ").unwrap_or(message);
    if let Some(index) = message.rfind(" at line ") {
        return &message[..index];
    }
    if let Some(index) = message.rfind(" at ") {
        let suffix = &message[index + " at ".len()..];
        let (line, column) = suffix.split_once(':').unwrap_or((suffix, ""));
        if !line.is_empty()
            && !column.is_empty()
            && line.chars().all(|c| c.is_ascii_digit())
            && column.chars().all(|c| c.is_ascii_digit())
        {
            return &message[..index];
        }
    }
    message
}

fn diagnostics_are_duplicates(left: &Diagnostic, right: &Diagnostic) -> bool {
    if left.line != right.line || left.column != right.column {
        return false;
    }
    let left_body = diagnostic_body(&left.message);
    let right_body = diagnostic_body(&right.message);
    left_body == right_body
        || (matches!(left_body, "unexpected token in CST" | "invalid token")
            && has_compact_position_suffix(&right.message))
}

fn has_compact_position_suffix(message: &str) -> bool {
    let Some(index) = message.rfind(" at ") else {
        return false;
    };
    let suffix = &message[index + " at ".len()..];
    let Some((line, column)) = suffix.split_once(':') else {
        return false;
    };
    !line.is_empty()
        && !column.is_empty()
        && line.chars().all(|c| c.is_ascii_digit())
        && column.chars().all(|c| c.is_ascii_digit())
}

/// 类型诊断 → LSP Diagnostic（expected / actual / hint 拼进 message，range 按 UTF-16 列给）。
fn type_error_diagnostic(
    error: &TypeError,
    source_id: crate::common::ids::SourceId,
    text: &str,
    positions: &LspPositionIndex,
) -> Diagnostic {
    let line_0 = error.line.saturating_sub(1);
    let col_0 = error.column.saturating_sub(1);
    let line_start = positions.line_start(line_0, text.len());
    let start_byte = positions.floor_char_boundary(text, line_start.saturating_add(col_0));
    let end_byte = positions.next_char_boundary(text, start_byte.saturating_add(1));
    let (line, column) = positions.position(start_byte);
    let (end_line, end_column) = positions.position(end_byte);
    let mut message = error.message.clone();
    if error.expected.is_some() || error.actual.is_some() || error.hint.is_some() {
        message.push('\n');
        if let Some(expected) = &error.expected {
            message.push_str(&format!("  expected: {}\n", expected));
        }
        if let Some(actual) = &error.actual {
            message.push_str(&format!("  actual:   {}\n", actual));
        }
        if let Some(hint) = &error.hint {
            message.push_str(&format!("  hint:     {}\n", hint));
        }
        message = message.trim_end_matches('\n').to_string();
    }
    let span = crate::common::span::SourceSpan::new(
        source_id,
        start_byte,
        end_byte.max(start_byte.saturating_add(1)),
    );
    let code = error
        .diagnostic
        .as_ref()
        .map(|diagnostic| diagnostic.code.clone())
        .unwrap_or_else(|| "E3001".to_string());
    let mut structured = crate::common::diagnostic::Diagnostic::new(
        code,
        crate::common::diagnostic::Severity::Error,
        error.message.clone(),
        span,
    );
    structured
        .labels
        .push(crate::common::diagnostic::Label::primary(
            span,
            error.message.clone(),
        ));
    if let Some(expected) = &error.expected {
        structured.notes.push(format!("expected: {expected}"));
    }
    if let Some(actual) = &error.actual {
        structured.notes.push(format!("actual: {actual}"));
    }
    if let Some(hint) = &error.hint {
        structured.notes.push(format!("hint: {hint}"));
    }
    Diagnostic {
        line,
        column,
        end_line,
        end_column,
        severity: 1,
        message,
        source: "mora-typeck".to_string(),
        structured: Some(structured),
    }
}

/// 缓存树里的全部诊断：CST/语法错误在前，HIR 边界诊断保留源码区间，类型诊断随后。
pub(crate) fn diagnostics_from_tree(tree: &DocumentTree, text: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let positions = (!tree.cst_diagnostics.is_empty()
        || !tree.hir_diagnostics.is_empty()
        || !tree.syntax_errors.is_empty()
        || !tree.type_errors.is_empty())
    .then(|| LspPositionIndex::new(text));
    let cst_diagnostics: Vec<Diagnostic> = positions
        .as_ref()
        .map(|positions| {
            tree.cst_diagnostics
                .iter()
                .map(|diagnostic| {
                    source_diagnostic(diagnostic, tree.cst.source_id(), positions, "mora-parser")
                })
                .collect()
        })
        .unwrap_or_default();
    out.extend(cst_diagnostics.iter().cloned());
    out.extend(tree.syntax_errors.iter().filter_map(|message| {
        let positions = positions.as_ref()?;
        let diagnostic = parse_error_diagnostic(message, text, positions);
        (!cst_diagnostics
            .iter()
            .any(|cst| diagnostics_are_duplicates(cst, &diagnostic)))
        .then_some(diagnostic)
    }));
    if let Some(positions) = &positions {
        out.extend(tree.hir_diagnostics.iter().map(|diagnostic| {
            source_diagnostic(diagnostic, tree.cst.source_id(), positions, "mora-hir")
        }));
    }
    if let Some(positions) = &positions {
        out.extend(
            tree.type_errors
                .iter()
                .map(|error| match &error.diagnostic {
                    Some(diagnostic) => source_diagnostic(
                        diagnostic,
                        tree.cst.source_id(),
                        positions,
                        "mora-typeck",
                    ),
                    None => type_error_diagnostic(error, tree.cst.source_id(), text, positions),
                }),
        );
    }
    out
}

fn lsp_severity(severity: crate::common::diagnostic::Severity) -> u8 {
    match severity {
        crate::common::diagnostic::Severity::Error => 1,
        crate::common::diagnostic::Severity::Warning => 2,
        crate::common::diagnostic::Severity::Information => 3,
        crate::common::diagnostic::Severity::Hint => 4,
    }
}

fn source_diagnostic(
    diagnostic: &crate::common::diagnostic::Diagnostic,
    source_id: crate::common::ids::SourceId,
    positions: &LspPositionIndex,
    source: &str,
) -> Diagnostic {
    let span = diagnostic.span;
    let (start_position, end_position) = if span.source_id() == source_id {
        let start = span.start();
        let end = span.end().max(start);
        (positions.position(start), positions.position(end))
    } else {
        ((0, 0), (0, 0))
    };
    let mut message = format!("{}: {}", diagnostic.code, diagnostic.message);
    for label in &diagnostic.labels {
        message.push_str(&format!(
            "; {} {} {}..{}: {}",
            if label.primary {
                "primary"
            } else {
                "secondary"
            },
            label.span.source_id().get(),
            label.span.start(),
            label.span.end(),
            label.message
        ));
    }
    for note in &diagnostic.notes {
        message.push_str(&format!("; {note}"));
    }
    Diagnostic {
        line: start_position.0,
        column: start_position.1,
        end_line: end_position.0,
        end_column: end_position.1,
        severity: lsp_severity(diagnostic.severity),
        message,
        source: source.to_string(),
        structured: Some(diagnostic.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个 JSON 对象。
    fn obj(entries: Vec<(&str, Value)>) -> Value {
        let mut map = std::collections::BTreeMap::new();
        for (key, value) in entries {
            map.insert(key.to_string(), value);
        }
        Value::Object(map)
    }

    fn str_value(text: &str) -> Value {
        Value::String_(text.to_string())
    }

    fn num(value: f64) -> Value {
        Value::Number(value)
    }

    fn request(id: i64, method: &str, params: Value) -> Value {
        obj(vec![
            ("jsonrpc", str_value("2.0")),
            ("id", num(id as f64)),
            ("method", str_value(method)),
            ("params", params),
        ])
    }

    #[test]
    fn protocol_errors_keep_jsonrpc_code_and_message() {
        let mut server = Server::new();
        let mut out = Vec::new();
        server
            .handle_message_to(request(7, "textDocument/unknown", Value::Null), &mut out)
            .expect("error response must be written");
        let raw = String::from_utf8(out).expect("LSP output is UTF-8");
        let (_, body) = raw.split_once("\r\n\r\n").expect("LSP frame");
        let response = Parser::new(body).parse_value().expect("response JSON");
        let error = response.get("error").expect("JSON-RPC error");
        assert!(
            matches!(error.get("code"), Some(Value::Number(code)) if *code == -32603.0),
            "unexpected JSON-RPC error code: {error:?}"
        );
        assert_eq!(
            error.get("message").and_then(Value::as_str),
            Some("method not supported: textDocument/unknown")
        );
    }

    #[test]
    fn hover_provider_errors_preserve_exact_messages() {
        let docs = std::collections::HashMap::new();
        for (params, expected) in [
            (Value::Null, "missing textDocument.uri"),
            (
                obj(vec![(
                    "textDocument",
                    obj(vec![("uri", str_value("file:///missing"))]),
                )]),
                "missing position",
            ),
            (
                obj(vec![
                    (
                        "textDocument",
                        obj(vec![("uri", str_value("file:///missing"))]),
                    ),
                    (
                        "position",
                        obj(vec![("line", num(0.0)), ("character", num(0.0))]),
                    ),
                ]),
                "document not found",
            ),
        ] {
            let error = super::super::providers::hover_v3(&docs, &params)
                .expect_err("invalid hover request must fail");
            assert_eq!(error.message(), expected);
        }
    }

    #[test]
    fn hir_diagnostic_uses_source_span_for_lsp_range() {
        let text = "\nlet x: Unknown = 2";
        let diagnostics = diagnostics_from_tree(&DocumentTree::build(text), text);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("E2001"))
            .expect("HIR diagnostic");
        assert_eq!(diagnostic.line, 1);
        assert_eq!(diagnostic.column, 7);
        assert_eq!(diagnostic.end_line, 1);
        assert_eq!(diagnostic.end_column, 15);
    }

    #[test]
    fn type_error_diagnostic_maps_byte_column_to_utf16() {
        let text = "let x = \"😀\" + undefined";
        let diagnostics = diagnostics_from_tree(&DocumentTree::build(text), text);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.source == "mora-typeck")
            .expect("type error diagnostic");
        assert_eq!(
            (
                diagnostic.line,
                diagnostic.column,
                diagnostic.end_line,
                diagnostic.end_column
            ),
            (0, 15, 0, 16)
        );
    }

    #[test]
    fn required_invalid_field_type_keeps_structured_e2001_range() {
        let text = "struct S {\n  value: Unknown\n}\n";
        let diagnostics = diagnostics_from_tree(&DocumentTree::build(text), text);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| {
                diagnostic.source == "mora-hir"
                    && diagnostic.message.contains("'Unknown' is a recovery value")
            })
            .expect("structured required-type diagnostic");
        assert_eq!(
            (
                diagnostic.line,
                diagnostic.column,
                diagnostic.end_line,
                diagnostic.end_column
            ),
            (1, 9, 1, 16)
        );
    }

    #[test]
    fn hir_style_error_diagnostic_maps_byte_column_to_utf16() {
        let text = "let 😀 = 1 as dyn\n";
        let positions = LspPositionIndex::new(text);
        let diagnostic = parse_error_diagnostic("as dyn 缺少 trait 名 at 1:17", text, &positions);
        assert_eq!(diagnostic.line, 0);
        assert_eq!(diagnostic.column, 14);
        assert_eq!(diagnostic.end_line, 0);
        assert_eq!(diagnostic.end_column, 15);
    }

    #[test]
    fn invalid_as_dyn_trait_diagnostic_is_published_with_source_range() {
        let uri = "file:///tmp/r1_5_invalid_as_dyn.mora";
        let text = "let x = 1 as dyn Unknown\n";
        let mut server = Server::new();
        let mut out = Vec::new();
        let open = obj(vec![
            ("jsonrpc", str_value("2.0")),
            ("method", str_value("textDocument/didOpen")),
            (
                "params",
                obj(vec![(
                    "textDocument",
                    obj(vec![
                        ("uri", str_value(uri)),
                        ("languageId", str_value("mora")),
                        ("version", num(1.0)),
                        ("text", str_value(text)),
                    ]),
                )]),
            ),
        ]);
        server.handle_message_to(open, &mut out).expect("didOpen");

        let raw = String::from_utf8(out).expect("LSP output is UTF-8");
        let (_, body) = raw.split_once("\r\n\r\n").expect("LSP frame");
        let notification = Parser::new(body)
            .parse_value()
            .expect("published diagnostic JSON");
        assert_eq!(
            notification.get("method").and_then(Value::as_str),
            Some("textDocument/publishDiagnostics")
        );
        let diagnostics = notification
            .get("params")
            .and_then(|params| params.get("diagnostics"))
            .and_then(Value::as_array)
            .expect("published diagnostics");
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| {
                diagnostic
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains("E2001"))
            })
            .expect("published E2001 diagnostic");
        assert_eq!(
            diagnostic.get("source").and_then(Value::as_str),
            Some("mora-hir")
        );
        let range = diagnostic.get("range").expect("diagnostic range");
        let start = range.get("start").expect("range start");
        let end = range.get("end").expect("range end");
        assert_eq!(pos_of(Some(start)), (0, 17));
        assert_eq!(pos_of(Some(end)), (0, 24));
    }

    #[test]
    fn hir_diagnostic_span_mapping_handles_multiple_unicode_prefixes() {
        let text = "\"😀\" as dyn Unknown\n\"é\" as dyn Error\n";
        let diagnostics = diagnostics_from_tree(&DocumentTree::build(text), text);
        let ranges: Vec<_> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.source == "mora-hir")
            .map(|diagnostic| {
                (
                    diagnostic.line,
                    diagnostic.column,
                    diagnostic.end_line,
                    diagnostic.end_column,
                )
            })
            .collect();
        assert_eq!(ranges, vec![(0, 12, 0, 19), (1, 11, 1, 16)]);
    }

    /// 一个带类型错误的程序：hover / 补全 / 定义 / 引用 / 重命名 / 符号 /
    /// 语义高亮 / 折叠都必须在**不重建前端树**的前提下给出结果。
    #[test]
    fn requests_read_the_cached_tree_without_rebuilding_it() {
        let uri = "file:///tmp/c2b_lsp_cache.mora";
        let text = "let alpha: Int = 1\nlet beta = alpha + 2\nfn add(x: Int) -> Int\n  x + 1\n\nif beta > 1\n  add(beta)\n";
        let mut server = Server::new();
        let mut out = Vec::new();
        let before = crate::lsp::document::build_counts();
        let open = obj(vec![
            ("jsonrpc", str_value("2.0")),
            ("method", str_value("textDocument/didOpen")),
            (
                "params",
                obj(vec![(
                    "textDocument",
                    obj(vec![
                        ("uri", str_value(uri)),
                        ("languageId", str_value("mora")),
                        ("version", num(1.0)),
                        ("text", str_value(text)),
                    ]),
                )]),
            ),
        ]);
        server.handle_message_to(open, &mut out).expect("didOpen");
        let after_open = crate::lsp::document::build_counts();
        assert_eq!(after_open.0, before.0 + 1, "didOpen 应全量解析一次");
        assert_eq!(after_open.1, before.1 + 1, "didOpen 应翻译 HIR 一次");
        assert_eq!(after_open.2, before.2 + 1, "didOpen 应推断一次");

        let position = obj(vec![("line", num(1.0)), ("character", num(4.0))]);
        let doc_ref = obj(vec![("uri", str_value(uri))]);
        let requests = vec![
            request(
                1,
                "textDocument/hover",
                obj(vec![
                    ("textDocument", doc_ref.clone()),
                    ("position", position.clone()),
                ]),
            ),
            request(
                2,
                "textDocument/completion",
                obj(vec![
                    ("textDocument", doc_ref.clone()),
                    ("position", position.clone()),
                ]),
            ),
            request(
                3,
                "textDocument/definition",
                obj(vec![
                    ("textDocument", doc_ref.clone()),
                    ("position", position.clone()),
                ]),
            ),
            request(
                4,
                "textDocument/references",
                obj(vec![
                    ("textDocument", doc_ref.clone()),
                    ("position", position.clone()),
                    (
                        "context",
                        obj(vec![("includeDeclaration", Value::Bool(true))]),
                    ),
                ]),
            ),
            request(
                5,
                "textDocument/documentSymbol",
                obj(vec![("textDocument", doc_ref.clone())]),
            ),
            request(
                6,
                "textDocument/semanticTokens/full",
                obj(vec![("textDocument", doc_ref.clone())]),
            ),
            request(
                7,
                "textDocument/foldingRange",
                obj(vec![("textDocument", doc_ref.clone())]),
            ),
            request(
                8,
                "textDocument/formatting",
                obj(vec![
                    ("textDocument", doc_ref.clone()),
                    (
                        "options",
                        obj(vec![
                            ("tabSize", num(2.0)),
                            ("insertSpaces", Value::Bool(true)),
                        ]),
                    ),
                ]),
            ),
            request(
                9,
                "textDocument/rename",
                obj(vec![
                    ("textDocument", doc_ref.clone()),
                    ("position", position.clone()),
                    ("newName", str_value("gamma")),
                ]),
            ),
        ];
        for message in requests {
            server
                .handle_message_to(message, &mut out)
                .expect("request");
        }
        let after_requests = crate::lsp::document::build_counts();
        assert_eq!(
            after_requests, after_open,
            "请求期不得重新解析 / 翻译 HIR / 推断（缓存树必须复用）"
        );
    }

    #[test]
    fn formatting_requests_do_not_rebuild_formatter_cst() {
        let uri = "file:///tmp/c4_v2_no_reparse.mora";
        let docs = std::collections::HashMap::from([(
            uri.to_string(),
            DocumentState::for_test(uri, "let x=--1 // keep\n"),
        )]);
        let document = obj(vec![("uri", str_value(uri))]);
        let before = crate::lsp::document::formatter_cst_build_count();

        let whole_document = crate::lsp::providers::formatting(
            &docs,
            &obj(vec![("textDocument", document.clone())]),
            false,
        );
        let whole_edits = whole_document.as_array().expect("formatting edits");
        assert_eq!(whole_edits.len(), 1);
        assert_eq!(
            whole_edits[0].get("newText").and_then(Value::as_str),
            Some("let x = - -1 // keep\n")
        );

        let range = obj(vec![
            (
                "start",
                obj(vec![("line", num(0.0)), ("character", num(0.0))]),
            ),
            (
                "end",
                obj(vec![("line", num(0.0)), ("character", num(100.0))]),
            ),
        ]);
        let ranged = crate::lsp::providers::formatting(
            &docs,
            &obj(vec![("textDocument", document), ("range", range)]),
            true,
        );
        let range_edits = ranged.as_array().expect("range formatting edits");
        assert_eq!(range_edits.len(), 1);
        assert_eq!(
            range_edits[0].get("newText").and_then(Value::as_str),
            Some("let x = - -1 // keep")
        );
        assert_eq!(
            crate::lsp::document::formatter_cst_build_count(),
            before,
            "formatting must read the cached v2 CST without rebuilding it"
        );
    }

    #[test]
    fn handle_notification_without_id_no_panic() {
        // v0.34: 没有 id 的 JSON-RPC notification 不应 panic
        let mut server = Server::new();
        let msg = Value::Object({
            let mut m = std::collections::BTreeMap::new();
            m.insert(
                "method".to_string(),
                Value::String_("initialized".to_string()),
            );
            m
        });
        // 不应 panic
        let mut out = Vec::new();
        server.handle_message_to(msg, &mut out).unwrap();
    }
}
