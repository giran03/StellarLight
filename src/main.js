import { createEditor } from "./editor.js";

const { invoke } = window.__TAURI__.core;
const appWindow = window.__TAURI__.window.getCurrentWindow();
const $ = (id) => document.getElementById(id);
const systemLight = matchMedia("(prefers-color-scheme: light)");

let settings;
let monitors = [];
let zones = [];
let editor;
let defaults;

// Undo and redo cover the Areas & layout page only.
const LAYOUT_KEYS = ["areas", "path", "leds", "offset", "reverse", "off_monitors"];
const history = { undo: [], redo: [], mergeKey: null, mergeUntil: 0 };
const layoutOf = (s) => Object.fromEntries(LAYOUT_KEYS.map((key) => [key, structuredClone(s[key])]));

const METHOD_HELP = {
  average: "Every pixel counts the same",
  vivid: "Colourful pixels count for more than grey ones",
  dominant: "The most common colour in the area wins",
};

// Button groups; each one's id is the setting it changes.
const GROUPS = ["method", "reverse", "theme", "window_controls"];

const fail = (error) => { $("message").textContent = String(error); };

function applyLook() {
  const light = settings.theme === "light" || (settings.theme === "system" && systemLight.matches);
  document.documentElement.dataset.theme = light ? "light" : "dark";
  document.documentElement.dataset.controls = settings.window_controls;
}

// Sliders show percentages for the two 0..1 settings.
const scale = { brightness: 100, smoothing: 100, saturation: 100, fps: 1, depth: 1 };
const suffix = { brightness: "%", smoothing: "%", saturation: "%", fps: "", depth: "" };

const pathText = (path) => path.map((p) => [p.x, p.y, p.led].filter((v) => v != null).join(", ")).join("\n");

function parsePath(text) {
  return text.split("\n").map((l) => l.trim()).filter(Boolean).map((line) => {
    const parts = line.split(",").map((v) => Number(v.trim()));
    if (parts.length < 2 || parts.length > 3 || !parts.every(Number.isFinite) || (parts.length === 3 && !(Number.isInteger(parts[2]) && parts[2] > 0))) {
      throw new Error(`Not a point: ${line}`);
    }
    return { x: parts[0], y: parts[1], led: parts[2] ?? null };
  });
}

function fill() {
  for (const [id, factor] of Object.entries(scale)) {
    $(id).value = Math.round(settings[id] * factor);
    $(id).nextElementSibling.textContent = $(id).value + suffix[id];
  }
  for (const id of ["leds", "offset"]) $(id).value = settings[id];
  for (const id of ["host", "setupHost"]) if ($(id) !== document.activeElement && settings.host) $(id).value = settings.host;
  $("setupStart").max = settings.leds - 1;
  $("setupStart").value = settings.offset % settings.leds;
  $("dashboard").disabled = !settings.host;
  $("enabled").checked = settings.enabled;
  $("path").value = pathText(settings.path);
  for (const group of GROUPS) {
    for (const b of $(group).children) b.setAttribute("aria-pressed", b.dataset.value === String(settings[group]));
  }
  $("methodHelp").textContent = METHOD_HELP[settings.method];
  fillMonitors();
  applyLook();
}

const isOff = (m) => settings.off_monitors.some(([x, y]) => x === m.x && y === m.y);

function icon(name) {
  const span = document.createElement("span");
  span.className = "icon";
  span.textContent = name;
  return span;
}

// One toggle button per monitor; pressed means it is captured.
function fillMonitors() {
  $("monitorList").replaceChildren(...monitors.map((m) => {
    const on = !isOff(m);
    const button = document.createElement("button");
    button.append(icon(on ? "monitor" : "desktop_access_disabled"), m.name);
    button.title = `${m.width} × ${m.height} at ${m.x}, ${m.y}. Click to ${on ? "stop" : "start"} capturing it.`;
    button.setAttribute("aria-pressed", on);
    button.onclick = () => {
      const others = settings.off_monitors.filter(([x, y]) => x !== m.x || y !== m.y);
      save({ off_monitors: on ? [...others, [m.x, m.y]] : others });
    };
    return button;
  }));
}

// The list of areas and the numbers of the selected one.
function fillAreas() {
  const areas = editor.areas();
  const selected = editor.selected();
  const list = $("areaList");
  const key = areas.map((a) => `${a.segment}:${a.label}:${a.count}:${a.placed}:${a.segment === selected}`).join("|");
  if (list.dataset.key !== key) {
    list.dataset.key = key;
    list.replaceChildren(...areas.map((a) => {
      const chip = document.createElement("button");
      chip.textContent = `${a.label} · ${a.count} LED${a.count === 1 ? "" : "s"}${a.placed ? " · custom" : ""}`;
      chip.setAttribute("aria-pressed", a.segment === selected);
      chip.onclick = () => editor.select(a.segment);
      return chip;
    }));
  }
  const area = areas.find((a) => a.segment === selected);
  $("areaPanel").hidden = !area;
  for (const id of ["areaFill", "areaReset", "areaFlash"]) $(id).disabled = !area;
  if (!area) return;
  for (const key of ["x", "y", "width", "height"]) {
    const input = $(`area${key[0].toUpperCase()}${key.slice(1)}`);
    if (input !== document.activeElement) input.value = Math.round(area[key]);
  }
  $("areaReset").disabled = !area.placed;
}

const withoutArea = (segment) => settings.areas.filter((a) => a.segment !== segment);
const setArea = (segment, rect, merge) => save({ areas: [...withoutArea(segment), { segment, ...rect }] }, { merge });

function wireAreas() {
  const selectedArea = () => editor.areas().find((a) => a.segment === editor.selected());
  for (const key of ["x", "y", "width", "height"]) {
    const input = $(`area${key[0].toUpperCase()}${key.slice(1)}`);
    input.onchange = () => {
      const a = selectedArea();
      if (!a) return;
      input.blur();
      setArea(a.segment, { x: a.x, y: a.y, width: a.width, height: a.height, [key]: Number(input.value) });
    };
  }
  $("areaFill").onclick = () => {
    const a = selectedArea();
    if (!a) return;
    // The monitor this area overlaps most.
    const overlap = (m) => Math.max(0, Math.min(a.x + a.width, m.x + m.width) - Math.max(a.x, m.x)) * Math.max(0, Math.min(a.y + a.height, m.y + m.height) - Math.max(a.y, m.y));
    const m = monitors.reduce((best, next) => (overlap(next) > overlap(best) ? next : best));
    setArea(a.segment, { x: m.x, y: m.y, width: m.width, height: m.height });
  };
  $("areaReset").onclick = () => save({ areas: withoutArea(editor.selected()) });
  $("areaFlash").onclick = () => invoke("highlight", { segment: editor.selected() }).catch(fail);
}

// Saves run one after another, so a quick second change cannot overwrite the first.
let queue = Promise.resolve();
const inOrder = (job) => (queue = queue.then(job).catch(fail));

async function apply(change) {
  let saved = false;
  try {
    const next = { ...(await invoke("get_settings")), ...change };
    await invoke("save_settings", { settings: next });
    settings = next;
    saved = true;
    $("message").textContent = "";
  } catch (error) {
    fail(error);
  }
  fill();
  zones = await invoke("get_zones").catch(() => zones);
  editor.update({ settings, zones });
  fillAreas();
  fillHistory();
  return saved;
}

// Saves one change; on rejection the form goes back to what is really in use.
// Changes with the same `merge` key in quick succession undo as one step.
function save(change, { merge } = {}) {
  return inOrder(async () => {
    const before = layoutOf(settings);
    if (!(await apply(change)) || JSON.stringify(before) === JSON.stringify(layoutOf(settings))) return;
    if (!merge || merge !== history.mergeKey || Date.now() > history.mergeUntil) history.undo.push(before);
    if (history.undo.length > 100) history.undo.shift();
    history.redo = [];
    history.mergeKey = merge;
    history.mergeUntil = Date.now() + 800;
    fillHistory();
  });
}

// Takes the last state off one stack and puts the current one on the other.
function step(from, to) {
  return inOrder(async () => {
    const target = from.pop();
    if (!target) return;
    const current = layoutOf(settings);
    history.mergeKey = null;
    if (await apply(target)) to.push(current);
    else from.push(target);
    fillHistory();
  });
}
const undo = () => step(history.undo, history.redo);
const redo = () => step(history.redo, history.undo);

function fillHistory() {
  $("undo").disabled = !history.undo.length;
  $("redo").disabled = !history.redo.length;
}

// Accepts a pasted dashboard link as well as a bare address.
const cleanHost = (text) => text.trim().replace(/^https?:\/\//i, "").replace(/\/.*$/, "");

// Checks the address really is WLED, then takes its LED count.
async function connectWled(input, result, button) {
  const host = cleanHost(input.value);
  input.value = host;
  button.disabled = true;
  // Only first-time setup takes the LED count; later it may have been set by hand.
  const firstSetup = !$("setup").hidden;
  result.textContent = "Looking for WLED…";
  try {
    const wled = await invoke("probe_wled", { host });
    const leds = firstSetup ? Math.min(Math.max(wled.leds, 1), 490) : settings.leds;
    // Pins past the end of a shorter strip would be rejected.
    const path = settings.path.map((p) => (p.led >= leds ? { ...p, led: null } : p));
    await save({ host, leds, path });
    if (settings.host !== host) throw new Error($("message").textContent);
    const limit = wled.leds === leds ? "" : firstSetup ? ` Only the first ${leds} can be lit.` : ` StellarLight is set to ${leds}; change that under Strip setup.`;
    result.textContent = `Connected to ${wled.name || "WLED"} ${wled.version} with ${wled.leds} LEDs.${limit}`;
  } catch (error) {
    result.textContent = String(error);
  } finally {
    button.disabled = false;
  }
}

async function buildPath(sides) {
  try {
    const path = await invoke("auto_path", { sides });
    await save({ path, areas: [], offset: 0 });
  } catch (error) {
    fail(error);
  }
}

function wireSetup() {
  for (const [input, result, button] of [["setupHost", "setupResult", "setupConnect"], ["host", "hostResult", "hostConnect"]]) {
    const go = () => connectWled($(input), $(result), $(button));
    $(button).onclick = go;
    $(input).onkeydown = (e) => { if (e.key === "Enter") go(); };
  }
  // Saved even without Connect, so an address can be set while WLED is off.
  $("host").onchange = () => save({ host: cleanHost($("host").value) });
  for (const b of document.querySelectorAll("[data-sides]")) b.onclick = () => buildPath(b.dataset.sides);
  $("setupStart").onchange = () => save({ offset: Number($("setupStart").value) });
  $("setupReverse").onclick = () => save({ reverse: !settings.reverse });
  const test = () => invoke("set_test", { on: $("test").dataset.on !== "true" }).catch(fail);
  $("test").onclick = test;
  $("setupTest").onclick = test;
  $("setupDone").onclick = () => {
    $("setup").hidden = true;
    invoke("set_test", { on: false }).catch(fail);
  };
  // Shown until a controller is connected, and stays until Done.
  $("setup").hidden = Boolean(settings.host);
}

async function refresh() {
  try {
    const status = await invoke("get_status");
    // The tray menu can change these while the window is open.
    if (status.enabled !== settings.enabled) { settings = await invoke("get_settings"); fill(); }
    $("autostart").checked = status.autostart;
    $("test").lastElementChild.textContent = status.test ? "Stop test pattern" : "Start test pattern";
    $("test").firstElementChild.textContent = status.test ? "stop_circle" : "science";
    $("test").dataset.on = status.test;
    $("setupTest").setAttribute("aria-pressed", status.test);
    let text = `Lighting at ${Math.round(status.fps)} fps`, tone = "ok";
    if (!settings.host) [text, tone] = ["Connect your WLED to start", "warn"];
    else if (!status.enabled && !status.test) [text, tone] = ["Paused", ""];
    else if (status.error) [text, tone] = [status.error, "warn"];
    else if (status.reachable === false) [text, tone] = [`WLED not responding at ${settings.host}`, "warn"];
    $("statusText").textContent = text;
    $("dot").className = `dot ${tone}`;
    editor.update({ colors: status.colors });
  } catch (error) {
    fail(error);
  }
  setTimeout(refresh, document.hidden ? 1000 : 100);
}

async function start() {
  [settings, monitors, zones, defaults] = await Promise.all([invoke("get_settings"), invoke("get_monitors"), invoke("get_zones"), invoke("default_settings")]);
  editor = createEditor($("preview"), { onSelect: fillAreas, onChange: setArea });
  editor.update({ settings, monitors, zones });
  fill();
  fillAreas();
  fillHistory();
  wireAreas();
  wireSetup();
  for (const group of GROUPS) {
    for (const b of $(group).children) {
      // "true" and "false" are booleans; everything else is a name.
      b.onclick = () => save({ [group]: { true: true, false: false }[b.dataset.value] ?? b.dataset.value });
    }
  }
  $("undo").onclick = undo;
  $("redo").onclick = redo;
  addEventListener("keydown", (e) => {
    // Text boxes keep their own undo.
    if (!e.ctrlKey || $("layout").hidden || e.target.matches("input, textarea")) return;
    const key = e.key.toLowerCase();
    if (key !== "z" && key !== "y") return;
    e.preventDefault();
    if (key === "y" || e.shiftKey) redo();
    else undo();
  });
  systemLight.addEventListener("change", applyLook);

  $("min").onclick = () => appWindow.minimize();
  $("max").onclick = () => appWindow.toggleMaximize();
  $("close").onclick = () => appWindow.close();

  for (const tab of document.querySelectorAll("nav button")) {
    tab.onclick = () => {
      document.querySelectorAll("nav button").forEach((b) => b.classList.toggle("active", b === tab));
      document.querySelectorAll("section").forEach((s) => { s.hidden = s.id !== tab.dataset.tab; });
      const editing = tab.dataset.tab === "layout";
      document.body.classList.toggle("editing", editing);
      editor.update({ editing });
      fillAreas();
    };
  }
  for (const [id, factor] of Object.entries(scale)) {
    $(id).oninput = () => { $(id).nextElementSibling.textContent = $(id).value + suffix[id]; };
    $(id).onchange = () => save({ [id]: Number($(id).value) / factor });
    const row = $(id).closest(".row");
    row.title = "Double-click to reset to default";
    row.ondblclick = () => save({ [id]: defaults[id] });
  }
  for (const id of ["leds", "offset"]) $(id).onchange = () => save({ [id]: Math.max(0, Math.trunc(Number($(id).value))) });
  $("enabled").onchange = () => save({ enabled: $("enabled").checked });
  $("savePath").onclick = () => {
    try { save({ path: parsePath($("path").value), areas: [] }); } catch (error) { fail(error.message); }
  };
  $("autostart").onchange = () => invoke("set_autostart", { on: $("autostart").checked }).catch(fail);
  $("dashboard").onclick = () => invoke("open_dashboard").catch(fail);
  refresh();
}

addEventListener("contextmenu", (e) => { if (!e.target.closest("input, textarea")) e.preventDefault(); }, true);
start().catch(fail);
