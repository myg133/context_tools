//! Headless regression test for the Providers page (REQ-003).
//!
//! Why this exists: the page had a bug that no unit test could see — the
//! `$effect` that seeds the draft list also *read* `drafts`, so the first
//! `drafts.push(...)` (the "＋ 新增 provider" click) re-triggered the seed,
//! Svelte threw `effect_update_depth_exceeded`, and both "add provider"
//! buttons silently did nothing. The DOM never changed and the console
//! was the only witness. This test drives the *real built bundle* in a
//! headless browser and asserts that a click actually produces a draft.
//!
//! No test framework and no new npm dependency: node's built-ins plus a
//! locally installed Edge/Chrome (`--headless=new --dump-dom`).
//!
//! Usage (from `ui/`):
//!   npm run build
//!   node test/providers.e2e.mjs
//!
//! The Tauri IPC layer is stubbed on the page (`__TAURI_INTERNALS__`),
//! so `load_provider_config` / `save_provider_config` answer with canned
//! views and record what the UI sent. Nothing touches `~/.ct/config.toml`.
//!
//! Exit codes: 0 = all scenarios pass (or skipped: no browser/dist),
//! 1 = a scenario failed, 2 = build output missing.
//! Set `CT_UI_E2E=1` to turn "no browser" into a failure (CI).

import { execFile } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(HERE, "..");
const DIST = path.join(UI_DIR, "dist");

if (!fs.existsSync(path.join(DIST, "index.html"))) {
  console.error(`[providers-e2e] missing build output at ${DIST}\n  run: npm run build`);
  process.exit(2);
}

function findBrowser() {
  if (process.env.CT_BROWSER && fs.existsSync(process.env.CT_BROWSER)) {
    return process.env.CT_BROWSER;
  }
  const candidates =
    process.platform === "win32"
      ? [
          "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
          "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
          "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
          "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
        ]
      : ["/usr/bin/microsoft-edge", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"];
  return candidates.find((c) => fs.existsSync(c)) || null;
}

const browser = findBrowser();
if (!browser) {
  const msg = "[providers-e2e] SKIP: no Edge/Chrome found (set CT_BROWSER=/path/to/browser)";
  if (process.env.CT_UI_E2E === "1") {
    console.error(msg);
    process.exit(1);
  }
  console.log(msg);
  process.exit(0);
}

// ---------------------------------------------------------------------------
// Page stub + driver.
//
// The stub answers the two provider commands with canned views, so the page
// can run outside Tauri. The driver clicks, fills and reports one JSON
// object in <pre id="diag">, which `--dump-dom` hands back to us.
// ---------------------------------------------------------------------------
const DRIVER = `
<script>
(function () {
  const errors = [];
  window.__errors = errors;
  window.__calls = [];
  window.addEventListener("error", function (e) { errors.push(String(e.message || e)); });
  window.addEventListener("unhandledrejection", function (e) {
    errors.push(String((e.reason && e.reason.message) || e.reason));
  });
  const origError = console.error;
  console.error = function () { errors.push(Array.prototype.join.call(arguments, " ")); return origError.apply(console, arguments); };

  const mode = new URLSearchParams(location.search).get("mode") || "header-add";
  let loadCalls = 0;
  const EMPTY_VIEW = {
    path: "C:\\\\harness\\\\.ct\\\\config.toml", exists: false, default_provider: null, providers: []
  };
  const EXISTING_VIEW = {
    path: "C:\\\\harness\\\\.ct\\\\config.toml",
    exists: true,
    default_provider: "saved",
    providers: [{
      name: "saved",
      base_url: "http://127.0.0.1:18081/v1",
      default_model: "saved-model",
      models: ["saved-model"],
      key_mode: "plain",
      api_key_env: null,
      api_key_masked: "sk-\\u2026leak",
      has_api_key: true
    }]
  };

  function viewOf(req) {
    return {
      path: EMPTY_VIEW.path,
      exists: true,
      default_provider: (req && req.default_provider) || null,
      providers: ((req && req.providers) || []).map(function (p) {
        const key = p.api_key || { mode: "keep" };
        const hasPlain = key.mode === "plain" && !!key.value;
        return {
          name: p.name,
          base_url: p.base_url,
          default_model: p.default_model,
          models: p.models,
          key_mode: hasPlain ? "plain" : key.mode === "env" ? "env" : "none",
          api_key_env: key.mode === "env" ? key.variable : null,
          api_key_masked: hasPlain ? "sk-\\u2026saved" : null,
          has_api_key: hasPlain
        };
      })
    };
  }

  window.__TAURI_INTERNALS__ = {
    invoke: function (cmd, args) {
      window.__calls.push({ cmd: cmd, args: args || null });
      if (cmd === "load_provider_config") {
        loadCalls += 1;
        // "refresh" simulates a file edited by hand: the new content is
        // only served once the driver has asked for a reload, so the
        // scenario cannot pass by accident on the initial load.
        const base =
          mode === "existing-save" || (mode === "refresh" && window.__reloadRequested)
            ? EXISTING_VIEW
            : EMPTY_VIEW;
        return Promise.resolve(JSON.parse(JSON.stringify(base)));
      }
      if (cmd === "save_provider_config") {
        return Promise.resolve(viewOf(args && args.request));
      }
      return Promise.resolve(null);
    },
    transformCallback: function (cb) { return cb; },
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } }
  };

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const all = (sel) => Array.prototype.slice.call(document.querySelectorAll(sel));
  const byText = (txt) => all("button").filter((b) => (b.textContent || "").indexOf(txt) >= 0);

  async function run() {
    const out = { mode: mode, errors: errors, checks: {} };

    const tab = all("button.tab").filter((b) => (b.textContent || "").includes("Providers"))[0];
    out.checks.tabFound = !!tab;
    if (!tab) return out;
    tab.click();
    for (let i = 0; i < 60 && all(".providers").length === 0; i++) await sleep(20);
    out.checks.viewRendered = all(".providers").length === 1;
    out.checks.emptyState = all(".empty").length;

    const addButtons = byText("新增 provider");
    out.checks.addButtonCount = addButtons.length;
    out.checks.addButtonsEnabled = addButtons.every((b) => !b.disabled);

    if (mode === "refresh") {
      // "重新读取" must re-seed the drafts from the freshly read file.
      out.checks.itemsBeforeReload = all(".list .item").length;
      const reload = byText("重新读取")[0];
      out.checks.reloadButtonFound = !!reload;
      if (reload) {
        window.__reloadRequested = true;
        reload.click();
        for (let i = 0; i < 60 && all(".list .item").length === 0; i++) await sleep(25);
      }
      out.checks.itemsAfterReload = all(".list .item").length;
      out.checks.loadCalls = loadCalls;
      out.checks.emptyAfterAdd = all(".empty").length;
      return out;
    }

    if (mode === "empty-state-add") {
      // The button inside the empty-state block is the last one.
      addButtons[addButtons.length - 1].click();
    } else if (mode !== "existing-save") {
      addButtons[0].click();
    }
    await sleep(150);
    out.checks.itemsAfterAdd = all(".list .item").length;
    out.checks.formFields = all(".form .field").length;
    out.checks.emptyAfterAdd = all(".empty").length;

    if (mode === "existing-save") {
      // The stored key must be shown masked, never in the input.
      const keyInput = all(".form input[type=password]")[0];
      out.checks.keyInputValue = keyInput ? keyInput.value : null;
      out.checks.maskedText = all(".masked")[0] ? all(".masked")[0].textContent.trim() : null;
      out.checks.maskedContainsMask = !!(out.checks.maskedText && out.checks.maskedText.includes("sk-\\u2026leak"));
    } else {
      // Fill a provider end to end.
      const inputs = all(".form .field input[type=text]");
      if (inputs.length >= 2) {
        inputs[0].value = "harness-provider";
        inputs[0].dispatchEvent(new Event("input", { bubbles: true }));
        inputs[1].value = "http://127.0.0.1:18081/v1";
        inputs[1].dispatchEvent(new Event("input", { bubbles: true }));
        await sleep(60);
        const addModel = byText("添加 model")[0];
        if (addModel) addModel.click();
        await sleep(60);
        const modelInput = all(".model-row input")[0];
        if (modelInput) {
          modelInput.value = "harness-model";
          modelInput.dispatchEvent(new Event("input", { bubbles: true }));
        }
        await sleep(60);
      }
    }

    const save = byText("保存")[0];
    out.checks.saveEnabled = !!save && !save.disabled;
    if (save && !save.disabled) {
      save.click();
      await sleep(250);
    }
    const saveCall = window.__calls.filter((c) => c.cmd === "save_provider_config")[0];
    out.checks.savePayload = saveCall ? saveCall.args.request : null;
    out.checks.savedBar = all(".bar.ok").length;
    return out;
  }

  window.addEventListener("load", function () {
    run()
      .catch((e) => {
        window.__errors.push("DRIVER_THROW: " + ((e && e.stack) || e));
        return { mode: mode, errors: window.__errors, checks: { driverThrew: true } };
      })
      .then((result) => {
        const pre = document.createElement("pre");
        pre.id = "diag";
        pre.textContent = JSON.stringify(result);
        document.body.appendChild(pre);
      });
  });
})();
</script>
`;

// ---------------------------------------------------------------------------
// Serve a copy of dist with the stub injected.
// ---------------------------------------------------------------------------
const site = fs.mkdtempSync(path.join(os.tmpdir(), "ct-providers-e2e-"));
fs.cpSync(DIST, site, { recursive: true });
const indexPath = path.join(site, "index.html");
let html = fs.readFileSync(indexPath, "utf8");
html = html.replace("<head>", "<head>" + DRIVER);
fs.writeFileSync(indexPath, html, "utf8");

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
};

const server = http.createServer((req, res) => {
  const urlPath = decodeURIComponent((req.url || "/").split("?")[0]);
  const file = path.join(site, urlPath === "/" ? "index.html" : urlPath);
  if (!file.startsWith(site) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404);
    res.end("not found");
    return;
  }
  res.writeHead(200, { "content-type": MIME[path.extname(file)] || "application/octet-stream" });
  res.end(fs.readFileSync(file));
});

const port = await new Promise((resolve) => {
  server.listen(0, "127.0.0.1", () => resolve(server.address().port));
});

/**
 * Run one scenario in the headless browser.
 *
 * Must be async: the static server lives in this process, and a blocking
 * `spawnSync` would freeze the event loop so the browser could never fetch
 * the page (observed as a hang until timeout).
 */
async function runScenario(mode) {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), `ct-providers-${mode}-`));
  try {
    const { stdout } = await execFileAsync(
      browser,
      [
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        `--user-data-dir=${profile}`,
        "--virtual-time-budget=15000",
        "--dump-dom",
        `http://127.0.0.1:${port}/?mode=${mode}`,
      ],
      { encoding: "utf8", timeout: 90_000, maxBuffer: 16 * 1024 * 1024 },
    );
    const match = /<pre id="diag">([\s\S]*?)<\/pre>/.exec(stdout || "");
    if (!match) {
      return { ok: false, why: "no diagnostics in DOM" };
    }
    const decoded = match[1]
      .replace(/&quot;/g, '"')
      .replace(/&amp;/g, "&")
      .replace(/&lt;/g, "<")
      .replace(/&gt;/g, ">");
    try {
      return JSON.parse(decoded);
    } catch {
      return { ok: false, why: `unparsable diagnostics: ${decoded.slice(0, 300)}` };
    }
  } catch (e) {
    return { ok: false, why: String(e && e.message ? e.message : e) };
  } finally {
    fs.rmSync(profile, { recursive: true, force: true });
  }
}

const failures = [];
function check(name, condition, detail) {
  if (!condition) failures.push(`${name}${detail === undefined ? "" : ` — ${JSON.stringify(detail)}`}`);
}

// ---------------------------------------------------------------------------
// Scenario 1: the header "add provider" button must create a draft.
// ---------------------------------------------------------------------------
{
  const r = await runScenario("header-add");
  console.log("[header-add]", JSON.stringify(r.checks ?? r));
  check("header-add: view rendered", r.checks?.viewRendered, r.checks);
  check("header-add: two add buttons", r.checks?.addButtonCount === 2, r.checks?.addButtonCount);
  check("header-add: buttons enabled", r.checks?.addButtonsEnabled, r.checks);
  check("header-add: a draft appeared", r.checks?.itemsAfterAdd === 1, r.checks?.itemsAfterAdd);
  check("header-add: form appeared", (r.checks?.formFields ?? 0) > 0, r.checks?.formFields);
  check("header-add: empty state gone", r.checks?.emptyAfterAdd === 0, r.checks?.emptyAfterAdd);
  check(
    "header-add: no effect/depth error",
    !(r.errors || []).some((e) => String(e).includes("effect_update_depth_exceeded")),
    r.errors,
  );
  const payload = r.checks?.savePayload;
  check("header-add: saved payload name", payload?.providers?.[0]?.name === "harness-provider", payload);
  check(
    "header-add: saved payload base_url",
    payload?.providers?.[0]?.base_url === "http://127.0.0.1:18081/v1",
    payload,
  );
  check(
    "header-add: saved payload models",
    JSON.stringify(payload?.providers?.[0]?.models) === JSON.stringify(["harness-model"]),
    payload?.providers?.[0]?.models,
  );
  check(
    "header-add: untouched key is 'keep'",
    payload?.providers?.[0]?.api_key?.mode === "keep",
    payload?.providers?.[0]?.api_key,
  );
  check("header-add: success bar shown", r.checks?.savedBar === 1, r.checks?.savedBar);
}

// ---------------------------------------------------------------------------
// Scenario 2: the button inside the empty state must work as well.
// ---------------------------------------------------------------------------
{
  const r = await runScenario("empty-state-add");
  console.log("[empty-state-add]", JSON.stringify(r.checks ?? r));
  check("empty-state-add: two add buttons", r.checks?.addButtonCount === 2, r.checks?.addButtonCount);
  check("empty-state-add: a draft appeared", r.checks?.itemsAfterAdd === 1, r.checks?.itemsAfterAdd);
  check("empty-state-add: form appeared", (r.checks?.formFields ?? 0) > 0, r.checks?.formFields);
  check(
    "empty-state-add: no effect/depth error",
    !(r.errors || []).some((e) => String(e).includes("effect_update_depth_exceeded")),
    r.errors,
  );
}

// ---------------------------------------------------------------------------
// Scenario 3: "重新读取" re-seeds from a file that changed on disk.
// ---------------------------------------------------------------------------
{
  const r = await runScenario("refresh");
  console.log("[refresh]", JSON.stringify(r.checks ?? r));
  check("refresh: reload button present", r.checks?.reloadButtonFound, r.checks);
  check("refresh: list empty before reload", r.checks?.itemsBeforeReload === 0, r.checks?.itemsBeforeReload);
  check("refresh: loaded the provider", r.checks?.itemsAfterReload === 1, r.checks?.itemsAfterReload);
  check("refresh: reload issued a load", (r.checks?.loadCalls ?? 0) >= 2, r.checks?.loadCalls);
  check("refresh: empty state gone", r.checks?.emptyAfterAdd === 0, r.checks?.emptyAfterAdd);
}

// ---------------------------------------------------------------------------
// Scenario 4: an already saved key is masked, never refilled, and survives
// an untouched save (AC-009).
// ---------------------------------------------------------------------------
{
  const r = await runScenario("existing-save");
  console.log("[existing-save]", JSON.stringify(r.checks ?? r));
  check("existing-save: list rendered", r.checks?.itemsAfterAdd >= 1, r.checks?.itemsAfterAdd);
  check("existing-save: key input empty", r.checks?.keyInputValue === "", r.checks?.keyInputValue);
  check("existing-save: mask displayed", r.checks?.maskedContainsMask, r.checks?.maskedText);
  check(
    "existing-save: untouched key is 'keep'",
    r.checks?.savePayload?.providers?.[0]?.api_key?.mode === "keep",
    r.checks?.savePayload?.providers?.[0]?.api_key,
  );
}

server.close();
fs.rmSync(site, { recursive: true, force: true });

if (failures.length > 0) {
  console.error("\n[providers-e2e] FAILED:");
  for (const f of failures) console.error("  - " + f);
  process.exit(1);
}
console.log("\n[providers-e2e] all scenarios passed");
