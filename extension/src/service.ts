export const SERVICE = "http://127.0.0.1:4765";

export interface Passage {
  id: number;
  text: string;
  seconds: number | null;
  preview: boolean;
}

export interface Hit {
  id: number;
  kind: "page" | "document" | "image" | "video";
  title: string;
  location: string;
  passages: Passage[];
}

export interface Page {
  url: string;
  title: string;
  site?: string;
  author?: string;
  description?: string;
  text?: string;
  html?: string;
  automatic?: boolean;
}

export interface Settings {
  paused: boolean;
  automatic: boolean;
  delaySeconds: number;
}

export async function request(path: string, method = "GET", body?: unknown): Promise<Response> {
  const headers: Record<string, string> = { "X-MindCache": "1" };
  if (body) headers["Content-Type"] = "application/json";
  const response = await fetch(`${SERVICE}/api/${path}`, { method, headers, body: body ? JSON.stringify(body) : null }).catch(() => {
    throw new Error("MindCache is not running. Start it and try again.");
  });
  if (response.ok) return response;
  const answer = (await response.json().catch(() => ({}))) as { error?: string };
  throw new Error(answer.error ?? `The request failed (${response.status})`);
}

export async function read<T>(path: string): Promise<T> {
  return (await (await request(path)).json()) as T;
}
