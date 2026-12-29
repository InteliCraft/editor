//! An opt-in stdio MCP endpoint for editor metadata. It has no project,
//! process-launch, edit or network tools. Never log to stdout.
use plugin_host::{PluginHostConfig, PluginManifest};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const VERSION: &str = "2025-11-25";
const MAX_REQUEST: u64 = 1024 * 1024;

fn languages() -> Value {
    Value::Array(editor::builtin_languages().into_iter().map(|lang|json!({
        "id": lang.id().as_str(), "name":lang.name().as_str(),
        "extensions": lang.extension_list().iter().map(|s|s.as_str()).collect::<Vec<_>>(),
        "highlighting":lang.grammar_name().is_some()
    })).collect())
}

fn plugins() -> Value {
    let config = PluginHostConfig::for_user();
    let mut entries = vec![];
    if let Some(dir) = config.plugins_dir()
        && let Ok(files) = std::fs::read_dir(dir)
    {
        for entry in files.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path().join("plugin.toml");
            if path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MAX_REQUEST)
                && let Ok(text) = std::fs::read_to_string(path)
                && let Ok(manifest) = PluginManifest::parse(&text)
                && entry.file_name() == manifest.id()
            {
                entries.push(json!({"id":manifest.id(),"version":manifest.version().to_string()}));
            }
        }
    }
    entries.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Value::Array(entries)
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Initial,
    Negotiating,
    Ready,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn handle(phase: &mut Phase, request: &Value) -> Option<Value> {
    let id = &request["id"];
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return Some(error(id, -32600, "Invalid request"));
    }
    let method = request["method"].as_str()?;
    if request.get("id").is_none() {
        if method == "notifications/initialized" && *phase == Phase::Negotiating {
            *phase = Phase::Ready;
        }
        return None;
    }
    if !id.is_string() && !id.is_number() {
        return Some(error(&Value::Null, -32600, "Invalid request id"));
    }
    let result = match method {
        "initialize" if *phase == Phase::Initial => {
            *phase = Phase::Negotiating;
            json!({"protocolVersion":VERSION, "capabilities":{"tools":{}},
                "serverInfo":{"name":"intelicraft","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if *phase != Phase::Ready => return Some(error(id, -32002, "Initialize first")),
        "tools/list" => {
            let schema = json!({"type":"object","properties":{},"additionalProperties":false});
            json!({"tools":[
                {"name":"list_languages","description":"List built-in languages, extensions and syntax highlighting support.","inputSchema":schema,"annotations":{"readOnlyHint":true}},
                {"name":"list_plugins","description":"List installed Intelicraft plugin IDs and versions.","inputSchema":schema,"annotations":{"readOnlyHint":true}}
            ]})
        }
        "tools/call" => {
            if request["params"]
                .get("arguments")
                .is_some_and(|args| !args.as_object().is_some_and(|a| a.is_empty()))
            {
                return Some(error(id, -32602, "This tool accepts no arguments"));
            }
            let data = match request["params"]["name"].as_str() {
                Some("list_languages") => languages(),
                Some("list_plugins") => plugins(),
                _ => return Some(error(id, -32602, "Unknown tool")),
            };
            json!({"content":[{"type":"text","text":data.to_string()}]})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn serve(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut phase = Phase::default();
    loop {
        let mut line = Vec::new();
        let size = input
            .by_ref()
            .take(MAX_REQUEST + 1)
            .read_until(b'\n', &mut line)?;
        if size == 0 {
            return Ok(());
        }
        if size as u64 > MAX_REQUEST {
            return Err(io::Error::other("MCP request exceeds 1 MiB"));
        }
        let response = match serde_json::from_slice(&line) {
            Ok(request) => handle(&mut phase, &request),
            Err(_) => Some(error(&Value::Null, -32700, "Invalid JSON")),
        };
        if let Some(response) = response {
            writeln!(output, "{response}")?;
            output.flush()?;
        }
    }
}

pub(super) fn run() -> io::Result<()> {
    let store = settings::SettingsStore::load(settings::SettingsStore::default_path());
    if !store.settings().mcp_enabled {
        return Err(io::Error::other(
            "Enable the local server in Settings → MCP Server first",
        ));
    }
    serve(io::stdin().lock(), io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handshake_allows_read_only_inventory_and_rejects_other_tools() {
        let input = r#"{"jsonrpc":"2.0","id":0,"method":"tools/list"}
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_languages"}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run"}}
"#;
        let mut bytes = Vec::new();
        serve(input.as_bytes(), &mut bytes).unwrap();
        let replies: Vec<Value> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(replies.len(), 5);
        assert_eq!(replies[0]["error"]["code"], -32002);
        assert_eq!(replies[1]["result"]["protocolVersion"], VERSION);
        assert_eq!(replies[2]["result"]["tools"].as_array().unwrap().len(), 2);
        assert!(
            replies[3]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("typescript")
        );
        assert_eq!(replies[4]["error"]["code"], -32602);
    }
}
