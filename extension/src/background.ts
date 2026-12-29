import { addressOfSelection, isWebPage, mayBeSavedAutomatically } from "./rules";
import { type Page, type Settings, read, request } from "./service";

const SETTINGS_AGE = 30_000;
let settings: { value: Settings; read: number } | undefined;

async function currentSettings(): Promise<Settings> {
  if (!settings || Date.now() - settings.read > SETTINGS_AGE) {
    settings = { value: await read<Settings>("settings"), read: Date.now() };
  }
  return settings.value;
}

async function showOutcome(tabId: number | undefined, error?: string): Promise<void> {
  const target = tabId === undefined ? {} : { tabId };
  await chrome.action.setBadgeBackgroundColor({ ...target, color: error ? "#b3372b" : "#2d6cb5" });
  await chrome.action.setBadgeText({ ...target, text: error ? "!" : "✓" });
  await chrome.action.setTitle({ ...target, title: error ?? "Saved to MindCache" });
  setTimeout(() => {
    chrome.action.setBadgeText({ ...target, text: "" }).catch(() => undefined);
  }, 2500);
}

async function save(page: Page, tabId?: number): Promise<void> {
  try {
    const answer = (await (await request("pages", "POST", page)).json()) as { saved: boolean };
    if (answer.saved) await showOutcome(tabId);
  } catch (error) {
    if (page.automatic) return;
    await showOutcome(tabId, (error as Error).message);
    throw error;
  }
}

async function readTab(tabId: number) {
  await chrome.scripting.executeScript({ target: { tabId }, files: ["extract.js"] });
  const [answer] = await chrome.scripting.executeScript({ target: { tabId }, func: () => globalThis.mindcacheRead() });
  return answer?.result;
}

async function saveTab(tab: chrome.tabs.Tab): Promise<void> {
  if (tab.id === undefined || !isWebPage(tab.url)) {
    await showOutcome(tab.id, "Only web pages can be saved");
    throw new Error("Only web pages can be saved");
  }
  const page = await readTab(tab.id).catch(() => undefined);
  await save(page ?? { url: tab.url, title: tab.title ?? "" }, tab.id);
}

async function saveAutomatically(tab: chrome.tabs.Tab, address: string): Promise<void> {
  if (tab.id === undefined || tab.incognito || tab.url !== address || !mayBeSavedAutomatically(address)) return;
  const page = await readTab(tab.id);
  if (page && !page.hasPassword && page.url === address) await save({ ...page, automatic: true }, tab.id);
}

function waitUntilRead(seconds: number): void {
  const page = globalThis as typeof globalThis & { mindcacheWaiting?: string };
  const address = location.href;
  if (page.mindcacheWaiting === address) return;
  page.mindcacheWaiting = address;
  let seen = 0;
  const timer = setInterval(() => {
    if (location.href !== address) return clearInterval(timer);
    if (document.visibilityState === "visible") seen += 1;
    if (seen < seconds) return;
    clearInterval(timer);
    chrome.runtime.sendMessage({ type: "read", address }).catch(() => undefined);
  }, 1000);
}

chrome.tabs.onUpdated.addListener(async (tabId, change, tab) => {
  if (change.status !== "complete" && !change.url) return;
  if (tab.incognito || !mayBeSavedAutomatically(tab.url)) return;
  const { automatic, paused, delaySeconds } = await currentSettings().catch(() => ({ automatic: false, paused: false, delaySeconds: 0 }));
  if (!automatic || paused) return;
  await chrome.scripting.executeScript({ target: { tabId }, func: waitUntilRead, args: [delaySeconds] }).catch(() => undefined);
});

function toggleFrame(source: string | null): void {
  const open = document.getElementById("mindcache-search");
  if (open || !source) return open?.remove();
  const frame = document.createElement("iframe");
  frame.id = "mindcache-search";
  frame.src = source;
  frame.allow = "";
  frame.style.cssText =
    "all:initial;position:fixed;z-index:2147483647;inset:12vh 0 auto;margin:0 auto;width:min(640px,calc(100vw - 32px));height:min(520px,76vh);border:0;border-radius:24px;box-shadow:0 24px 64px -16px rgb(10 14 20 / .5);color-scheme:normal";
  document.documentElement.append(frame);
  addEventListener("pointerdown", () => frame.remove(), { once: true });
}

async function toggleSearch(tab: chrome.tabs.Tab): Promise<void> {
  const token = crypto.randomUUID();
  await chrome.storage.session.set({ frame: token });
  const source = chrome.runtime.getURL(`search.html?${token}`);
  await chrome.scripting
    .executeScript({ target: { tabId: tab.id! }, func: toggleFrame, args: [source] })
    .catch(() => chrome.action.openPopup());
}

chrome.runtime.onMessage.addListener((message: { type: string; address?: string }, sender, reply) => {
  if (message.type === "read" && sender.tab) {
    saveAutomatically(sender.tab, message.address!).catch(() => undefined);
  } else if (message.type === "close" && sender.tab?.id !== undefined) {
    chrome.scripting.executeScript({ target: { tabId: sender.tab.id }, func: toggleFrame, args: [null] }).catch(() => undefined);
  } else if (message.type === "save") {
    chrome.tabs
      .query({ active: true, lastFocusedWindow: true })
      .then(([tab]) => saveTab(tab!))
      .then(
        () => reply({}),
        (error: Error) => reply({ error: error.message }),
      );
    return true;
  }
  return undefined;
});

chrome.commands.onCommand.addListener((command, tab) => {
  if (!tab) return;
  if (command === "capture-page") saveTab(tab).catch(() => undefined);
  else toggleSearch(tab).catch(() => undefined);
});

chrome.runtime.onInstalled.addListener(async () => {
  await chrome.contextMenus.removeAll();
  const patterns = { documentUrlPatterns: ["http://*/*", "https://*/*"] };
  chrome.contextMenus.create({ id: "page", title: "Save page to MindCache", contexts: ["page"], ...patterns });
  chrome.contextMenus.create({ id: "selection", title: "Save selection to MindCache", contexts: ["selection"], ...patterns });
  chrome.contextMenus.create({ id: "link", title: "Save linked page to MindCache", contexts: ["link"], targetUrlPatterns: ["http://*/*", "https://*/*"] });
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab) return;
  const page: Record<string, () => Promise<void>> = {
    page: () => saveTab(tab),
    link: () => save({ url: info.linkUrl!, title: "" }, tab.id),
    selection: () => save({ url: addressOfSelection(tab.url!, info.selectionText!), title: tab.title ?? "", text: info.selectionText! }, tab.id),
  };
  page[info.menuItemId]?.().catch(() => undefined);
});
