//! Running JavaScript configurations for real: an npm script, a Deno task,
//! a Bun script and a TypeScript file on Node.js, detected or built as the
//! Run widget and the editor context build them, and streamed as the Run
//! tool window streams them.
//!
//! Each case is skipped, with a message, when its runtime is not on `PATH`.

use std::{path::Path, time::Duration};

use run::{ConfigurationKind, JsRuntime, RunConfiguration, detect_js_configurations};

fn on_path(program: &str) -> bool {
    process::which(program).is_some()
}

/// Runs `config` in `root` and returns its stdout and stderr, and the exit
/// code.
fn run_to_end(config: &RunConfiguration, root: &Path) -> (String, Option<i32>) {
    let spec = config.spec(root);
    eprintln!("running: {}", spec.display());
    let mut streaming = process::stream(&spec).expect("the process starts");
    let io = std::mem::replace(&mut streaming.io, Box::pin(async {}));
    smol::block_on(async {
        let io = smol::spawn(io);
        let collect = async {
            let mut text = Vec::new();
            loop {
                match streaming.output.recv().await {
                    Ok(process::Output::Stdout(bytes) | process::Output::Stderr(bytes)) => {
                        text.extend(bytes)
                    }
                    Ok(process::Output::Exited(code)) => {
                        return (String::from_utf8_lossy(&text).into_owned(), code);
                    }
                    Err(_) => return (String::from_utf8_lossy(&text).into_owned(), None),
                }
            }
        };
        let result = smol::future::or(async { Some(collect.await) }, async {
            smol::Timer::after(Duration::from_secs(60)).await;
            None
        })
        .await
        .expect("the run ends within a minute");
        io.await;
        (run::strip_ansi(&result.0), result.1)
    })
}

fn detected(root: &Path, name: &str) -> RunConfiguration {
    detect_js_configurations(root)
        .into_iter()
        .find(|config| config.name == name)
        .unwrap_or_else(|| panic!("no configuration {name}"))
}

#[test]
fn npm_script_runs() {
    if !on_path("npm") || !on_path("node") {
        eprintln!("skipped: npm is not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("package.json"),
        r#"{ "name": "fixture", "scripts": { "hello": "node hello.js" } }"#,
    )
    .unwrap();
    std::fs::write(root.join("hello.js"), "console.log('hello from npm');\n").unwrap();
    let config = detected(root, "hello");
    assert!(matches!(config.kind, ConfigurationKind::Npm(_)));
    let (output, code) = run_to_end(&config, root);
    assert!(output.contains("hello from npm"), "{output}");
    assert_eq!(code, Some(0));
}

#[test]
fn deno_task_runs() {
    if !on_path("deno") {
        eprintln!("skipped: Deno is not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("deno.jsonc"),
        "{\n  // a task\n  \"tasks\": { \"greet\": \"deno run main.ts\" },\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "const who: string = \"deno\";\nconsole.log(`hello from ${who}`);\n",
    )
    .unwrap();
    let config = detected(root, "greet");
    assert!(matches!(config.kind, ConfigurationKind::Deno(_)));
    let (output, code) = run_to_end(&config, root);
    assert!(output.contains("hello from deno"), "{output}");
    assert_eq!(code, Some(0));
}

#[test]
fn bun_script_runs() {
    if !on_path("bun") {
        eprintln!("skipped: Bun is not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("package.json"),
        r#"{ "name": "fixture", "scripts": { "start": "bun main.ts" } }"#,
    )
    .unwrap();
    // Bun's text lockfile makes the scripts Bun scripts.
    std::fs::write(
        root.join("bun.lock"),
        "{\"lockfileVersion\": 1, \"workspaces\": {}}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "const who: string = \"bun\";\nconsole.log(`hello from ${who}`);\n",
    )
    .unwrap();
    let config = detected(root, "start");
    assert!(matches!(config.kind, ConfigurationKind::Bun(_)));
    let (output, code) = run_to_end(&config, root);
    assert!(output.contains("hello from bun"), "{output}");
    assert_eq!(code, Some(0));
}

#[test]
fn typescript_file_runs_on_node() {
    if !on_path("node") {
        eprintln!("skipped: Node.js is not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{ \"type\": \"module\" }").unwrap();
    let file = root.join("main.ts");
    std::fs::write(
        &file,
        "const who: string = \"node\";\nconsole.log(`hello from ${who}`);\n",
    )
    .unwrap();
    // What Run 'main.ts' in the editor context menu builds.
    let config = run::file_configuration(&file, JsRuntime::Node, None, false);
    let (output, code) = run_to_end(&config, root);
    assert!(output.contains("hello from node"), "{output}");
    assert_eq!(code, Some(0));
}
