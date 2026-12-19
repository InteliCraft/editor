//! A small scripted language server for tests (feature `test-support`).
//!
//! It speaks real framed JSON-RPC over any byte stream, so it can run
//! in-process over [`pipe`](crate::rpc::pipe::pipe) or as a subprocess over
//! stdio. Behaviour:
//!
//! - `initialize` advertises incremental sync, completion (trigger `.`),
//!   hover, definition, code actions, inlay hints and semantic tokens.
//! - `initialized` makes the server create a progress token, report begin and
//!   end of "Indexing", and ask for `workspace/configuration`.
//! - Every open or change publishes one warning per `TODO` in the text.
//! - The code action replaces the first `TODO` with `DONE`.
//! - The notification `fake/crash` makes the server stop without `exit`.
//! - With [`FakeServerOptions::rename`], `textDocument/prepareRename` and
//!   `textDocument/rename` rename the word at the position in the document.
//! - [`FakeServerOptions::content_modified_once`] answers the first request
//!   of each listed method with ContentModified (-32801), as rust-analyzer
//!   does when a change arrives while it computes the answer.

use std::collections::HashMap;

use futures::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use serde_json::{Value, json};

use crate::framing::{FrameDecoder, encode_frame};

/// How the fake server's run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeServerExit {
    /// `exit` after `shutdown`.
    Clean,
    /// `fake/crash` or the input closed.
    Crashed,
}

/// Optional behaviour of the fake server.
#[derive(Debug, Clone, Default)]
pub struct FakeServerOptions {
    /// Advertise and answer `textDocument/prepareRename` and
    /// `textDocument/rename`.
    pub rename: bool,
    /// Methods whose first request fails with ContentModified (-32801).
    pub content_modified_once: Vec<String>,
}

/// Run the fake server until `exit`, `fake/crash` or end of input.
pub async fn run_fake_server<R, W>(reader: R, writer: W) -> anyhow::Result<FakeServerExit>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_fake_server_with(reader, writer, FakeServerOptions::default()).await
}

/// [`run_fake_server`] with `options`.
pub async fn run_fake_server_with<R, W>(
    mut reader: R,
    mut writer: W,
    options: FakeServerOptions,
) -> anyhow::Result<FakeServerExit>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut decoder = FrameDecoder::new();
    let mut buffer = vec![0u8; 8192];
    let mut documents: HashMap<String, String> = HashMap::new();
    let mut shutdown = false;
    let mut to_fail = options.content_modified_once.clone();
    loop {
        while let Some(frame) = decoder.next_frame()? {
            let message: Value = serde_json::from_slice(&frame)?;
            let mut out = Vec::new();
            let failed = message["method"].as_str().and_then(|method| {
                let at = to_fail.iter().position(|fail| fail == method)?;
                Some(to_fail.remove(at))
            });
            let exit = match failed {
                Some(_) => {
                    out.push(json!({
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "error": { "code": -32801, "message": "content modified" }
                    }));
                    None
                }
                None => handle(&message, &options, &mut documents, &mut shutdown, &mut out),
            };
            for reply in out {
                writer
                    .write_all(&encode_frame(&serde_json::to_vec(&reply)?))
                    .await?;
            }
            writer.flush().await?;
            if let Some(exit) = exit {
                let _ = writer.close().await;
                return Ok(exit);
            }
        }
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            return Ok(FakeServerExit::Crashed);
        }
        decoder.push(&buffer[..n]);
    }
}

fn handle(
    message: &Value,
    options: &FakeServerOptions,
    documents: &mut HashMap<String, String>,
    shutdown: &mut bool,
    out: &mut Vec<Value>,
) -> Option<FakeServerExit> {
    let Some(method) = message["method"].as_str() else {
        return None; // a response to one of our requests
    };
    let params = &message["params"];
    let id = message.get("id").cloned();
    let respond = |out: &mut Vec<Value>, result: Value| {
        out.push(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    };
    match method {
        "initialize" => respond(out, {
            let mut result = json!({
                "capabilities": {
                    "textDocumentSync": { "openClose": true, "change": 2, "save": { "includeText": true } },
                    "completionProvider": { "triggerCharacters": ["."] },
                    "hoverProvider": true,
                    "definitionProvider": true,
                    "codeActionProvider": true,
                    "inlayHintProvider": true,
                    "documentHighlightProvider": true,
                    "signatureHelpProvider": { "triggerCharacters": ["("], "retriggerCharacters": [","] },
                    "callHierarchyProvider": true,
                    "typeHierarchyProvider": true,
                    "workspace": { "fileOperations": { "willRename": { "filters": [{ "pattern": { "glob": "**/*.rs" } }] } } },
                    "semanticTokensProvider": {
                        "legend": { "tokenTypes": ["keyword", "function"], "tokenModifiers": [] },
                        "full": true,
                        "range": true
                    }
                },
                "serverInfo": { "name": "fake-lsp", "version": "1" }
            });
            if options.rename {
                result["capabilities"]["renameProvider"] = json!({ "prepareProvider": true });
            }
            result
        }),
        "initialized" => {
            out.push(json!({ "jsonrpc": "2.0", "id": "progress-1", "method": "window/workDoneProgress/create", "params": { "token": "indexing" } }));
            out.push(json!({ "jsonrpc": "2.0", "method": "$/progress", "params": { "token": "indexing", "value": { "kind": "begin", "title": "Indexing", "percentage": 0 } } }));
            out.push(json!({ "jsonrpc": "2.0", "method": "$/progress", "params": { "token": "indexing", "value": { "kind": "end" } } }));
            out.push(json!({ "jsonrpc": "2.0", "id": "config-1", "method": "workspace/configuration", "params": { "items": [{ "section": "fake" }] } }));
        }
        "textDocument/didOpen" => {
            let uri = params["textDocument"]["uri"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let text = params["textDocument"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let version = params["textDocument"]["version"].clone();
            documents.insert(uri.clone(), text);
            out.push(diagnostics(&uri, &documents[&uri], version));
        }
        "textDocument/didChange" => {
            let uri = params["textDocument"]["uri"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let version = params["textDocument"]["version"].clone();
            let text = documents.entry(uri.clone()).or_default();
            for change in params["contentChanges"].as_array().into_iter().flatten() {
                let new_text = change["text"].as_str().unwrap_or_default();
                match change.get("range") {
                    Some(range) => {
                        let start = offset(text, &range["start"]);
                        let end = offset(text, &range["end"]);
                        text.replace_range(start..end, new_text);
                    }
                    None => *text = new_text.to_owned(),
                }
            }
            out.push(diagnostics(&uri, text, version));
        }
        "textDocument/didClose" => {
            let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
            documents.remove(uri);
        }
        "textDocument/completion" => {
            let line = params["position"]["line"].as_u64().unwrap_or(0);
            respond(
                out,
                json!({
                    "isIncomplete": false,
                    "items": [
                        { "label": "alpha", "kind": 3 },
                        { "label": format!("line{line}"), "kind": 6, "insertText": "line$0", "insertTextFormat": 2 }
                    ]
                }),
            );
        }
        "textDocument/hover" => {
            let position = &params["position"];
            respond(
                out,
                json!({ "contents": { "kind": "markdown", "value": format!("**hover** {}:{}", position["line"], position["character"]) } }),
            );
        }
        "textDocument/definition" => {
            let uri = &params["textDocument"]["uri"];
            respond(
                out,
                json!([{ "uri": uri, "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } } }]),
            );
        }
        "textDocument/codeAction" => {
            let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
            let text = documents.get(uri).cloned().unwrap_or_default();
            let actions = match todo_ranges(&text).first() {
                Some(range) => json!([{
                    "title": "Replace TODO with DONE",
                    "kind": "quickfix",
                    "edit": { "changes": { uri: [{ "range": range, "newText": "DONE" }] } }
                }]),
                None => json!([]),
            };
            respond(out, actions);
        }
        "textDocument/documentHighlight" => {
            // Every occurrence of the word at the position; the first is the write.
            let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
            let text = documents.get(uri).cloned().unwrap_or_default();
            let ranges = word_ranges(&text, offset(&text, &params["position"]));
            let highlights: Vec<Value> = ranges
                .iter()
                .enumerate()
                .map(|(i, range)| json!({ "range": range, "kind": if i == 0 { 3 } else { 2 } }))
                .collect();
            respond(out, Value::Array(highlights));
        }
        "textDocument/signatureHelp" => respond(
            out,
            json!({
                "signatures": [{
                    "label": "fn add(a: i32, b: i32) -> i32",
                    "parameters": [{ "label": [7, 13] }, { "label": [15, 21] }]
                }],
                "activeSignature": 0,
                "activeParameter": params["position"]["character"].as_u64().unwrap_or(0) % 2
            }),
        ),
        "textDocument/prepareCallHierarchy" | "textDocument/prepareTypeHierarchy" => {
            let uri = &params["textDocument"]["uri"];
            respond(out, json!([hierarchy_item("root", uri)]));
        }
        "callHierarchy/incomingCalls" => {
            let uri = &params["item"]["uri"];
            let range = json!({ "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 8 } });
            respond(
                out,
                json!([{ "from": hierarchy_item("caller", uri), "fromRanges": [range] }]),
            );
        }
        "callHierarchy/outgoingCalls" => {
            let uri = &params["item"]["uri"];
            let range = json!({ "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 8 } });
            respond(
                out,
                json!([{ "to": hierarchy_item("callee", uri), "fromRanges": [range] }]),
            );
        }
        "typeHierarchy/supertypes" => respond(
            out,
            json!([hierarchy_item("Super", &params["item"]["uri"])]),
        ),
        "typeHierarchy/subtypes" => {
            respond(out, json!([hierarchy_item("Sub", &params["item"]["uri"])]))
        }
        "workspace/willRenameFiles" => {
            // Rewrite the old file stem to the new one in every open document.
            let mut changes = serde_json::Map::new();
            for file in params["files"].as_array().into_iter().flatten() {
                let stem = |uri: &Value| {
                    let uri = uri.as_str().unwrap_or_default();
                    let name = uri.rsplit('/').next().unwrap_or_default();
                    name.split('.').next().unwrap_or_default().to_owned()
                };
                let (old, new) = (stem(&file["oldUri"]), stem(&file["newUri"]));
                for (uri, text) in documents.iter() {
                    let edits: Vec<Value> = word_occurrences(text, &old)
                        .into_iter()
                        .map(|range| json!({ "range": range, "newText": new }))
                        .collect();
                    if !edits.is_empty() {
                        changes.insert(uri.clone(), Value::Array(edits));
                    }
                }
            }
            respond(out, json!({ "changes": changes }));
        }
        "textDocument/prepareRename" if options.rename => {
            let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
            let text = documents.get(uri).cloned().unwrap_or_default();
            let at = offset(&text, &params["position"]);
            let range = word_ranges(&text, at).into_iter().find(|range| {
                offset(&text, &range["start"]) <= at && at <= offset(&text, &range["end"])
            });
            respond(out, range.unwrap_or(Value::Null));
        }
        "textDocument/rename" if options.rename => {
            let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
            let text = documents.get(uri).cloned().unwrap_or_default();
            let new_name = params["newName"].clone();
            let edits: Vec<Value> = word_ranges(&text, offset(&text, &params["position"]))
                .into_iter()
                .map(|range| json!({ "range": range, "newText": new_name }))
                .collect();
            respond(out, json!({ "changes": { uri: edits } }));
        }
        "textDocument/inlayHint" => respond(
            out,
            json!([{ "position": params["range"]["start"], "label": ": i32", "kind": 1 }]),
        ),
        "textDocument/semanticTokens/full" | "textDocument/semanticTokens/range" => {
            respond(out, json!({ "data": [0, 0, 2, 0, 0] }))
        }
        "shutdown" => {
            *shutdown = true;
            respond(out, Value::Null);
        }
        "exit" => {
            return Some(if *shutdown {
                FakeServerExit::Clean
            } else {
                FakeServerExit::Crashed
            });
        }
        "fake/crash" => return Some(FakeServerExit::Crashed),
        _ if id.is_some() => out.push(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("unhandled {method}") }
        })),
        _ => {}
    }
    None
}

fn diagnostics(uri: &str, text: &str, version: Value) -> Value {
    let diagnostics: Vec<Value> = todo_ranges(text)
        .into_iter()
        .map(|range| json!({ "range": range, "severity": 2, "source": "fake", "message": "TODO found" }))
        .collect();
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": { "uri": uri, "version": version, "diagnostics": diagnostics }
    })
}

fn hierarchy_item(name: &str, uri: &Value) -> Value {
    let range =
        json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } });
    json!({ "name": name, "kind": 12, "uri": uri, "range": range, "selectionRange": range })
}

/// The ranges of every whole-word occurrence of the identifier at `at`.
fn word_ranges(text: &str, at: usize) -> Vec<Value> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| at + i);
    if start == end {
        return Vec::new();
    }
    word_occurrences(text, &text[start..end])
}

fn word_occurrences(text: &str, word: &str) -> Vec<Value> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if word.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        for (byte, _) in line.match_indices(word) {
            let before = line[..byte].chars().next_back();
            let after = line[byte + word.len()..].chars().next();
            if before.is_some_and(is_word) || after.is_some_and(is_word) {
                continue;
            }
            let character = line[..byte].encode_utf16().count();
            let length = word.encode_utf16().count();
            ranges.push(json!({
                "start": { "line": line_number, "character": character },
                "end": { "line": line_number, "character": character + length }
            }));
        }
    }
    ranges
}

fn todo_ranges(text: &str) -> Vec<Value> {
    let mut ranges = Vec::new();
    for (line, content) in text.split('\n').enumerate() {
        let mut from = 0;
        while let Some(found) = content[from..].find("TODO") {
            let start = content[..from + found].encode_utf16().count();
            ranges.push(json!({
                "start": { "line": line, "character": start },
                "end": { "line": line, "character": start + 4 }
            }));
            from += found + 4;
        }
    }
    ranges
}

/// Byte offset of an LSP (UTF-16) position.
fn offset(text: &str, position: &Value) -> usize {
    let line = position["line"].as_u64().unwrap_or(0) as usize;
    let character = position["character"].as_u64().unwrap_or(0) as usize;
    let line_start: usize = text
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>()
        .min(text.len());
    let rest = &text[line_start..];
    let mut units = 0;
    for (index, ch) in rest.char_indices() {
        if units >= character || ch == '\n' {
            return line_start + index;
        }
        units += ch.len_utf16();
    }
    text.len()
}
