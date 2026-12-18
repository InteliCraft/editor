// Bun's debug adapter over stdio, for Intelicraft.
//
// Bun's adapter (`FileDebugSession` around `WebSocketDebugAdapter`) is
// bundled inside the bun-vscode extension's `dist/extension.js` and is not
// exported. This host loads that bundle with a minimal stand-in for the
// `vscode` module, lets `activate()` register its "bun" debug adapter
// factory, creates one inline adapter from it, and speaks DAP
// (`Content-Length` framed JSON) on stdin/stdout.
//
// Usage: bun host.js <path to bun-vscode's extension/dist/extension.js>
//
// Licence: MIT OR Apache-2.0, like Intelicraft. The extension it loads is
// MIT (oven-sh/bun).

const Module = require("node:module");

const extensionPath = process.argv[2];
if (!extensionPath) {
  process.stderr.write("usage: bun host.js <bun-vscode/extension/dist/extension.js>\n");
  process.exit(2);
}

// Everything the extension touches that does not matter here is an inert
// object: any property is another inert object, calling or constructing one
// returns one, and it is not a thenable.
function inert() {
  const target = function () {};
  return new Proxy(target, {
    get(_, key) {
      if (key === "then" || typeof key === "symbol") return undefined;
      if (key === "dispose") return () => {};
      return inert();
    },
    apply: () => inert(),
    construct: () => inert(),
  });
}

class EventEmitter {
  constructor() {
    this.listeners = [];
    this.event = listener => {
      this.listeners.push(listener);
      return { dispose: () => {} };
    };
  }
  fire(value) {
    for (const listener of this.listeners) listener(value);
  }
  dispose() {}
}

let factory;
const vscode = new Proxy(
  {
    EventEmitter,
    Disposable: class {
      constructor(f) {
        this.dispose = f ?? (() => {});
      }
      static from() {
        return { dispose() {} };
      }
    },
    DebugAdapterInlineImplementation: class {
      constructor(implementation) {
        this.implementation = implementation;
      }
    },
    workspace: new Proxy(
      {
        getConfiguration: () => ({ get: () => undefined, has: () => false }),
        workspaceFolders: undefined,
      },
      { get: (target, key) => (key in target ? target[key] : inert()) },
    ),
    debug: new Proxy(
      {
        registerDebugAdapterDescriptorFactory(type, created) {
          if (type === "bun") factory = created;
          return { dispose() {} };
        },
        activeDebugSession: undefined,
      },
      { get: (target, key) => (key in target ? target[key] : inert()) },
    ),
    extensions: { getExtension: () => undefined },
  },
  { get: (target, key) => (key in target ? target[key] : inert()) },
);

if (typeof Bun !== "undefined") {
  // Bun resolves `require` itself; a runtime plugin provides the module.
  Bun.plugin({
    name: "vscode stand-in",
    setup(build) {
      build.module("vscode", () => ({ exports: { ...vscodeExports(), default: vscode }, loader: "object" }));
    },
  });
} else {
  const load = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === "vscode") return vscode;
    return load.call(this, request, parent, isMain);
  };
}

// The named exports the bundle reads, for module systems that copy them.
function vscodeExports() {
  const names = [
    "EventEmitter",
    "Disposable",
    "DebugAdapterInlineImplementation",
    "workspace",
    "debug",
    "extensions",
    "window",
    "commands",
    "languages",
    "tasks",
    "tests",
    "Uri",
    "ThemeIcon",
    "TerminalProfile",
    "DebugConfigurationProviderTriggerKind",
    "TestRunProfileKind",
    "Range",
    "Position",
    "Location",
    "CodeLens",
    "TaskGroup",
    "Task",
    "ShellExecution",
    "TaskScope",
    "TestMessage",
    "MarkdownString",
    "StatusBarAlignment",
    "ViewColumn",
    "FileType",
    "RelativePattern",
    "TextEdit",
    "WorkspaceEdit",
    "Diagnostic",
    "DiagnosticSeverity",
  ];
  return Object.fromEntries(names.map(name => [name, vscode[name]]));
}

const extension = require(extensionPath);
// Only the debugger matters; the extension's other features (diagnostics,
// lockfile view, tasks, tests) may fail against the stand-in.
process.on("unhandledRejection", error => {
  process.stderr.write(`bun-debug-host: ignored: ${error?.message ?? error}\n`);
});
const context = new Proxy(
  { subscriptions: { push() {} } },
  { get: (target, key) => (key in target ? target[key] : inert()) },
);
try {
  extension.activate(context);
} catch (error) {
  process.stderr.write(`bun-debug-host: ignored: ${error?.message ?? error}\n`);
}
if (!factory) {
  process.stderr.write("bun-debug-host: the extension registered no bun debug adapter\n");
  process.exit(1);
}

function send(message) {
  const body = Buffer.from(JSON.stringify(message), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}

async function main() {
  const descriptor = await factory.createDebugAdapterDescriptor({
    id: `intelicraft-${process.pid}`,
    configuration: { type: "bun", request: "launch" },
  });
  const adapter = descriptor.implementation;
  adapter.onDidSendMessage(send);
  // Replies to the adapter's reverse requests go to its pending callbacks.
  const handleResponse = Object.getPrototypeOf(Object.getPrototypeOf(adapter)).handleMessage;

  let buffer = Buffer.alloc(0);
  process.stdin.on("data", chunk => {
    buffer = Buffer.concat([buffer, chunk]);
    for (;;) {
      const headerEnd = buffer.indexOf("\r\n\r\n");
      if (headerEnd < 0) return;
      const header = buffer.subarray(0, headerEnd).toString("ascii");
      const match = /Content-Length:\s*(\d+)/i.exec(header);
      if (!match) {
        buffer = buffer.subarray(headerEnd + 4);
        continue;
      }
      const length = Number(match[1]);
      const start = headerEnd + 4;
      if (buffer.length < start + length) return;
      const message = JSON.parse(buffer.subarray(start, start + length).toString("utf8"));
      buffer = buffer.subarray(start + length);
      if (message.type === "request" && message.command === "initialize") {
        // Without this the adapter sends `Inspector.initialized` itself
        // during `initialize` (it assumes clients other than VS Code never
        // send `configurationDone`), and Bun runs before breakpoints are set.
        message.arguments = { ...message.arguments, supportsConfigurationDoneRequest: true };
      }
      try {
        if (message.type === "response") {
          handleResponse.call(adapter, message);
        } else {
          adapter.handleMessage(message);
        }
      } catch (error) {
        process.stderr.write(`bun-debug-host: ${error?.stack ?? error}\n`);
      }
      if (message.type === "request" && message.command === "disconnect") {
        setTimeout(() => process.exit(0), 200);
      }
    }
  });
  process.stdin.on("end", () => {
    adapter.dispose?.();
    process.exit(0);
  });
}

main().catch(error => {
  process.stderr.write(`bun-debug-host: ${error?.stack ?? error}\n`);
  process.exit(1);
});
