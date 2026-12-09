//! Bridge between the web UI and Windows: native folder picker, new project,
//! images from the clipboard, external links, opening project files.
//!
//! `INIT_SCRIPT` runs in every page of the window before the page scripts and
//! defines `window.__MANGO_DESKTOP__`, which the agent's web UI uses if it is there.
//!
//! The commands live in a plugin (`mango-bridge`) and not among the app commands: the web UI is a
//! remote page (127.0.0.1) and Tauri lets it call only commands with explicit permissions. For the
//! app commands the permissions exist only with a manifest that lists ALL the commands, including
//! those of `lib.rs`; for a plugin the manifest concerns only the plugin (see `build.rs`).

use mango_common::tr;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{
    ipc::{CapabilityBuilder, Response},
    plugin::Builder,
    webview::{NewWindowResponse, WebviewWindowBuilder},
    App, AppHandle, Manager, Url, Window, Wry,
};
use tauri_plugin_opener::OpenerExt;

pub const INIT_SCRIPT: &str = r#"
(() => {
  if (window.top !== window) return;
  const invoke = (cmd, args) => window.__TAURI_INTERNALS__.invoke("plugin:mango-bridge|" + cmd, args);

  // What goes wrong in the page ends up in logs\ui.log (report.rs): uncaught errors, console.error, and the calls
  // to the app that take more than a second or never answer. The app caps the lines (report.rs).
  const log = (level, text) => {
    invoke("ui_log", { level, text: String(text).slice(0, 4000), page: location.pathname }).catch(() => {});
  };
  const describe = (v) => {
    if (v instanceof Error) return v.stack || String(v);
    if (typeof v !== "object" || v === null) return String(v);
    try { return JSON.stringify(v); } catch { return String(v); }
  };
  addEventListener("error", (e) => {
    // the browser's warning about a ResizeObserver that resizes what it observes: harmless, and it would fill the log
    if (!e.error && String(e.message).startsWith("ResizeObserver loop")) return;
    log("error", e.error ? describe(e.error) : `${e.message} (${e.filename}:${e.lineno})`);
  });
  addEventListener("unhandledrejection", (e) => log("error", "unhandled rejection: " + describe(e.reason)));
  const consoleError = console.error.bind(console);
  console.error = (...args) => {
    consoleError(...args);
    log("console", args.map(describe).join(" "));
  };
  // These wait for the user (a dialog) or do slow work on purpose: their time says nothing.
  const waits = new Set(["pick_folders", "pick_files", "report_problem", "update_check", "engine_remote_connect", "servers_add", "servers_refresh", "other_models_pick_file", "other_models_search", "other_models_analyze", "token_save"]);
  const call = (cmd, args) => {
    if (waits.has(cmd)) return invoke(cmd, args);
    const t0 = performance.now();
    let settled = false;
    const late = setTimeout(() => settled || log("slow", `${cmd}: no answer after 5 s`), 5000);
    const p = invoke(cmd, args);
    p.finally(() => {
      settled = true;
      clearTimeout(late);
      const ms = Math.round(performance.now() - t0);
      if (ms > 1000) log("slow", `${cmd}: ${ms} ms`);
    }).catch(() => {});
    return p;
  };

  const clicks = new Map();
  addEventListener("mango-notification-click", (e) => {
    const onClick = clicks.get(e.detail.id);
    clicks.delete(e.detail.id);
    if (onClick) onClick();
  });

  window.__MANGO_DESKTOP__ = Object.freeze({
    // "Report a problem" ({ error?, note?, screenshot?, files? }; files are File objects the user chose, they go as they
    // are): logs, computer and (if asked) the window go to Mango Code, anonymized; resolves with { sent: true }. A build
    // without the Sentry address writes a file on the Desktop and opens a GitHub issue instead: { sent: false, file }.
    // The body is the one report.rs reads: the length of a JSON header (4 bytes), the header, the files one after the other.
    reportProblem: async (o) => {
      const files = Array.from(o?.files ?? []);
      const header = new TextEncoder().encode(JSON.stringify({
        error: o?.error ?? null, note: o?.note ?? null, page: location.href, screenshot: !!o?.screenshot,
        files: files.map((f) => ({ name: f.name, type: f.type, size: f.size })),
      }));
      const length = new Uint8Array(4);
      new DataView(length.buffer).setUint32(0, header.length);
      return call("report_problem", await new Blob([length, header, ...files]).arrayBuffer());
    },
    // What a report may carry: { maxBytes (the user's files together), attachments, screenshot }
    reportInfo: () => call("report_info"),
    // the app's logs folder in File Explorer
    openLogs: () => call("open_logs_folder"),
    // The first X that hides the window: the app sends "mango-close-notice" on window and waits a second for
    // closeNoticeAnswer(shown): true when the page shows why the app stays, false to let the window go now.
    // closeNoticeSeen() is "OK": it remembers the notice was read and hides the window (close_notice.rs).
    closeNoticeAnswer: (shown) => call("close_notice_answer", { shown }),
    closeNoticeSeen: () => call("close_notice_seen"),
    // Automatic updates: state() and check() give { status, version?, percent?, message?, automatic } (the web UI's
    // UpdaterState, and whether the check of each start is on); setAutomatic(bool) saves that choice and gives the same;
    // install() stops agent and engine, runs the installer and closes the app. Changes arrive as "mango-update" on window.
    updates: Object.freeze({
      state: () => call("update_state"),
      check: () => call("update_check"),
      setAutomatic: (automatic) => call("update_set_automatic", { automatic }),
      install: () => call("update_install"),
    }),
    // folders chosen in the Windows picker (array), or null if the user cancels
    pickDirectories: (opts) => call("pick_folders", { title: opts?.title ?? null, multiple: !!opts?.multiple, directory: opts?.directory ?? null }),
    // files for a message chosen in the Windows picker, as one ArrayBuffer (the length of a JSON header of 4 bytes, the header
    // [{ name, size }], the files' bytes one after the other), or null if the user cancels; `extensions` are listed before all files
    pickFiles: async (opts) => {
      const body = await call("pick_files", { title: opts.title, extensions: opts.extensions });
      return body && body.byteLength ? body : null;
    },
    // the folder where "New project" creates projects if another one is not chosen (Documents\Mango Code)
    projectsFolder: () => call("projects_folder"),
    // creates <folder>\<name> (without a folder: the default one) and returns its path; rejects with { code, message }
    createProject: (name, parent) => call("create_project", { name, parent: parent ?? null }),
    // PNG (ArrayBuffer) from the native clipboard, or null if there is no image
    readClipboardImage: async () => {
      const png = await call("read_clipboard_image");
      return png && png.byteLength ? png : null;
    },
    openExternal: (url) => call("open_external", { url }),
    // A notification of Windows with the app's name and icon, for when the window is not in front; `onClick` runs when the
    // user clicks it, once the window has come to the front.
    notify: (title, body, onClick) => {
      const id = crypto.randomUUID();
      if (onClick) {
        clicks.set(id, onClick);
        if (clicks.size > 50) clicks.delete(clicks.keys().next().value);
      }
      return call("notify_show", { id, title, body });
    },
    // the last section of the settings the tray asked and not read yet, { section } or null: the interface reads it when
    // it starts, as the event "mango-settings" may have come before it listened; reading it empties it
    pendingSettings: () => call("settings_pending"),
    // the size of the window's page (the browser's zoom, 1 = 100%), as Ctrl+ and Ctrl-: set(zoom) gives the one set,
    // within 25% and 500%; every change, from here or from the keys, arrives as "mango-zoom" on window with the zoom
    zoom: Object.freeze({
      get: () => call("zoom_get"),
      set: (zoom) => call("zoom_set", { zoom }),
    }),
    // files the agent wrote (absolute path): { size, isDir }, opening with the default program, selecting in File Explorer;
    // they reject with { code, message } (not_found, blocked_type, ...)
    fileInfo: (path) => call("file_info", { path }),
    openPath: (path) => call("open_path", { path }),
    revealPath: (path) => call("reveal_path", { path }),
    // Preview panel (native browser next to the chat). place: rectangle of the placeholder in CSS pixels,
    // devicePixelRatio and zoom of the page in the panel; changes arrive as a "mango-preview" event on window
    preview: Object.freeze({
      place: (r) => call("preview_place", r),
      go: (url) => call("preview_go", { url }),
      nav: (action) => call("preview_nav", { action }),
      state: () => call("preview_state"),
      // the page as it is, a PNG (ArrayBuffer) of the panel's size; rejects with { code, message } when it cannot be taken
      capture: () => call("preview_capture"),
      openExternal: () => call("preview_external"),
      // a PDF, a picture or a web page the agent wrote (absolute path); rejects with { code, message } (not_found, blocked_type, too_large, ...)
      openFile: (path) => call("preview_file", { path }),
    }),
    // "Also in my Chrome": { installed, debugging, enabled }; setEnabled rejects with chrome_missing / chrome_debug_off
    chrome: Object.freeze({
      info: () => call("chrome_info"),
      setEnabled: (enabled) => call("chrome_set_enabled", { enabled }),
    }),
    // The Team: info() = { key, agents, max, manager, agent, models: [{ key, label }] } (never the key);
    // setKey/removeKey/save restart the agent; they reject with { code, message } (invalid_key, invalid_choices, io)
    team: Object.freeze({
      info: () => call("team_info"),
      setKey: (key) => call("team_set_key", { key }),
      removeKey: () => call("team_remove_key"),
      save: (agents, manager, agent) => call("team_save", { agents, manager, agent }),
    }),
    // "From your phone": { enabled, listening, port, error, home, away } (home and away: { address, link, qr } or null)
    phone: Object.freeze({
      state: () => call("phone_state"),
      setEnabled: (enabled) => call("phone_set_enabled", { enabled }),
      newKey: () => call("phone_new_key"),
    }),
    // Dictation (the microphone in the chat): state() = { enabled, status: off | waiting | downloading | ready | error, doneMb, sizeMb,
    // error }; setEnabled() saves the choice and returns the state. Changes arrive as "mango-dictation" on window.
    dictation: Object.freeze({
      state: () => call("dictation_state"),
      setEnabled: (enabled) => call("dictation_set_enabled", { enabled }),
    }),
    // The models to download (the state of the downloads is the control server's): download(keys) queues them, one runs
    // at a time; pause(key) keeps what has arrived, resume(key) goes on from there, cancel(key) deletes it. They reject
    // with { code: "refused", message } where message is the sentence for the user.
    // setDefault(key | null): the model loaded when the app opens; setImageDefault(key | null): the model that makes the
    // pictures when a request names none (null = the catalog's). setChoices(key, { where, gpus, context, style,
    // sampling, reasoning }): where the model runs and how. remove(key): takes it off the computer, its download included; it answers
    // null, or the sentence to show when some files stay (those of a model the user added). openFolder(): the models' folder.
    models: Object.freeze({
      download: (keys) => call("models_download", { keys }),
      pause: (key) => call("models_pause", { key }),
      resume: (key) => call("models_resume", { key }),
      cancel: (key) => call("models_cancel", { key }),
      setDefault: (key) => call("models_set_default", { key: key ?? null }),
      setImageDefault: (key) => call("models_set_image_default", { key: key ?? null }),
      setChoices: (key, choices) => call("models_set_choices", { key, choices }),
      runOnProcessor: (key) => call("models_run_on_processor", { key }),
      remove: (key) => call("models_remove", { key }),
      openFolder: () => call("models_open_folder"),
    }),
    // Where the models are kept: state() = { path, default_path, chosen, pinned, moving } (moving: the MoveState of models_move.rs);
    // preview(dir) says what moving there would do and changes nothing; move(dir) moves the models and starts the app again on
    // the new folder (answers at once, the progress and the end arrive as "mango-models-dir" on window with the MoveState);
    // use(dir) takes a folder that has files of its own as it is and starts the app again; cancel() stops a move that has not
    // written the choice yet; restart() starts the app again after a move that left something behind or whose app could not
    // start again by itself (state "moved", with `left`: what stayed in the old folder, and `reason` when it is the app), once
    // the user has seen it. The state of the last move stays in state() until the next begins. They reject like `models`.
    modelsDir: Object.freeze({
      state: () => call("models_dir_state"),
      preview: (dir) => call("models_dir_preview", { dir }),
      move: (dir) => call("models_dir_move", { dir }),
      use: (dir) => call("models_dir_use", { dir }),
      cancel: () => call("models_dir_cancel"),
      restart: () => call("models_dir_restart"),
      // one model's files: previewModel(key, dir) says what putting them in `dir` would do (without a folder: back in the
      // models folder) and changes nothing; moveModel(key, dir) does it, with the same progress and end as move() but the app
      // goes on; cancel() stops it too. The model is where it was put from then on: it starts, downloads and is removed there.
      previewModel: (key, dir) => call("model_place_preview", { key, dir: dir ?? null }),
      moveModel: (key, dir) => call("model_place_move", { key, dir: dir ?? null }),
    }),
    // "Another model": search(text) = { type: "results", results: [{ id, downloads, likes, gated }] } for a name,
    // { type: "analysis", repo, analysis } for a link (or a result's id), { type: "tested", key, label } for the repo of
    // a model of the catalog; analyze({ file }) = the analysis of a GGUF of the computer, with whether it fits;
    // pickFile() = the path of a GGUF or null; add({ key, entry }) puts a quantization in the user's list, remove(key)
    // takes it out. They reject like `models`.
    otherModels: Object.freeze({
      search: (text) => call("other_models_search", { text }),
      analyze: (what) => call("other_models_analyze", { file: what.file }),
      pickFile: () => call("other_models_pick_file"),
      add: (candidate) => call("user_models_add", { key: candidate.key, entry: candidate.entry }),
      remove: (key) => call("user_models_remove", { key }),
    }),
    // The Hugging Face token (in the Windows Credential Manager, never in the page): status() = whether it is saved;
    // save(token) checks it with Hugging Face first. They reject like `models`.
    token: Object.freeze({
      status: () => call("token_status"),
      save: (token) => call("token_save", { token }),
      remove: () => call("token_remove"),
    }),
    // The computer's choices: setGpuUsed(name, used) leaves a card out of the models or gives it back; setSmallModels("one"
    // | "all") says where a model that fits one card runs. They reject like `models`.
    computer: Object.freeze({
      setGpuUsed: (name, used) => call("computer_set_gpu_used", { name, used }),
      setSmallModels: (smallModels) => call("computer_set_small_models", { smallModels }),
      // «How it is tuned»: the folder of the skill that tunes Mango Code on this PC, in File Explorer
      openOptimize: () => call("computer_open_optimize"),
      // «Update the engine»: the models on the disk that wait for the engine the app came with download it; it answers
      // the sentence to show
      updateEngine: () => call("computer_update_engine"),
      // «Measure this computer». measureModels() = the models that can be measured: [{ key, label, bytes, default }];
      // measurePlan(models) = { jobs: [{ model, label, place: { cards, threads }, today, skip, bytes, estimated_seconds }],
      // estimated_seconds } (the seconds are an estimate; `skip` is the sentence that says why a model is not tried there);
      // measure(models) starts and answers at once, rejecting with the sentence that says why it did not start (an answer being
      // written, the cards lent, a model loading, the models being moved, another measure); measureCancel() stops it within a
      // couple of seconds; measureState() = { revision, status: idle | measuring | restoring, model, label, place, step: memory |
      // loading | reading | reading_long | writing, done, total, estimated_seconds_left, tries: [{ model, label, place }], results: [rows of measure.json], end:
      // { state: finished | cancelled | yielded | failed, reason } | null, automatic }. `automatic`: a measure that started by itself (the
      // sending of the measures is on and rows are to measure again), which stops with `yielded` when the model or the cards are asked for. Every change of the state arrives as "mango-measure" on window,
      // `detail` is the state, in order (`revision`). The advice is in the computer's view (`measure.advice`) and in
      // `GET /control/computer`: adviceApply(id) takes it as a choice, adviceRemove(id) puts it back as it was.
      measureModels: () => call("computer_measure_models"),
      measurePlan: (models) => call("computer_measure_plan", { models }),
      measure: (models) => call("computer_measure", { models }),
      measureCancel: () => call("computer_measure_cancel"),
      measureState: () => call("computer_measure_state"),
      adviceApply: (id) => call("computer_advice_apply", { id }),
      adviceRemove: (id) => call("computer_advice_remove", { id }),
      // «Send the measures»: measureSendState() = { on, sent, pending, last } (`sent`: the combinations the server has, `pending`:
      // the objects waiting for the network, `last`: when the last one went through, RFC 3339, or null); measureSendSet(on) turns
      // it on or off and answers the new state, rejecting with the sentence that says why it could not be turned on (turning it
      // off empties what waits); measureSendPreview() = { items: [...] } the objects the rows of the measure would send, as they
      // would go. Every change of the state arrives as "mango-measure-send" on window, `detail` is the state.
      measureSendState: () => call("computer_measure_send_state"),
      measureSendSet: (on) => call("computer_measure_send_set", { on }),
      measureSendPreview: () => call("computer_measure_send_preview"),
    }),
    // "Lend the engine to my PCs": { enabled, listening, port, error, home, away } (home and away: { address, code } or null)
    engineShare: Object.freeze({
      state: () => call("engine_share_state"),
      setEnabled: (enabled) => call("engine_share_set_enabled", { enabled }),
      newKey: () => call("engine_share_new_key"),
    }),
    // «Use a server»: state() = { list: [{ id, label, url, key, models: [{ id, label, ctx, images, price?, name? }] }],
    // default: { server, model } | null }; add(address, key, context, asDefault) checks the server and saves it
    // ({ context: number } when the server does not say the context: nothing saved, the page asks with that number), with
    // its first model as the default if asked (the first start), then the app starts again; refresh(id) reads its models
    // again and answers what changed ({ gone: the name of the default model that is gone or null, context: { from, to }
    // or null }); remove(id) takes it away and the app starts again; setDefault(server, model) chooses the model of new
    // conversations on a server, null for the local one. They reject like `models`.
    servers: Object.freeze({
      state: () => call("servers_state"),
      add: (address, key, context, asDefault) =>
        call("servers_add", { address, key: key ?? null, context: context ?? null, asDefault: asDefault ?? null }),
      refresh: (id) => call("servers_refresh", { id }),
      remove: (id) => call("servers_remove", { id }),
      setDefault: (server, model) => call("servers_set_default", { server: server ?? null, model: model ?? null }),
    }),
    // "Use the engine of another PC": connect(code) checks the pasted code with that PC and, if it is
    // right, the app starts again on its engine; it rejects with { code, message } (bad_code, rejected, unreachable, no_models, not_mango).
    // disconnect() goes back to the engine of this PC.
    engineRemote: Object.freeze({
      connect: (code) => call("engine_remote_connect", { code }),
      disconnect: () => call("engine_remote_disconnect"),
    }),
    // What the interface remembers, kept by the app (ui_state.rs): load() = { entries, drafts, imported, preferred, restored,
    // old } (storage keys and draft documents, whether the browser's old storage was already copied, whether this page is
    // served from the port the app prefers, whether the state came from its backup, and the old storage as the app read it
    // while it is not copied); apply(ops) with ops = [{ area: "entries" | "drafts" | "superseded", key, value? }] (no value
    // removes the key); markImported(); putBlob(id, bytes) and getBlob(id) for the attachments of the drafts, by the hex
    // SHA-256 of their bytes (getBlob gives null when there is none); flushed(token, written) answers the app's request to write what
    // the page holds (the window event `mango-ui-state-flush`, `detail` is the token). They reject with { code, message }:
    // `unreadable` is a state file the app cannot read, and `message` says which.
    uiState: Object.freeze({
      load: () => call("ui_state_load"),
      apply: (ops) => call("ui_state_apply", { ops }),
      markImported: () => call("ui_state_mark_imported"),
      flushed: (token, written) => call("ui_state_flushed", { token, written }),
      putBlob: async (id, bytes) => {
        const body = new Uint8Array(64 + bytes.byteLength);
        body.set(new TextEncoder().encode(id));
        body.set(new Uint8Array(bytes), 64);
        await call("ui_blob_put", body.buffer);
      },
      getBlob: async (id) => {
        const found = new Uint8Array(await call("ui_blob_get", { id }));
        return found[0] === 1 ? found.slice(1).buffer : null;
      },
    }),
  });

  // Windows title bar of the same color as the top of the page: it recolors itself
  // when the theme changes (of the web UI or of the system).
  let last = "";
  const bg = (el) => {
    for (; el; el = el.parentElement) {
      const c = getComputedStyle(el).backgroundColor;
      const m = c.match(/rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?/);
      if (m && (m[4] === undefined || +m[4] > 0.5)) return [+m[1], +m[2], +m[3]].map(Math.round);
    }
    return null;
  };
  const sync = () => {
    if (!document.body) return;
    const rgb = bg(document.elementFromPoint(innerWidth / 2, 2)) || bg(document.body);
    if (!rgb || rgb.join() === last) return;
    last = rgb.join();
    call("set_titlebar_color", { r: rgb[0], g: rgb[1], b: rgb[2] }).catch(() => {});
  };
  addEventListener("DOMContentLoaded", sync);
  addEventListener("load", sync);
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => setTimeout(sync, 50));
  setInterval(sync, 1000);
})();
"#;

/// Registers the bridge commands together with the ones passed (those of lib.rs).
macro_rules! handlers {
    ($($extra:path),* $(,)?) => {
        tauri::generate_handler![$($extra),*]
    };
}
pub(crate) use handlers;

/// Error of the commands: the web UI reads `code` to choose the text (in Italian or English),
/// `message` is the technical detail.
#[derive(Serialize, Debug)]
pub struct BridgeError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

pub(crate) fn err(code: &'static str, message: impl Into<String>) -> BridgeError {
    BridgeError { code, message: message.into() }
}

/// A refusal shown to the user: the sentence alone (`mango_common::user_phrase`), and the whole error, with `what` it is
/// about, in `startup.log`.
pub(crate) fn shown(app: &AppHandle, code: &'static str, what: &str, e: anyhow::Error) -> BridgeError {
    if let Some(paths) = app.state::<crate::AppState>().paths.get() {
        crate::startup_log(paths, &format!("{what}: {e:#}"));
    }
    err(code, mango_common::user_phrase(&e))
}

// ---------------------------------------------------------------- folders

/// Windows folder picker (it already has "New folder"). `None` if the user cancels.
#[tauri::command]
async fn pick_folders(
    window: Window,
    title: Option<String>,
    multiple: bool,
    directory: Option<String>,
) -> Result<Option<Vec<String>>, BridgeError> {
    let mut dialog = rfd::FileDialog::new().set_can_create_directories(true);
    if let Some(t) = title {
        dialog = dialog.set_title(t);
    }
    // Windows opens the picker in the last folder it remembers: it opens at the folder the user was shown, or at the
    // nearest one of its parents that exists
    if let Some(start) = directory.as_deref().and_then(|d| Path::new(d).ancestors().find(|a| a.is_dir())) {
        dialog = dialog.set_directory(start);
    }
    let picked = crate::dialogs::centred(window, move |window| {
        let dialog = dialog.set_parent(window);
        if multiple { dialog.pick_folders() } else { dialog.pick_folder().map(|p| vec![p]) }
    })
    .await
    .map_err(|e| err("io", tr!("Non riesco ad aprire la finestra per scegliere la cartella ({e}).", "I cannot open the window to choose the folder ({e}).")))?;
    Ok(picked.map(|folders| folders.into_iter().map(|p| p.display().to_string()).collect()))
}

/// What the page is given for the files picked for a message: the length of a JSON header (4 bytes, big endian), the
/// header (`[{ "name", "size" }]`, one entry per file) and the files' bytes one after the other.
fn frame(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let header = serde_json::to_vec(&files.iter().map(|(name, bytes)| serde_json::json!({ "name": name, "size": bytes.len() })).collect::<Vec<_>>())
        .expect("a list of names and sizes is JSON");
    let mut body = Vec::with_capacity(4 + header.len() + files.iter().map(|(_, bytes)| bytes.len()).sum::<usize>());
    body.extend((header.len() as u32).to_be_bytes());
    body.extend(header);
    files.iter().for_each(|(_, bytes)| body.extend(bytes));
    body
}

/// Windows file picker for what a message takes (several files): `extensions` are listed first, then all files. The
/// answer is the files framed (`frame`), or an empty body if the user cancels.
#[tauri::command]
async fn pick_files(window: Window, title: String, extensions: Vec<String>) -> Result<Response, BridgeError> {
    let picked = crate::dialogs::centred(window, move |window| {
        rfd::FileDialog::new()
            .set_parent(window)
            .set_title(title)
            .add_filter(tr!("File accettati", "Accepted files"), &extensions)
            .add_filter(tr!("Tutti i file", "All files"), &["*"])
            .pick_files()
    })
    .await
    .map_err(|e| err("io", tr!("Non riesco ad aprire la finestra per scegliere i file ({e}).", "I cannot open the window to choose the files ({e}).")))?;
    let Some(paths) = picked else { return Ok(Response::new(Vec::new())) };
    // The files cross to the page as one body in memory: a file past this is refused before anything is read (arbitrary limit,
    // far above a picture or a document a model reads).
    const MOST: u64 = 256 * 1024 * 1024;
    let files = tauri::async_runtime::spawn_blocking(move || {
        let name_of = |path: &std::path::Path| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let sizes: Vec<u64> = paths.iter().map(|p| std::fs::metadata(p).map_or(0, |m| m.len())).collect();
        if let Some((path, size)) = paths.iter().zip(&sizes).find(|(_, size)| **size > MOST) {
            let (name, mb) = (name_of(path), size / (1024 * 1024));
            return Err(err("too_large", tr!("«{name}» pesa {mb} MB: si allegano file fino a 256 MB.", "«{name}» is {mb} MB: files up to 256 MB can be attached.")));
        }
        if sizes.iter().sum::<u64>() > 4 * MOST {
            return Err(err("too_large", tr!("I file scelti insieme superano 1 GB: allegane meno alla volta.", "The files chosen together are over 1 GB: attach fewer at a time.")));
        }
        paths
            .into_iter()
            .map(|path| {
                let name = name_of(&path);
                let bytes = std::fs::read(&path).map_err(|e| err("io", tr!("Non riesco a leggere «{name}»: {e}", "I cannot read «{name}»: {e}")))?;
                Ok((name, bytes))
            })
            .collect::<Result<Vec<_>, BridgeError>>()
    })
    .await
    .map_err(|e| err("io", e.to_string()))??;
    Ok(Response::new(frame(&files)))
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
    "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Valid Windows folder name, already trimmed of spaces at the edges.
fn valid_folder_name(raw: &str) -> Result<&str, BridgeError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(err("invalid", tr!("il nome è vuoto", "the name is empty")));
    }
    if name.chars().count() > 100 {
        return Err(err("invalid", tr!("il nome supera i 100 caratteri", "the name is longer than 100 characters")));
    }
    if name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        return Err(err("invalid", tr!("il nome contiene caratteri non ammessi da Windows", "the name contains characters Windows does not allow")));
    }
    if name.ends_with('.') {
        return Err(err("invalid", tr!("il nome non può finire con un punto", "the name cannot end with a dot")));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return Err(err("invalid", tr!("nome riservato da Windows", "name reserved by Windows")));
    }
    Ok(name)
}

pub(crate) fn projects_root(app: &AppHandle) -> Result<PathBuf, BridgeError> {
    // Development builds only: the tests make their projects in a folder of their own, never in the user's Documents.
    #[cfg(debug_assertions)]
    if let Some(root) = std::env::var_os("MANGO_PROJECTS_FOLDER").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Ok(root);
    }
    let docs = app
        .path()
        .document_dir()
        .map_err(|e| err("io", tr!("cartella Documenti non trovata: {e}", "Documents folder not found: {e}")))?;
    Ok(docs.join("Mango Code"))
}

fn create_in(root: &Path, raw: &str) -> Result<PathBuf, BridgeError> {
    let name = valid_folder_name(raw)?;
    std::fs::create_dir_all(root).map_err(|e| err("io", format!("{}: {e}", root.display())))?;
    let dir = root.join(name);
    match std::fs::create_dir(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(err("exists", dir.display().to_string())),
        Err(e) => Err(err("io", format!("{}: {e}", dir.display()))),
    }
}

#[tauri::command]
fn projects_folder(app: AppHandle) -> Result<String, BridgeError> {
    projects_root(&app).map(|p| p.display().to_string())
}

/// The folder chosen to create a project in: an existing one, by absolute path (a relative one would be taken from the
/// app's working folder). The projects folder is the one place that is made when it is not there yet: it is where the
/// dialog proposes to create the first project.
fn existing_parent(raw: &str, projects: &Path) -> Result<PathBuf, BridgeError> {
    let p = PathBuf::from(raw);
    // Windows does not tell capitals apart, and `/` is `\`: components compare the way the file system does.
    let key = |path: &Path| path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    if key(&p) == key(projects) {
        std::fs::create_dir_all(&p).map_err(|e| err("io", format!("{}: {e}", p.display())))?;
    }
    if !p.is_absolute() || !p.is_dir() {
        return Err(err("invalid", tr!("la cartella «{raw}» non esiste", "the folder «{raw}» does not exist")));
    }
    Ok(p)
}

/// Creates `<parent>\<name>` (without `parent`, `Documents\Mango Code\<name>`) and returns the path.
#[tauri::command]
async fn create_project(app: AppHandle, name: String, parent: Option<String>) -> Result<String, BridgeError> {
    let root = match parent {
        Some(p) => existing_parent(&p, &projects_root(&app)?)?,
        None => projects_root(&app)?,
    };
    create_in(&root, &name).map(|p| p.display().to_string())
}

// ---------------------------------------------------------------- clipboard

/// Above this threshold (bytes) an image file copied from File Explorer is not brought into the prompt.
const MAX_CLIPBOARD_FILE: u64 = 25 * 1024 * 1024;

fn encode_png(img: &image::DynamicImage) -> Result<Vec<u8>, BridgeError> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| err("io", format!("PNG encoding: {e}")))?;
    Ok(out.into_inner())
}

/// First image among the copied files (File Explorer), as PNG.
fn clipboard_file_image(files: &[PathBuf]) -> Result<Option<Vec<u8>>, BridgeError> {
    const EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
    let Some(path) = files.iter().find(|f| {
        f.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
    }) else {
        return Ok(None);
    };
    let size = std::fs::metadata(path).map_err(|e| err("io", format!("{}: {e}", path.display())))?.len();
    if size > MAX_CLIPBOARD_FILE {
        return Err(err("too_large", format!("{}: {size} bytes", path.display())));
    }
    let bytes = std::fs::read(path).map_err(|e| err("io", format!("{}: {e}", path.display())))?;
    let img = image::load_from_memory(&bytes).map_err(|e| err("io", format!("{}: {e}", path.display())))?;
    encode_png(&img).map(Some)
}

/// Image in the native clipboard (bitmap, or first image file copied from File Explorer) as PNG.
/// Empty response if there is nothing to paste.
#[tauri::command]
async fn read_clipboard_image() -> Result<Response, BridgeError> {
    use arboard::Error;
    let clipboard_error = |e: Error| err("io", tr!("appunti: {e}", "clipboard: {e}"));
    let mut clip = arboard::Clipboard::new().map_err(clipboard_error)?;
    match clip.get_image() {
        Ok(data) => {
            let rgba = image::RgbaImage::from_raw(data.width as u32, data.height as u32, data.bytes.into_owned())
                .ok_or_else(|| err("io", tr!("immagine degli appunti incoerente", "inconsistent clipboard image")))?;
            return Ok(Response::new(encode_png(&image::DynamicImage::ImageRgba8(rgba))?));
        }
        Err(Error::ContentNotAvailable) => {}
        Err(e) => return Err(clipboard_error(e)),
    }
    match clip.get().file_list() {
        Ok(files) => Ok(Response::new(clipboard_file_image(&files)?.unwrap_or_default())),
        Err(Error::ContentNotAvailable) => Ok(Response::new(Vec::new())),
        Err(e) => Err(clipboard_error(e)),
    }
}

// ---------------------------------------------------------------- external links

/// Opens in the default browser only http, https and mailto: no local files or other schemes.
fn open_in_browser(url: &str) -> Result<(), BridgeError> {
    let parsed = Url::parse(url).map_err(|e| err("invalid", format!("{url}: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https" | "mailto") {
        return Err(err("invalid", tr!("schema non ammesso: {}", "scheme not allowed: {}", parsed.scheme())));
    }
    crate::supervisor::open_outside_job(parsed.as_str()).map_err(|e| err("io", format!("{url}: {e}")))
}

#[tauri::command]
fn open_external(url: String) -> Result<(), BridgeError> {
    open_in_browser(&url)
}

/// A page of the app itself: local loading page or web UI on the agent server (its own port). Nothing else may take
/// the window's place: a local file (file://) the agent made, or the development server of a project on another local
/// port, would get the whole bridge (the capability is for the agent's origin only, `install`).
fn is_internal(url: &Url, agent_port: u16) -> bool {
    match url.scheme() {
        "http" | "https" => match url.host_str() {
            Some("127.0.0.1") => url.port() == Some(agent_port),
            Some("tauri.localhost") => url.port().is_none(),
            _ => false,
        },
        "tauri" | "about" => true,
        _ => false,
    }
}

// ---------------------------------------------------------------- project files

/// The types of file that are opened with their Windows program from here: documents, text, images, sound and video.
/// The agent writes these files, and many other types run code or launch a program when opened (scripts, shortcuts,
/// installers, documents with macros, settings files): everything else is only shown in File Explorer.
const OPENABLE: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "csv", "tsv", "json", "xml",
    "log", "html", "htm", "svg", "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "mp3", "wav", "ogg", "m4a",
    "flac", "mp4", "webm", "mov", "mkv", "avi", "zip",
];

fn can_open(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OPENABLE.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Project folders the agent server knows (main folder and any working copies).
pub(crate) fn agent_projects() -> Result<Vec<PathBuf>, BridgeError> {
    let url = format!("http://127.0.0.1:{}/project", crate::agent_port());
    let body = mango_common::internet::agent(&url, std::time::Duration::from_secs(3))
        .get(&url)
        .call()
        .map_err(|e| err("unavailable", format!("{url}: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| err("unavailable", format!("{url}: {e}")))?;
    let list: Vec<serde_json::Value> = serde_json::from_str(&body)
        .map_err(|e| err("unavailable", tr!("{url}: risposta non valida: {e}", "{url}: invalid response: {e}")))?;
    Ok(project_dirs(&list))
}

/// The folders of the agent's projects and their sandboxes. The agent also lists a "global" project whose folder is `/`: the
/// root of a disk is every folder, not a project, so roots are left out (otherwise every file on C: would count as "in a project").
fn project_dirs(list: &[serde_json::Value]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for p in list {
        dirs.extend(p.get("worktree").and_then(|w| w.as_str()).map(PathBuf::from));
        let sandboxes = p.get("sandboxes").and_then(|s| s.as_array());
        dirs.extend(sandboxes.into_iter().flatten().filter_map(|s| s.as_str()).map(PathBuf::from));
    }
    dirs.retain(|d| d.parent().is_some());
    dirs
}

#[cfg(test)]
mod project_dirs_tests {
    use super::*;

    #[test]
    fn the_global_project_and_disk_roots_are_not_projects() {
        let list = serde_json::json!([
            { "worktree": "/" },
            { "worktree": "C:\\", "sandboxes": ["D:\\"] },
            { "worktree": "C:\\Users\\Alice\\Documents\\Mango Code\\ricette", "sandboxes": ["C:\\Users\\Alice\\sandbox-1"] }
        ]);
        let dirs = project_dirs(list.as_array().unwrap());
        assert_eq!(
            dirs,
            vec![PathBuf::from("C:\\Users\\Alice\\Documents\\Mango Code\\ricette"), PathBuf::from("C:\\Users\\Alice\\sandbox-1")]
        );
    }
}

/// Windows path without the `\\?\` prefix that `canonicalize` adds: Windows programs do not like it.
pub(crate) fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// An existing file or folder, by its whole path. The paths are those of the cards in the chat: the files the agent
/// wrote, and it writes where the user or the model says, also outside a project, so a card opens its file wherever it
/// is. What opens with its Windows program is decided by the type of the file (`OPENABLE`), not by its folder.
pub(crate) async fn existing_path(raw: String) -> Result<PathBuf, BridgeError> {
    let path = PathBuf::from(&raw);
    if !path.is_absolute() {
        return Err(err("invalid", tr!("percorso non assoluto: {raw}", "path is not absolute: {raw}")));
    }
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::canonicalize(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => err("not_found", path.display().to_string()),
            std::io::ErrorKind::PermissionDenied => err("unreadable", format!("{}: {e}", path.display())),
            _ => err("io", format!("{}: {e}", path.display())),
        })
    })
    .await
    .map_err(|e| err("io", e.to_string()))?
}

#[derive(Serialize)]
struct FileInfo {
    size: u64,
    #[serde(rename = "isDir")]
    is_dir: bool,
}

/// Size of a file the agent wrote (for the card in the chat). `not_found` if it was deleted.
#[tauri::command]
async fn file_info(path: String) -> Result<FileInfo, BridgeError> {
    let real = existing_path(path).await?;
    let meta = std::fs::metadata(&real).map_err(|e| err("io", format!("{}: {e}", real.display())))?;
    Ok(FileInfo { size: if meta.is_dir() { 0 } else { meta.len() }, is_dir: meta.is_dir() })
}

/// Opens the file with the default Windows program (folders in File Explorer); a type outside `OPENABLE` is refused.
#[tauri::command]
async fn open_path(path: String) -> Result<(), BridgeError> {
    let real = existing_path(path).await?;
    if real.is_file() && !can_open(&real) {
        return Err(err("blocked_type", real.display().to_string()));
    }
    crate::supervisor::open_outside_job(&plain(&real).to_string_lossy()).map_err(|e| err("io", format!("{}: {e}", real.display())))
}

/// Shows the file in File Explorer, already selected.
#[tauri::command]
async fn reveal_path(app: AppHandle, path: String) -> Result<(), BridgeError> {
    let real = existing_path(path).await?;
    app.opener()
        .reveal_item_in_dir(plain(&real))
        .map_err(|e| err("io", format!("{}: {e}", real.display())))
}

// ---------------------------------------------------------------- title bar

/// Colors the Windows title bar (Windows 11; on Windows 10 it stays the system one).
/// Text and buttons become light on a dark background and dark on a light one.
#[tauri::command]
fn set_titlebar_color(window: Window, r: u8, g: u8, b: u8) -> Result<(), BridgeError> {
    use windows::Win32::Foundation::{BOOL, HWND};
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    let hwnd = HWND(window.hwnd().map_err(|e| err("io", tr!("finestra: {e}", "window: {e}")))?.0);
    // perceived luminance: above half scale the background is light
    let dark = (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000 < 128;
    let caption: u32 = r as u32 | (g as u32) << 8 | (b as u32) << 16; // COLORREF = 0x00BBGGRR
    let text: u32 = if dark { 0x00F0F0F0 } else { 0x00101010 };
    let dark_mode = BOOL::from(dark);
    unsafe {
        let set = |attr, ptr: *const std::ffi::c_void, size: usize| {
            DwmSetWindowAttribute(hwnd, attr, ptr, size as u32)
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_mode as *const _ as _, std::mem::size_of::<BOOL>())
            .map_err(|e| err("io", tr!("tema scuro della barra: {e}", "title bar dark theme: {e}")))?;
        set(DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4)
            .map_err(|e| err("io", tr!("colore della barra: {e}", "title bar color: {e}")))?;
        set(DWMWA_TEXT_COLOR, &text as *const _ as _, 4)
            .map_err(|e| err("io", tr!("colore del titolo: {e}", "title text color: {e}")))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- window

/// The web UI served by the agent (this app's agent, on the port it really bound, nothing else on the computer) gets the
/// bridge like the loading page; `capabilities/default.json` covers the local page. Called once the agent answers, before the
/// window goes to it, and again if a restart brought the agent to another port.
pub fn allow_agent_page(app: &AppHandle, port: u16) -> tauri::Result<()> {
    static ALLOWED: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    let mut allowed = ALLOWED.lock().unwrap();
    if allowed.contains(&port) {
        return Ok(());
    }
    let mut agent_ui = CapabilityBuilder::new(format!("agent-ui-{port}")).local(false).webview("main").remote(format!("http://127.0.0.1:{port}"));
    for permission in ["core:default", "dialog:default", "opener:default", "mango-bridge:default"] {
        agent_ui = agent_ui.permission(permission);
    }
    app.add_capability(agent_ui)?;
    allowed.push(port);
    Ok(())
}

/// Registers the bridge plugin.
pub fn install(app: &App) -> tauri::Result<()> {
    app.handle().plugin(
        Builder::<Wry>::new("mango-bridge")
            .invoke_handler(tauri::generate_handler![
                pick_folders,
                pick_files,
                projects_folder,
                create_project,
                read_clipboard_image,
                open_external,
                crate::notify::notify_show,
                file_info,
                open_path,
                reveal_path,
                set_titlebar_color,
                crate::downloads::models_download,
                crate::downloads::models_pause,
                crate::downloads::models_resume,
                crate::downloads::models_cancel,
                crate::model_choices::models_set_default,
                crate::model_choices::models_set_image_default,
                crate::model_choices::models_set_choices,
                crate::model_choices::models_run_on_processor,
                crate::model_choices::models_remove,
                crate::model_choices::models_open_folder,
                crate::models_move::models_dir_state,
                crate::models_move::models_dir_preview,
                crate::models_move::models_dir_move,
                crate::models_move::models_dir_use,
                crate::models_move::models_dir_cancel,
                crate::models_move::models_dir_restart,
                crate::models_move::model_place_preview,
                crate::models_move::model_place_move,
                crate::model_choices::computer_set_gpu_used,
                crate::model_choices::computer_set_small_models,
                crate::model_choices::computer_open_optimize,
                crate::model_choices::computer_update_engine,
                crate::measure::computer_measure_models,
                crate::measure::computer_measure_plan,
                crate::measure::computer_measure,
                crate::measure::computer_measure_cancel,
                crate::measure::computer_measure_state,
                crate::measure::computer_advice_apply,
                crate::measure::computer_advice_remove,
                crate::measure_send::computer_measure_send_state,
                crate::measure_send::computer_measure_send_set,
                crate::measure_send::computer_measure_send_preview,
                crate::other_models::bridge::other_models_search,
                crate::other_models::bridge::other_models_analyze,
                crate::other_models::bridge::other_models_pick_file,
                crate::other_models::bridge::user_models_add,
                crate::other_models::bridge::user_models_remove,
                crate::other_models::bridge::token_status,
                crate::other_models::bridge::token_save,
                crate::other_models::bridge::token_remove,
                crate::tray::settings_pending,
                crate::zoom::zoom_get,
                crate::zoom::zoom_set,
                crate::preview::preview_place,
                crate::preview::preview_go,
                crate::preview::preview_nav,
                crate::preview::preview_state,
                crate::preview::preview_capture,
                crate::preview::preview_external,
                crate::preview::preview_file,
                crate::chrome::chrome_info,
                crate::chrome::chrome_set_enabled,
                crate::team::team_info,
                crate::team::team_set_key,
                crate::team::team_remove_key,
                crate::team::team_save,
                crate::phone::phone_state,
                crate::phone::phone_set_enabled,
                crate::phone::phone_new_key,
                crate::dictation::dictation_state,
                crate::dictation::dictation_set_enabled,
                crate::engine_share::engine_share_state,
                crate::engine_share::engine_share_set_enabled,
                crate::engine_share::engine_share_new_key,
                crate::engine_remote::engine_remote_connect,
                crate::servers::servers_state,
                crate::servers::servers_add,
                crate::servers::servers_refresh,
                crate::servers::servers_remove,
                crate::servers::servers_set_default,
                crate::engine_remote::engine_remote_disconnect,
                crate::report::ui_log,
                crate::report::report_problem,
                crate::report::report_info,
                crate::report::open_logs_folder,
                crate::updater::update_state,
                crate::updater::update_check,
                crate::updater::update_set_automatic,
                crate::updater::update_install,
                crate::close_notice::close_notice_answer,
                crate::close_notice::close_notice_seen,
                crate::ui_state::ui_state_load,
                crate::ui_state::ui_state_apply,
                crate::ui_state::ui_state_mark_imported,
                crate::ui_state::ui_state_flushed,
                crate::ui_state::ui_blob_put,
                crate::ui_state::ui_blob_get
            ])
            .build(),
    )
}

/// Main window options that the bridge needs: script, file drag and drop, and external links.
pub fn window<'a>(
    builder: WebviewWindowBuilder<'a, Wry, App>,
    app: &AppHandle,
) -> WebviewWindowBuilder<'a, Wry, App> {
    let for_nav = app.clone();
    builder
        .initialization_script(INIT_SCRIPT)
        // Tauri intercepts drag&drop by default and the page would not receive the HTML5 events
        .disable_drag_drop_handler()
        // target=_blank and window.open: never a second app window, always the default browser
        .on_new_window(move |url, _| {
            if let Err(e) = open_in_browser(url.as_str()) {
                eprintln!("external link not opened: {}", e.message);
            }
            NewWindowResponse::Deny
        })
        // a link without a target that would take the window out of the app goes to the browser
        .on_navigation(move |url| {
            // The app's first page is its own (the logo): a restart of the agent comes back to it.
            if url.host_str() == Some("tauri.localhost") {
                let _ = for_nav.state::<crate::AppState>().app_page.set(url.clone());
            }
            if is_internal(url, crate::agent_port()) {
                // another page of the window: the panel of the previous one must not stay over it
                crate::preview::hide(&for_nav);
                return true;
            }
            if let Err(e) = open_in_browser(url.as_str()) {
                eprintln!("external link not opened: {}", e.message);
            }
            false
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files a message takes reach the page as one body: the length of a JSON header (4 bytes), the header with each
    /// file's name and size, and the bytes one after the other.
    #[test]
    fn the_picked_files_are_framed_with_their_names_and_sizes_in_front() {
        let framed = frame(&[("a.txt".to_string(), b"hello".to_vec()), ("b.bin".to_string(), vec![1, 2, 3])]);
        let length = u32::from_be_bytes(framed[..4].try_into().unwrap()) as usize;
        let header: serde_json::Value = serde_json::from_slice(&framed[4..4 + length]).unwrap();
        assert_eq!(header, serde_json::json!([{ "name": "a.txt", "size": 5 }, { "name": "b.bin", "size": 3 }]));
        assert_eq!(&framed[4 + length..], b"hello");
    }

    /// Every command the page calls through the bridge has its permission (`build.rs`) and its handler in the plugin:
    /// without either, the call is refused only when the user presses the button.
    #[test]
    fn every_command_of_the_script_is_allowed_and_registered() {
        let build = include_str!("../build.rs");
        let source = include_str!("bridge.rs");
        let start = source.find(".invoke_handler(tauri::generate_handler![").unwrap();
        // the names in the plugin's list, whole: `token_save` is not found inside `crate::x::other_token_save`
        let registered: Vec<&str> = source[start..start + source[start..].find(']').unwrap()]
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .collect();
        let called: Vec<&str> = INIT_SCRIPT.split("call(\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        assert!(called.contains(&"other_models_search") && called.contains(&"token_save"), "{called:?}");
        for command in called {
            assert!(build.contains(&format!("\"{command}\"")), "{command} has no permission in build.rs");
            assert!(registered.contains(&command), "{command} is not registered in the plugin");
        }
    }

    #[test]
    fn valid_and_invalid_names() {
        assert_eq!(valid_folder_name("  My site ").unwrap(), "My site");
        assert_eq!(valid_folder_name("v1.2").unwrap(), "v1.2");
        for bad in ["", "   ", "a/b", "a\\b", "a:b", "a*", "a?", "a\"b", "a<b", "a|b", "end.", "con", "NUL.txt", "lpt3"] {
            assert!(valid_folder_name(bad).is_err(), "{bad:?} should have been rejected");
        }
        assert!(valid_folder_name(&"x".repeat(101)).is_err());
        assert!(valid_folder_name("console").is_ok());
    }

    #[test]
    fn a_project_is_created_only_inside_an_existing_absolute_folder() {
        let base = std::env::temp_dir().join(format!("mango-bridge-parent-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let projects = base.join("Mango Code");
        assert_eq!(existing_parent(&base.display().to_string(), &projects).unwrap(), base);
        for bad in ["projects", r"..\x", "", r"C:\does\not\exist\at\all"] {
            assert_eq!(existing_parent(bad, &projects).unwrap_err().code, "invalid", "{bad:?}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_projects_folder_is_made_when_it_is_the_chosen_place() {
        let base = std::env::temp_dir().join(format!("mango-bridge-projects-{}", std::process::id()));
        let projects = base.join("Mango Code");
        assert!(!projects.exists());
        assert_eq!(existing_parent(&projects.display().to_string(), &projects).unwrap(), projects);
        assert!(projects.is_dir());
        // the same folder spelled with other capitals and slashes is the same folder
        std::fs::remove_dir(&projects).unwrap();
        let spelled = projects.display().to_string().to_uppercase().replace('\\', "/");
        existing_parent(&spelled, &projects).unwrap();
        assert!(projects.is_dir());
        // another folder that does not exist is still refused, and nothing is made for it
        let other = base.join("Elsewhere");
        assert_eq!(existing_parent(&other.display().to_string(), &projects).unwrap_err().code, "invalid");
        assert!(!other.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn creates_and_rejects_a_duplicate() {
        let root = std::env::temp_dir().join(format!("mango-bridge-test-{}", std::process::id()));
        let dir = create_in(&root, "Test").unwrap();
        assert!(dir.is_dir());
        let e = create_in(&root, "Test").unwrap_err();
        assert_eq!(e.code, "exists");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn internal_and_external_links() {
        let u = |s: &str| Url::parse(s).unwrap();
        let internal = |s: &str| is_internal(&u(s), 4096);
        assert!(internal("http://127.0.0.1:4096/abc"));
        assert!(internal("http://tauri.localhost/index.html"));
        assert!(internal("tauri://localhost/index.html"));
        assert!(!internal("https://example.com/"));
        assert!(!internal("mailto:a@b.it"));
        assert!(!internal("file:///C:/Users/a/site/index.html"));
        assert!(!internal("data:text/html,hello"));
        // another local port is another program (a project's development server): no bridge
        assert!(!internal("http://127.0.0.1:5173/"));
        assert!(!internal("http://127.0.0.1/"));
        assert!(!internal("http://localhost:5173/"));
        assert!(!internal("http://localhost:4096/"));
        assert!(!internal("http://tauri.localhost:5173/"));
        assert!(is_internal(&u("http://127.0.0.1:52356/"), 52356));
    }

    #[test]
    fn a_file_is_found_wherever_it_is() {
        let base = std::env::temp_dir().join(format!("mango-bridge-files-{}", std::process::id()));
        std::fs::create_dir_all(base.join("elsewhere")).unwrap();
        let file = base.join("elsewhere").join("b.docx");
        std::fs::write(&file, b"x").unwrap();
        let find = |raw: &Path| tauri::async_runtime::block_on(existing_path(raw.display().to_string()));

        // no project holds it: it is found all the same, by its real path
        assert_eq!(find(&file).unwrap(), std::fs::canonicalize(&file).unwrap());
        assert_eq!(find(&base.join("elsewhere").join("..").join("elsewhere").join("b.docx")).unwrap(), std::fs::canonicalize(&file).unwrap());
        assert_eq!(find(&base.join("gone.docx")).unwrap_err().code, "not_found");
        // a path without its drive is not a place on this computer
        assert_eq!(find(Path::new("b.docx")).unwrap_err().code, "invalid");
        assert_eq!(find(Path::new("/elsewhere/b.docx")).unwrap_err().code, "invalid");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn only_documents_and_media_are_opened_and_windows_prefix() {
        // Whatever is not on the list stays closed: one of each kind that runs (program, script, shortcut, macro), the case of
        // the extension, the double extension and none.
        for bad in ["a.exe", "a.BAT", "x/y.ps1", "a.lnk", "a.docm", "a", "a.docx.exe"] {
            assert!(!can_open(Path::new(bad)), "{bad}");
        }
        for ok in ["a.docx", "a.html", "a.pdf", "a.txt", "A.PNG", "x/y.mp4", "a.b.xlsx"] {
            assert!(can_open(Path::new(ok)), "{ok}");
        }
        assert_eq!(plain(Path::new(r"\\?\C:\Users\x\a.docx")), PathBuf::from(r"C:\Users\x\a.docx"));
        assert_eq!(plain(Path::new(r"\\?\UNC\server\s\a.docx")), PathBuf::from(r"\\?\UNC\server\s\a.docx"));
        assert_eq!(plain(Path::new(r"C:\a.docx")), PathBuf::from(r"C:\a.docx"));
    }
}
