import { drawGraph } from "/graph.js";

const EXTENSION_HELP = "https://github.com/SpreadSheets600/MindCache#browser-extension";
const KINDS = { "": "Everything", page: "Pages", document: "Documents", image: "Images", video: "Videos" };
const ICONS = { page: "globe", document: "file-text", image: "image", video: "film" };
const PAGE_SIZE = 60;
const FIRST_TILES = 8;

const find = (id) => document.getElementById(id);
const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
const numbers = new Intl.NumberFormat();

function make(tag, properties = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(properties)) {
    if (name in element) element[name] = value;
    else element.setAttribute(name, value);
  }
  element.append(...children.filter((child) => child !== null && child !== undefined));
  return element;
}

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

const button = (label, onclick, primary = false) =>
  make("button", { type: "button", className: primary ? "button primary" : "button", onclick }, label);
const tool = (name, label, onclick) =>
  make("button", { type: "button", className: "tool", title: label, "aria-label": label, onclick }, icon(name));

async function request(path, method = "GET", body) {
  const headers = { "X-MindCache": "1" };
  if (body) headers["Content-Type"] = "application/json";
  const response = await fetch(`/api/${path}`, { method, headers, body: body && JSON.stringify(body) }).catch(() => {
    throw new Error("MindCache is not running. Start it and try again.");
  });
  const json = response.headers.get("Content-Type")?.includes("json");
  const answer = json ? await response.json() : null;
  if (!response.ok) throw new Error(answer?.error ?? `The request failed (${response.status})`);
  return answer;
}

let toastTimer;
function say(message) {
  const toast = find("toast");
  toast.textContent = message.charAt(0).toUpperCase() + message.slice(1);
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (toast.hidden = true), 5000);
}
const attempt = (task) => async (...values) => {
  try {
    return await task(...values);
  } catch (error) {
    say(error.message);
  }
};

const count = (total, noun) => `${numbers.format(total)} ${noun}${total === 1 ? "" : "s"}`;
const megabytes = (bytes) => `${numbers.format(Math.round(bytes / 1e6))} MB`;
function clock(seconds) {
  const whole = Math.floor(seconds);
  const parts = [Math.floor(whole / 60) % 60, whole % 60];
  if (whole >= 3600) parts.unshift(Math.floor(whole / 3600));
  return parts.map((part, index) => (index ? String(part).padStart(2, "0") : part)).join(":");
}

function place(item) {
  if (item.kind === "page") {
    const url = new URL(item.location);
    return url.hostname.replace(/^www\./, "") + (url.pathname === "/" ? "" : decodeURI(url.pathname));
  }
  return shortened(item.location.split(/[\\/]/).slice(0, -1));
}

const shortened = (parts) => (parts.length > 3 ? ["…", ...parts.slice(-2)] : parts).join("/");

function pageAddress(item, seconds) {
  if (seconds === null || seconds === undefined || !item.location.includes("youtube.com/watch")) return item.location;
  const url = new URL(item.location);
  url.searchParams.set("t", `${Math.floor(seconds)}s`);
  return url.href;
}

function marked(text, query) {
  const words = query.toLowerCase().match(/[\p{L}\p{N}]{3,}/gu) ?? [];
  if (!words.length) return [text];
  const pattern = new RegExp(`(?<![\\p{L}\\p{N}])((?:${words.join("|")})[\\p{L}\\p{N}]*)`, "giu");
  return text.split(pattern).map((part, index) => (index % 2 ? make("mark", {}, part) : part));
}

const openFile = attempt((item) => request(`items/${item.id}/open`, "POST", { folder: false }));
const showInFolder = attempt((item) => request(`items/${item.id}/open`, "POST", { folder: true }));

function tile(item) {
  const passage = item.passages[0];
  const seconds = passage?.seconds;
  const frame = make("span", { className: "frame" });
  if (passage?.preview) frame.append(make("img", { src: `/api/previews/${passage.id}`, alt: "", loading: "lazy" }));
  else frame.append(icon(ICONS[item.kind]));
  if (item.kind === "video") frame.append(make("span", { className: "time" }, seconds ? clock(seconds) : icon("play")));
  const title = make("span", { className: "cut", title: item.location }, item.title);
  const open = attempt(() => view(item.id, seconds ?? 0));
  return make("li", {}, make("button", { type: "button", className: "tile", "data-result": "", onclick: open }, frame, title));
}

function row(item, query) {
  const page = item.kind === "page";
  const passage = item.passages.find((candidate) => candidate.text);
  const inside = [
    icon(ICONS[item.kind]),
    make("span", { className: "title cut" }, item.title || place(item)),
    make("span", { className: "note cut", title: item.location }, `${dates.format(item.changed_at)} · ${place(item)}`),
    item.error ? make("span", { className: "note wrong" }, item.error) : null,
    passage ? make("span", { className: "snippet" }, ...marked(passage.text, query)) : null,
  ];
  const main = page
    ? make("a", { className: "open", "data-result": "", href: pageAddress(item, passage?.seconds), target: "_blank", rel: "noreferrer" }, ...inside)
    : make("button", { type: "button", className: "open", "data-result": "", onclick: () => openFile(item) }, ...inside);
  const line = make("li", { className: "row" }, main);
  const forget = attempt(async () => {
    if (!confirm(`Remove “${item.title || place(item)}” from MindCache?`)) return;
    await request(`items/${item.id}`, "DELETE");
    line.remove();
  });
  line.append(page ? tool("trash-2", "Remove from MindCache", forget) : tool("folder-open", "Show in folder", () => showInFolder(item)));
  return line;
}

const visual = (item) => item.kind === "image" || item.kind === "video";

function lists(items, query, limit) {
  const pictures = items.filter(visual);
  const others = items.filter((item) => !visual(item));
  const shown = limit ? pictures.slice(0, limit) : pictures;
  const blocks = [];
  if (shown.length) blocks.push(make("ul", { className: "tiles" }, ...shown.map(tile)));
  if (others.length) blocks.push(make("ul", { className: "rows" }, ...others.map((item) => row(item, query))));
  return items.length && !visual(items[0]) ? blocks.reverse() : blocks;
}

const search = { query: "", kind: "", turn: 0, timer: 0, offset: 0 };

const fromList = (item) => ({ ...item, passages: item.preview ? [{ id: item.preview, preview: true, seconds: 0, text: "" }] : [] });

async function showRecent(append) {
  const turn = append ? search.turn : ++search.turn;
  const { kind } = search;
  const offset = append ? search.offset : 0;
  const items = (await request(`items?${new URLSearchParams({ kind, offset })}`)).map(fromList);
  if (turn !== search.turn) return;
  search.offset = offset + items.length;
  const blocks = lists(items, "");
  if (append) find("results").append(...blocks);
  else find("results").replaceChildren(...blocks);
  find("more").hidden = items.length < PAGE_SIZE;
  if (!append) find("search-note").textContent = items.length ? "Recent" : kind && status.folders ? `No ${KINDS[kind].toLowerCase()} yet.` : "";
}

function showHits({ hits, error }, finished) {
  const limit = search.kind || hits.every(visual) ? 0 : FIRST_TILES;
  find("results").replaceChildren(...lists(hits, search.query, limit));
  find("more").hidden = true;
  const note = find("search-note");
  if (error) note.textContent = `Matching words only: ${error}`;
  else if (!finished) note.textContent = "Searching by meaning…";
  else if (!hits.length) note.textContent = "Nothing matches. Try other words, or fewer.";
  else note.textContent = count(hits.length, "result");
}

async function runSearch(delay = 0) {
  const turn = ++search.turn;
  clearTimeout(search.timer);
  const { query, kind } = search;
  if (!query) return showRecent(false);
  const ask = (mode) => request(`search?${new URLSearchParams({ q: query, kind, mode })}`);
  const byMeaning = status.model?.ready ?? true;
  const quick = await ask("fast");
  if (turn !== search.turn) return;
  showHits(quick, !byMeaning);
  if (!byMeaning) return;
  search.timer = setTimeout(
    attempt(async () => {
      const full = await ask("full");
      if (turn === search.turn) showHits(full, true);
    }),
    delay,
  );
}
const startSearch = attempt(runSearch);

function rememberSearch() {
  const values = new URLSearchParams();
  if (search.query) values.set("q", search.query);
  if (search.kind) values.set("kind", search.kind);
  history.replaceState(null, "", `#/search${values.size ? `?${values}` : ""}`);
}

function showKinds() {
  find("kinds").replaceChildren(
    ...Object.entries(KINDS).map(([kind, label]) => {
      const choose = () => {
        search.kind = kind;
        rememberSearch();
        showKinds();
        startSearch();
      };
      return make("button", { type: "button", "aria-pressed": String(kind === search.kind), onclick: choose }, label);
    }),
  );
}

find("query").addEventListener("input", (event) => {
  search.query = event.target.value.trim();
  rememberSearch();
  startSearch(300);
});
find("search-form").addEventListener("submit", (event) => {
  event.preventDefault();
  startSearch();
});
find("more").addEventListener("click", attempt(() => showRecent(true)));
document.addEventListener("keydown", (event) => {
  const typing = event.target.matches("input, textarea");
  if (event.key === "/" && !typing && !document.querySelector("dialog[open]")) {
    event.preventDefault();
    location.hash = "#/search";
    find("query").focus();
  }
  if ((event.key !== "ArrowDown" && event.key !== "ArrowUp") || !event.target.closest("#view-search")) return;
  const stops = [find("query"), ...document.querySelectorAll("[data-result]")];
  const now = stops.indexOf(event.target);
  if (now < 0) return;
  event.preventDefault();
  stops[now + (event.key === "ArrowDown" ? 1 : -1)]?.focus();
});

async function view(id, seconds) {
  const item = await request(`items/${id}`);
  const dialog = find("viewer");
  const stage = make("div", { className: "stage" });
  const frames = item.passages.filter((passage) => passage.preview);
  const still = (moment) => {
    const nearest = frames.findLast((frame) => (frame.seconds ?? 0) <= moment) ?? frames[0];
    const note = make("p", { className: "note" }, "This format does not play here. Open it to see the original.");
    stage.replaceChildren(...(nearest ? [make("img", { src: `/api/previews/${nearest.id}`, alt: item.title })] : []), note);
  };
  const source = `/api/items/${id}/file`;
  let player;
  if (item.kind === "video") {
    player = make("video", { src: source, controls: true, preload: "metadata", onerror: () => still(seconds) });
    player.addEventListener("loadedmetadata", () => {
      if (player.videoWidth) player.currentTime = seconds;
      else still(seconds);
    });
    stage.append(player);
  } else {
    stage.append(make("img", { src: source, alt: item.title, onerror: () => still(0) }));
  }
  const jump = (moment) => {
    if (player?.isConnected) player.currentTime = moment;
    else still(moment);
  };
  const moments = frames.map((frame) =>
    make(
      "button",
      { type: "button", "aria-label": `Go to ${clock(frame.seconds ?? 0)}`, onclick: () => jump(frame.seconds ?? 0) },
      make("img", { src: `/api/previews/${frame.id}`, alt: "", loading: "lazy" }),
      make("span", { className: "time" }, clock(frame.seconds ?? 0)),
    ),
  );
  dialog.replaceChildren(
    make(
      "div",
      { className: "dialog-bar" },
      make("h2", { id: "viewer-title", className: "cut", title: item.location }, item.title),
      tool("folder-open", "Show in folder", () => showInFolder(item)),
      tool("external-link", "Open", () => openFile(item)),
      tool("x", "Close", () => dialog.close()),
    ),
    stage,
    ...(item.kind === "video" && moments.length > 1 ? [make("div", { className: "moments" }, ...moments)] : []),
  );
  if (!dialog.open) dialog.showModal();
  moments[frames.findLastIndex((frame) => (frame.seconds ?? 0) <= seconds)]?.scrollIntoView({ block: "nearest", inline: "center" });
}
find("viewer").addEventListener("close", () => find("viewer").replaceChildren());
for (const dialog of document.querySelectorAll("dialog")) {
  dialog.addEventListener("click", (event) => event.target === dialog && dialog.close());
}

async function browse(path) {
  const dialog = find("browser");
  const listing = await request(`browse${path ? `?${new URLSearchParams({ path })}` : ""}`);
  const choose = attempt(async () => {
    await request("folders", "POST", { path: listing.path });
    dialog.close();
    say("Folder added. MindCache is reading it now.");
    await Promise.all([refresh(), current === "folders" && showFolders()]);
  });
  const enter = attempt(browse);
  const entries = listing.folders.map((folder) =>
    make("li", {}, make("button", { type: "button", className: "open", onclick: () => enter(folder.path) }, icon("folder"), make("span", { className: "cut" }, folder.name))),
  );
  const add = button("Add this folder", choose, true);
  add.disabled = !listing.path;
  dialog.replaceChildren(
    make(
      "div",
      { className: "dialog-bar" },
      ...(listing.path ? [tool("chevron-left", "Back", () => enter(listing.parent))] : []),
      make("h2", { id: "browser-title", className: "cut", title: listing.path ?? "" }, listing.path ?? "Choose a folder"),
      tool("x", "Close", () => dialog.close()),
    ),
    make("ul", { className: "rows" }, ...(entries.length ? entries : [make("li", { className: "open note" }, "No folders inside this one.")])),
    make("div", { className: "actions" }, add),
  );
  if (!dialog.open) dialog.showModal();
}
const chooseFolder = attempt(() => browse());

async function showFolders() {
  const [folders, failed] = await Promise.all([request("folders"), request("items?state=failed")]);
  const rows = folders.map((folder) => {
    const remove = attempt(async () => {
      if (!confirm(`Stop searching ${folder.path}? Your files stay where they are.`)) return;
      await request(`folders/${folder.id}`, "DELETE");
      await Promise.all([showFolders(), refresh()]);
    });
    const state = folder.unread ? `${count(folder.items, "file")}, ${numbers.format(folder.unread)} still to read` : count(folder.items, "file");
    return make(
      "li",
      { className: "row" },
      make("div", { className: "open" }, icon("folder"), make("span", { className: "title cut" }, folder.path.split(/[\\/]/).findLast(Boolean) ?? folder.path), make("span", { className: "note cut", title: folder.path }, `${folder.available ? state : "Not connected"} · ${folder.path}`)),
      tool("trash-2", `Remove ${folder.path}`, remove),
    );
  });
  find("folders").replaceChildren(
    rows.length ? make("ul", { className: "rows" }, ...rows) : make("p", { className: "empty note" }, "Add the folders you want to search. MindCache reads them and never changes your files."),
  );
  find("failed").replaceChildren(
    ...(failed.length ? [make("div", { className: "group" }, make("h2", {}, "Could not be read"), make("ul", { className: "rows" }, ...failed.map((item) => row(fromList(item), ""))))] : []),
  );
}
find("add-folder").addEventListener("click", chooseFolder);
find("rescan").addEventListener(
  "click",
  attempt(async () => {
    await request("rescan", "POST");
    say("Checking your folders for changes.");
    await refresh();
  }),
);

let stopGraph = () => {};
async function showGraph() {
  const graph = await request("graph");
  const go = (name) => (location.hash = `#/search?${new URLSearchParams({ q: name })}`);
  const open = (item) => {
    if (visual(item)) attempt(view)(item.id, 0);
    else if (item.kind === "page") window.open(item.location, "_blank", "noreferrer");
    else openFile(item);
  };
  stopGraph();
  find("graph").parentElement.hidden = !graph.items.length;
  find("graph-label").textContent = graph.items.length ? "Drag to move, scroll to zoom, select a point to open it" : "The graph fills in as you save pages and add folders.";
  stopGraph = drawGraph(find("graph"), graph, find("graph-label"), { open, go });
  find("topics").replaceChildren(...graph.topics.map((topic) => make("button", { type: "button", onclick: () => go(topic.name) }, topic.name)));
}

const startDownload = attempt(async () => {
  await request("model/download", "POST");
  setTimeout(refresh, 300);
});

function modelState() {
  const { model } = status;
  if (model.ready) return model.loaded ? "Ready, in memory now" : "Ready, loads when you search";
  if (model.downloading) return `Downloading ${megabytes(model.received)} of ${megabytes(model.size)}`;
  if (model.error) return `The download stopped: ${model.error}`;
  return `One download of ${megabytes(model.size)}. It then works offline.`;
}

function option(title, note, control) {
  const label = make("div", {}, make("span", { className: "title" }, title), note ? make("span", { className: "note" }, note) : null);
  return make("div", { className: "option" }, label, control);
}

function modelOption() {
  const { model } = status;
  const line = option("Search by meaning", modelState(), model.ready || model.downloading ? null : button(model.error ? "Try again" : "Download", startDownload, true));
  if (!model.downloading) return [line];
  return [line, make("progress", { max: model.size, value: model.received, "aria-label": "Download progress" })];
}

function showSetup() {
  const steps = [];
  if (!status.model.ready) steps.push(...modelOption());
  if (!status.folders) steps.push(option("Your files", "Choose the folders with your documents, pictures and videos.", button("Choose a folder", chooseFolder, status.model.ready)));
  if (!status.extension && !status.counts.page) steps.push(option("Your browser", "Add the MindCache extension to save pages you want to find again.", make("a", { className: "button", href: EXTENSION_HELP, target: "_blank", rel: "noreferrer" }, "See how")));
  const needed = !status.model.ready || !status.folders;
  find("setup").replaceChildren(...(needed ? [make("div", { className: "panel" }, ...steps)] : []));
}

const toggle = (label, checked, onchange) => make("input", { type: "checkbox", className: "switch", role: "switch", "aria-label": label, checked, onchange: (event) => onchange(event.target.checked) });

async function showSettings() {
  const settings = await request("settings");
  const save = attempt(async (change) => {
    Object.assign(settings, change);
    await request("settings", "PUT", settings);
    await refresh();
  });
  const delay = make("input", { type: "number", className: "entry", min: 0, max: 600, value: settings.delaySeconds, "aria-label": "Seconds before a page is saved", onchange: (event) => save({ delaySeconds: event.target.valueAsNumber || 0 }) });
  const excluded = make("textarea", { className: "entry", id: "excluded", spellcheck: false, value: settings.excluded.join("\n"), onchange: (event) => save({ excluded: event.target.value.split("\n") }) });
  const group = (title, ...options) => make("div", { className: "group" }, make("h2", {}, title), make("div", { className: "panel" }, ...options));
  const quit = attempt(async () => {
    await request("quit", "POST");
    say("MindCache has stopped. You can close this tab.");
  });
  find("settings").replaceChildren(
    group("Reading", make("div", { id: "model-option", className: "group" }), option("Pause reading", "Search keeps working. New files wait until you turn this off.", toggle("Pause reading", settings.paused, (paused) => save({ paused })))),
    group(
      "Browser",
      option("Save pages automatically", "Off means only the pages you choose to save.", toggle("Save pages automatically", settings.automatic, (automatic) => save({ automatic }))),
      option("Seconds before a page is saved", "Pages you leave sooner are skipped.", delay),
      make("div", { className: "option tall" }, make("label", { htmlFor: "excluded" }, make("span", {}, "Never save these sites"), make("span", { className: "note" }, "One per line, such as bank.com or google.com/search.")), excluded),
    ),
    group(
      "App",
      option("Start when I sign in", "Runs quietly and keeps your folders up to date.", toggle("Start when I sign in", settings.startAtSignIn, (startAtSignIn) => save({ startAtSignIn }))),
      option("Stop MindCache", `Version ${status.version}. Everything stays on this computer.`, button("Quit", quit)),
    ),
  );
  showModel();
}

function showModel() {
  const video = option("Search inside videos", "Needs ffmpeg. On Windows: winget install ffmpeg. On Linux: install the ffmpeg package.", null);
  find("model-option")?.replaceChildren(...modelOption(), ...(status.ffmpeg ? [] : [video]));
}

function progress() {
  if (status.error) return status.error;
  if (status.model.downloading) return `Downloading ${Math.floor((100 * status.model.received) / status.model.size)}%`;
  if (status.paused) return "Paused";
  const left = status.unread + (status.model.ready ? status.waiting : 0);
  return left ? `Reading, ${numbers.format(left)} left` : "";
}

let status = {};
let statusTimer;
async function refresh() {
  clearTimeout(statusTimer);
  const before = status;
  try {
    status = await request("status");
    const text = progress();
    if (find("progress").textContent !== text) find("progress").textContent = text;
    find("progress").title = status.current ?? "";
    const setup = JSON.stringify([status.model, status.folders, status.extension]);
    if (setup !== refresh.setup) {
      refresh.setup = setup;
      showSetup();
      showModel();
    }
    const finished = before.unread !== undefined && (before.unread !== status.unread || before.folders !== status.folders);
    if (finished && current === "folders") await showFolders();
    if (finished && current === "search" && !search.query && search.offset <= PAGE_SIZE) await showRecent(false);
  } catch (error) {
    find("progress").textContent = "Not running";
  }
  const busy = status.unread || status.waiting || status.model?.downloading;
  statusTimer = setTimeout(refresh, document.hidden ? 30000 : busy ? 2000 : 10000);
}
document.addEventListener("visibilitychange", () => document.hidden || refresh());

const VIEWS = { search: null, folders: showFolders, graph: showGraph, settings: showSettings };
let current = "";

const route = attempt(async () => {
  const [name, values] = location.hash.replace(/^#\//, "").split("?");
  const next = name in VIEWS ? name : "search";
  const arrived = next !== current;
  current = next;
  for (const view of Object.keys(VIEWS)) find(`view-${view}`).hidden = view !== current;
  for (const link of document.querySelectorAll(".tabs a")) {
    if (link.hash === `#/${current}`) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  document.title = current === "search" ? "MindCache" : `${find(`view-${current}`).querySelector("h1").textContent} · MindCache`;
  if (current !== "graph") stopGraph();
  if (current !== "search") return VIEWS[current]();
  const asked = new URLSearchParams(values);
  search.query = asked.get("q")?.trim() ?? "";
  search.kind = asked.get("kind") in KINDS ? asked.get("kind") : "";
  find("query").value = search.query;
  showKinds();
  if (arrived && matchMedia("(pointer: fine)").matches) find("query").focus();
  if (asked.has("view")) await view(Number(asked.get("view")), Number(asked.get("at")));
  await runSearch();
});
window.addEventListener("hashchange", route);

await refresh();
await route();
