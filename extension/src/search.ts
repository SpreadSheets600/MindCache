import { type Hit, SERVICE, read, request } from "./service";

const DELAY = 300;

const find = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const query = find<HTMLInputElement>("query");
const results = find("results");
const note = find("note");
const more = find<HTMLAnchorElement>("more");
const save = find<HTMLButtonElement>("save");
const framed = window.top !== window;

let turn = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

function clock(seconds: number): string {
  const whole = Math.floor(seconds);
  const parts = [Math.floor(whole / 60) % 60, whole % 60];
  if (whole >= 3600) parts.unshift(Math.floor(whole / 3600));
  return parts.map((part, index) => (index ? String(part).padStart(2, "0") : part)).join(":");
}

const attempt = (task: () => Promise<unknown>) => task().catch((error: Error) => (note.textContent = error.message));
const close = () => (framed ? chrome.runtime.sendMessage({ type: "close" }) : window.close());

async function open(hit: Hit): Promise<void> {
  const seconds = hit.passages[0]?.seconds ?? 0;
  if (hit.kind === "document") {
    await request(`items/${hit.id}/open`, "POST", { folder: false });
  } else if (hit.kind === "page") {
    const url = new URL(hit.location);
    if (seconds && url.hostname.endsWith("youtube.com")) url.searchParams.set("t", `${Math.floor(seconds)}s`);
    await chrome.tabs.create({ url: url.href });
  } else {
    const values = new URLSearchParams({ q: query.value.trim(), view: String(hit.id), at: String(seconds) });
    await chrome.tabs.create({ url: `${SERVICE}/#/search?${values}` });
  }
  await close();
}

async function loadPreview(image: HTMLImageElement, id: number): Promise<void> {
  const address = URL.createObjectURL(await (await request(`previews/${id}`)).blob());
  image.onload = () => URL.revokeObjectURL(address);
  image.src = address;
}

function show(hit: Hit): HTMLElement {
  const passage = hit.passages[0];
  const line = document.createElement("button");
  line.type = "button";
  line.className = passage?.preview ? "hit" : "hit plain";
  line.onclick = () => attempt(() => open(hit));
  if (passage?.preview) {
    const image = document.createElement("img");
    image.alt = "";
    loadPreview(image, passage.id).catch(() => undefined);
    line.append(image);
  }
  const words = document.createElement("span");
  const title = document.createElement("b");
  const detail = document.createElement("small");
  title.textContent = hit.title || hit.location;
  const place = hit.kind === "page" ? new URL(hit.location).hostname.replace(/^www\./, "") : hit.location;
  detail.textContent = hit.kind === "video" && passage?.seconds != null ? `At ${clock(passage.seconds)} · ${place}` : place;
  words.append(title, detail);
  line.append(words);
  return line;
}

async function search(mode: "fast" | "full", now: number): Promise<void> {
  const values = new URLSearchParams({ q: query.value.trim(), mode });
  const { hits, meaning } = await read<{ hits: Hit[]; meaning: boolean }>(`search?${values}`);
  if (now !== turn) return;
  results.replaceChildren(...hits.map(show));
  if (mode === "fast") note.textContent = "Searching…";
  else note.textContent = hits.length ? (meaning ? "" : "Matching words only") : "Nothing matches";
}

function start(): void {
  const now = ++turn;
  const words = query.value.trim();
  clearTimeout(timer);
  note.textContent = "";
  more.href = `${SERVICE}/#/search${words ? `?${new URLSearchParams({ q: words })}` : ""}`;
  if (!words) return results.replaceChildren();
  attempt(() => search("fast", now));
  timer = setTimeout(() => attempt(() => search("full", now)), DELAY);
}

save.onclick = async () => {
  save.disabled = true;
  note.textContent = "Saving…";
  const answer = (await chrome.runtime.sendMessage({ type: "save" })) as { error?: string };
  note.textContent = answer.error ?? "Saved";
  save.disabled = false;
};
query.oninput = start;
document.onkeydown = (event) => {
  if (event.key === "Escape" && framed) close();
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const stops = [query, ...results.querySelectorAll<HTMLElement>(".hit")];
  const current = stops.indexOf(document.activeElement as HTMLElement);
  event.preventDefault();
  stops[current + (event.key === "ArrowDown" ? 1 : -1)]?.focus();
};
query.onkeydown = (event) => {
  if (event.key === "Enter") results.querySelector<HTMLElement>(".hit")?.click();
};

const { frame } = framed ? await chrome.storage.session.get("frame") : {};
if (!framed || (frame && location.search === `?${frame}`)) {
  document.body.hidden = false;
  document.body.classList.toggle("framed", framed);
  start();
  query.focus();
}
