// A small Chrome DevTools Protocol client for the app's WebView2 window: run JavaScript in the
// page, call backend commands, wait for task events, collect console errors, take screenshots.

export class Page {
  static async connect(port, timeoutMs = 30_000) {
    const end = Date.now() + timeoutMs;
    while (Date.now() < end) {
      try {
        const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
        const page = targets.find((t) => t.type === "page" && t.url.startsWith("http://tauri.localhost"));
        if (page) return await new Page(page.webSocketDebuggerUrl).#open();
      } catch {
        // The window is not up yet.
      }
      await sleep(500);
    }
    throw new Error(`No Essenv window on debugging port ${port} (is it a dev build, or was it already running?)`);
  }

  #ws;
  #id = 0;
  #pending = new Map();
  /** Console errors and uncaught exceptions since the last `takeErrors()`. */
  #errors = [];
  #closing = false;
  /** The window went away and the test did not do it (someone quit Essenv, or it crashed). */
  lost = false;

  constructor(url) {
    this.#ws = new WebSocket(url);
  }

  async #open() {
    await new Promise((resolve, reject) => {
      this.#ws.onopen = resolve;
      this.#ws.onerror = () => reject(new Error("CDP connection failed"));
    });
    this.#ws.onmessage = (m) => {
      const msg = JSON.parse(m.data);
      if (msg.id && this.#pending.has(msg.id)) {
        this.#pending.get(msg.id).resolve(msg);
        this.#pending.delete(msg.id);
      } else if (msg.method === "Runtime.exceptionThrown") {
        const d = msg.params.exceptionDetails;
        this.#errors.push(`exception: ${d.exception?.description ?? d.text}`);
      } else if (msg.method === "Runtime.consoleAPICalled" && msg.params.type === "error") {
        this.#errors.push(`console.error: ${msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ")}`);
      }
    };
    this.#ws.onclose = () => {
      this.lost = !this.#closing;
      for (const { reject } of this.#pending.values()) reject(new WindowClosed());
      this.#pending.clear();
    };
    await this.send("Runtime.enable");
    await this.send("Page.enable");
    return this;
  }

  send(method, params = {}) {
    return new Promise((resolve, reject) => {
      if (this.#ws.readyState !== WebSocket.OPEN) return reject(new WindowClosed());
      const id = ++this.#id;
      this.#pending.set(id, { resolve, reject });
      this.#ws.send(JSON.stringify({ id, method, params }));
    });
  }

  /** Evaluate an expression (awaiting promises) and return its value. */
  async eval(expression) {
    const res = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (res.result?.exceptionDetails) {
      throw new Error(res.result.exceptionDetails.exception?.description ?? res.result.exceptionDetails.text);
    }
    return res.result?.result?.value;
  }

  /** Call a backend command; rejects with the command's error text. */
  async invoke(cmd, args = {}) {
    const r = await this.eval(`(async () => {
      try { return { ok: true, value: await window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)}) }; }
      catch (e) { return { ok: false, error: typeof e === "string" ? e : (e?.message ?? JSON.stringify(e)) }; }
    })()`);
    if (!r.ok) throw new Error(`${cmd}: ${r.error}`);
    return r.value;
  }

  /** Record every task-finished event in window.__e2eTasks (once per page load). */
  async listenForTasks() {
    await this.eval(`(async () => {
      if (window.__e2eTasks) return;
      window.__e2eTasks = {};
      const handler = window.__TAURI_INTERNALS__.transformCallback((e) => { window.__e2eTasks[e.payload.task] = e.payload; });
      await window.__TAURI_INTERNALS__.invoke("plugin:event|listen", { event: "task-finished", target: { kind: "Any" }, handler });
    })()`);
  }

  /** Start a task command and wait until it finishes; rejects with the task's error. */
  async runTask(cmd, args, timeoutMs) {
    await this.listenForTasks();
    const id = await this.invoke(cmd, args);
    const done = await waitFor(() => this.eval(`window.__e2eTasks[${JSON.stringify(id)}] ?? null`), timeoutMs, `task ${cmd}`);
    if (!done.ok) throw new Error(`${cmd}: ${done.error}`);
  }

  takeErrors() {
    const e = this.#errors;
    this.#errors = [];
    return e;
  }

  async screenshot() {
    const res = await this.send("Page.captureScreenshot", { format: "png" });
    return Buffer.from(res.result.data, "base64");
  }

  close() {
    this.#closing = true;
    this.#ws.close();
  }
}

export class WindowClosed extends Error {
  constructor() {
    super("Essenv's window is gone");
  }
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Poll `fn` until it returns a truthy value. */
export async function waitFor(fn, timeoutMs, what) {
  const end = Date.now() + timeoutMs;
  let last;
  while (Date.now() < end) {
    try {
      last = await fn();
      if (last) return last;
    } catch (e) {
      if (e instanceof WindowClosed) throw e;
      last = e;
    }
    await sleep(500);
  }
  throw new Error(`timed out after ${Math.round(timeoutMs / 1000)}s waiting for ${what}${last instanceof Error ? ` (${last.message})` : ""}`);
}
