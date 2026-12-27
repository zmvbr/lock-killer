import "@fontsource-variable/archivo/wdth.css";
import "./styles.css";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { fold, inkButtons, padlock, play, pullOut, setLetters, slab, SNAP, unfold, type LockState } from "./motion";

interface Holder {
  pid: number;
  name: string;
  startedAt: number;
  protected: boolean;
  exe: string | null;
  command: string | null;
  files: string[];
  moreFiles: boolean;
  currentFolder: string | null;
}

interface Report {
  path: string;
  isFolder: boolean;
  unchecked: number;
  holders: Holder[];
}

interface Row {
  el: HTMLLIElement;
  signature: string;
}

const REFRESH_MS = 2000;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const list = $<HTMLUListElement>("list");
const headline = $("headline");
const detail = $("detail");
const side = $("side");
const sideTitle = $("side-title");
const sideActions = $("side-actions");
const lock = padlock(document.querySelector<HTMLElement>(".pane")!, document.querySelector<HTMLElement>(".wash")!);
const input = $<HTMLInputElement>("path");
const toast = $("toast");

/** The path being watched. Empty until the user gives one. */
let target = "";
let report: Report | null = null;
let scanError: string | null = null;
let expanded: string | null = null;
/** Processes the user is being asked about, fixed when "Kill all" is pressed. */
let confirmAll: Holder[] | null = null;
let killing = false;
const rows = new Map<string, Row>();

const keyOf = (p: Holder) => `${p.pid}:${p.startedAt}`;
const displayName = (name: string) => name.replace(/\.exe$/i, "");
const baseName = (path: string) => path.split("\\").filter(Boolean).pop() ?? path;
const errorText = (e: unknown) => (typeof e === "string" ? e : String(e));
const plural = (n: number, one: string, many: string) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;

/** Text always goes in as text nodes: process names and paths are untrusted. */
function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const el = Object.assign(document.createElement(tag), props);
  el.append(...children);
  return el;
}

function uptime(startedAt: number): string {
  if (!startedAt) return "";
  const s = Math.max(0, Math.floor(Date.now() / 1000 - startedAt));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`;
}

function reason(p: Holder): string {
  const [first] = p.files;
  if (p.moreFiles) return `Using more than ${p.files.length} files`;
  if (p.files.length > 1) return `Using ${p.files.length} files`;
  if (first === "\\") return "Has this folder open";
  if (first) return `Using ${first}`;
  return p.currentFolder === report?.path ? "Running in this folder" : `Running in ${p.currentFolder}`;
}

const icons = new Map<string, Promise<ImageData | null>>();
function loadIcon(exe: string): Promise<ImageData | null> {
  let icon = icons.get(exe);
  if (!icon) {
    icon = invoke<ArrayBuffer>("icon", { exe }).then(
      (bytes) => (bytes.byteLength ? new ImageData(new Uint8ClampedArray(bytes), 64) : null),
      () => null,
    );
    icons.set(exe, icon);
  }
  return icon;
}

/** The program's own icon, or its first letter when it has none. */
function buildIcon(p: Holder): HTMLElement {
  const tile = h("span", { className: "icon" }, displayName(p.name).charAt(0).toUpperCase());
  tile.setAttribute("aria-hidden", "true");
  if (p.exe) {
    void loadIcon(p.exe).then((image) => {
      if (!image) return;
      const canvas = h("canvas", { width: 64, height: 64 });
      canvas.getContext("2d")!.putImageData(image, 0, 0);
      tile.replaceChildren(canvas);
      tile.classList.add("drawn");
    });
  }
  return tile;
}

function buildPanel(p: Holder, key: string): HTMLElement {
  const facts = h("dl");
  const fact = (label: string, value: string) => facts.append(h("dt", {}, label), h("dd", {}, value));
  if (p.command) fact("Command", p.command);
  if (p.currentFolder) fact("Running in", p.currentFolder);
  if (p.files.length) fact("Open", p.files.map((f) => (f === "\\" ? "This folder" : f)).join("\n") + (p.moreFiles ? "\n…and more" : ""));

  const body = h("div", { className: "panel-body" }, facts);
  const panel = h("div", { className: "panel", id: `panel-${key}` }, body);
  if (p.protected) {
    body.append(h("p", { className: "note" }, "Windows needs this process, so it can't be stopped here."));
    return panel;
  }
  body.append(h("p", { className: "note" }, "It closes at once. Unsaved work in it is lost."));
  const kill = h(
    "button",
    { className: `btn kill${killing ? " busy" : ""}`, disabled: killing, onclick: () => void killAll([p]) },
    killing ? "Stopping" : `Kill ${displayName(p.name)}`,
  );
  kill.dataset.act = "confirm";
  const cancel = h("button", { className: "btn", onclick: () => collapse(key) }, "Cancel");
  body.append(h("div", { className: "actions" }, kill, cancel));
  return panel;
}

function fillRow(row: Row, p: Holder, key: string) {
  const isOpen = expanded === key;
  const why = reason(p);
  const toggle = h(
    "button",
    { className: "summary", onclick: () => (expanded === key ? collapse(key) : expand(key, false)) },
    buildIcon(p),
    h(
      "span",
      { className: "who" },
      h("span", { className: "name" }, displayName(p.name)),
      h("span", { className: "why", title: why }, why),
    ),
    h(
      "span",
      { className: "facts" },
      h("span", {}, `PID ${p.pid}`),
      h("span", { className: "uptime" }, uptime(p.startedAt)),
    ),
  );
  toggle.dataset.act = "toggle";
  toggle.setAttribute("aria-expanded", String(isOpen));
  if (isOpen) toggle.setAttribute("aria-controls", `panel-${key}`);

  const quick = h("div", { className: "quick" });
  if (p.protected) {
    quick.append(h("span", { className: "tag" }, "Windows"));
  } else {
    const kill = h("button", { className: "btn", onclick: () => expand(key, true) }, "Kill");
    kill.dataset.act = "kill";
    kill.setAttribute("aria-label", `Kill ${displayName(p.name)}, PID ${p.pid}`);
    quick.append(kill);
  }

  // Keep keyboard focus in place when a live update rebuilds the row.
  const focused = row.el.contains(document.activeElement)
    ? (document.activeElement as HTMLElement).dataset.act
    : undefined;
  const wasOpen = row.el.classList.contains("open");
  const oldPanel = row.el.querySelector<HTMLElement>(".panel:not([inert])");
  row.el.classList.toggle("open", isOpen);
  row.el.replaceChildren(h("div", { className: "line" }, toggle, quick));
  if (isOpen) {
    const panel = buildPanel(p, key);
    row.el.append(panel);
    if (!wasOpen) unfold(panel);
  } else if (oldPanel) {
    oldPanel.removeAttribute("id");
    oldPanel.querySelectorAll<HTMLElement>("[data-act]").forEach((b) => delete b.dataset.act);
    row.el.append(oldPanel);
    fold(oldPanel);
  }
  if (focused) row.el.querySelector<HTMLElement>(`[data-act="${focused}"]`)?.focus();
}

function render() {
  const holders = scanError ? [] : (report?.holders ?? []);
  const wanted = new Set(holders.map(keyOf));
  for (const [key, row] of rows) {
    if (wanted.has(key)) continue;
    // When the list goes away as a whole, it slides out with its rows in it.
    if (holders.length) pullOut(row.el);
    else {
      row.el.classList.add("stale", "leaving");
      window.setTimeout(() => row.el.remove(), 500);
    }
    rows.delete(key);
  }
  if (holders.length) list.querySelectorAll(".stale").forEach((el) => el.remove());
  let next = list.firstElementChild;
  let arriving = 0;
  for (const p of holders) {
    const key = keyOf(p);
    let row = rows.get(key);
    if (!row) {
      row = { el: h("li"), signature: "" };
      rows.set(key, row);
      void play(
        row.el,
        [{ transform: "translateX(-48px) scale(0.96)", opacity: 0 }, { transform: "none", opacity: 1 }],
        { duration: 640, delay: 160 + Math.min(arriving++, 10) * 55, easing: SNAP, fill: "backwards" },
      );
    }
    const signature = JSON.stringify([p, expanded === key, killing]);
    if (signature !== row.signature) {
      row.signature = signature;
      fillRow(row, p, key);
    } else {
      row.el.querySelector(".uptime")!.textContent = uptime(p.startedAt);
    }
    while (next?.classList.contains("leaving")) next = next.nextElementSibling;
    if (next === row.el) next = next.nextElementSibling;
    else list.insertBefore(row.el, next);
  }
  renderSide(holders);
  renderState(holders.length);
}

let sideSignature = "";
function renderSide(holders: Holder[]) {
  side.inert = holders.length === 0;
  const killable = holders.filter((p) => !p.protected);
  const signature = JSON.stringify([holders.length, killable.length, confirmAll?.map(keyOf), killing]);
  if (side.inert || signature === sideSignature) return;
  sideSignature = signature;

  sideActions.replaceChildren();
  if (confirmAll) {
    const doomed = confirmAll;
    sideTitle.textContent = "Unsaved work in them is lost.";
    const kill = h(
      "button",
      { className: `btn kill${killing ? " busy" : ""}`, disabled: killing, onclick: () => void killAll(doomed) },
      killing ? "Stopping" : `Kill all ${doomed.length}`,
    );
    sideActions.append(h("button", { className: "btn", onclick: () => askAll(null) }, "Cancel"), kill);
    if (!killing) kill.focus();
    return;
  }
  sideTitle.textContent = "In use by";
  if (killable.length > 1) {
    sideActions.append(h("button", { className: "btn", onclick: () => askAll(killable) }, "Kill all"));
  }
}

/** The padlock, its color and the text under it all follow this one state. */
function renderState(holding: number) {
  let state: LockState;
  let title: string;
  let text: string;
  if (!target) {
    [state, title, text] = ["idle", "Drop a locked file", "Or a folder. See what is using it, and stop it."];
  } else if (scanError) {
    [state, title, text] = ["error", "Can't check this", scanError];
  } else if (!report) {
    [state, title, text] = ["checking", "Checking…", baseName(target)];
  } else if (holding) {
    [state, title, text] = ["locked", "Locked", baseName(report.path)];
  } else {
    const unseen = report.unchecked
      ? ` ${plural(report.unchecked, "process needs", "processes need")} administrator rights to check.`
      : "";
    [state, title, text] = ["free", "Free", `Nothing found using ${baseName(report.path)}.${unseen}`];
  }
  lock.setState(state);
  lock.setCount(holding);
  setLetters(headline, title);
  if (detail.textContent !== text) {
    detail.textContent = text;
    void play(detail, [{ transform: "translateY(10px)", opacity: 0 }, { transform: "none", opacity: 1 }], {
      duration: 520,
      delay: 120,
      easing: SNAP,
      fill: "backwards",
    });
  }
}

function askAll(holders: Holder[] | null) {
  confirmAll = holders;
  expanded = null;
  render();
}

function expand(key: string, focusKill: boolean) {
  expanded = key;
  confirmAll = null;
  render();
  const el = rows.get(key)?.el;
  if (focusKill) el?.querySelector<HTMLElement>('[data-act="confirm"]')?.focus();
  el?.scrollIntoView({ block: "nearest" });
}

function collapse(key: string) {
  expanded = null;
  render();
  rows.get(key)?.el.querySelector<HTMLElement>('[data-act="toggle"]')?.focus();
}

let toastTimer = 0;
function showToast(message: string, isError = false) {
  toast.textContent = message;
  toast.className = isError ? "show error" : "show";
  void play(toast, [{ transform: "translateY(80px) rotate(-3deg)" }, { transform: "none" }], {
    duration: 620,
    easing: SNAP,
  });
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (toast.className = ""), isError ? 7000 : 3000);
}

async function killAll(holders: Holder[]) {
  if (killing) return;
  const path = target;
  killing = true;
  render();
  const errors: string[] = [];
  for (const p of holders) {
    try {
      await invoke("kill", { pid: p.pid, startedAt: p.startedAt });
    } catch (err) {
      errors.push(`${displayName(p.name)}: ${errorText(err)}`);
    }
  }
  killing = false;
  expanded = null;
  confirmAll = null;
  await refresh();
  // The user can drop another path while this runs. The result below is about the old one.
  if (target !== path) return;
  const left = report?.holders.length ?? 0;
  if (errors.length) showToast(errors[0] + (errors.length > 1 ? ` (and ${errors.length - 1} more)` : ""), true);
  else if (scanError) showToast(scanError, true);
  else if (left) showToast(`Stopped. ${plural(left, "process is", "processes are")} still using it.`);
}

let latestScan = 0;
async function refresh() {
  if (!target) return;
  // A slow scan that started before a kill or a new path must not replace newer results.
  const scan = ++latestScan;
  try {
    const result = await invoke<Report>("scan", { path: target });
    if (scan !== latestScan) return;
    report = result;
    scanError = null;
  } catch (err) {
    if (scan !== latestScan) return;
    report = null;
    scanError = errorText(err);
  }
  render();
}

async function poll() {
  const started = performance.now();
  if (!document.hidden && !killing) await refresh();
  // Large folders take longer to read, so check them less often.
  window.setTimeout(poll, Math.max(REFRESH_MS, (performance.now() - started) * 5));
}

function setTarget(path: string) {
  target = path.trim().replace(/^"+|"+$/g, "");
  if (input.value !== target) input.value = target;
  // Show the end of a long path: the name is there.
  input.setSelectionRange(target.length, target.length);
  input.scrollLeft = input.scrollWidth;
  latestScan++;
  report = null;
  scanError = null;
  expanded = null;
  confirmAll = null;
  render();
  void refresh();
}

async function pick(directory: boolean) {
  try {
    const path = await open({ directory, multiple: false });
    if (path) setTarget(path);
  } catch (err) {
    showToast(errorText(err), true);
  }
}

$("form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  setTarget(input.value);
});
// The pasted text is only in the field after this event.
input.addEventListener("paste", () => setTimeout(() => setTarget(input.value)));
$("pick-file").addEventListener("click", () => void pick(false));
$("pick-folder").addEventListener("click", () => void pick(true));

document.addEventListener("keydown", (ev) => {
  if (ev.key === "/" && document.activeElement !== input) {
    ev.preventDefault();
    input.focus();
    input.select();
  } else if (ev.key === "Escape") {
    if (confirmAll || expanded) {
      askAll(null);
      input.focus();
    } else if (target || input.value) {
      setTarget("");
    }
  }
});
document.addEventListener("visibilitychange", () => {
  if (!document.hidden && !killing) void refresh();
});

void getCurrentWebview().onDragDropEvent(({ payload }) => {
  const over = payload.type === "enter" || payload.type === "over";
  if (over && !document.body.classList.contains("dropping")) lock.turn(12, 900);
  document.body.classList.toggle("dropping", over);
  if (payload.type !== "drop" || !payload.paths.length) return;
  setTarget(payload.paths[0]);
  if (payload.paths.length > 1) showToast("Checking the first item only");
});

inkButtons();
slab(document.querySelector<HTMLElement>(".window-controls")!, "button");
slab(document.querySelector<HTMLElement>(".picks")!, "button");
slab(document.querySelector<HTMLElement>(".rows")!, "li:not(.leaving)");
// Nothing keeps moving behind other windows.
addEventListener("blur", () => document.body.classList.add("resting"));
addEventListener("focus", () => document.body.classList.remove("resting"));

const appWindow = getCurrentWindow();
async function syncMaximized() {
  const maximized = await appWindow.isMaximized();
  document.body.classList.toggle("maximized", maximized);
  $("win-max").setAttribute("aria-label", maximized ? "Restore" : "Maximize");
}
void appWindow.onResized(() => void syncMaximized());
$("win-min").addEventListener("click", () => void appWindow.minimize());
$("win-max").addEventListener("click", () => void appWindow.toggleMaximize());
$("win-close").addEventListener("click", () => void appWindow.close());

async function start() {
  render();
  const path = await invoke<string | null>("initial_path");
  if (path) setTarget(path);
  await document.fonts.ready;
  await appWindow.show();
  document.body.classList.add("ready");
  input.focus();
  window.setTimeout(poll, REFRESH_MS);
}
void start();
