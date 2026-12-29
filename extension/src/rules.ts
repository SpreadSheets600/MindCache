const PRIVATE_PATHS = [
  "login", "signup", "register", "logout", "reset-password", "forgot-password", "subscribe", "pricing", "checkout",
  "cart", "wp-admin", "admin", "auth", "signin", "sign-in", "log-in", "oauth", "authorize", "authenticate", "sessions",
  "password-reset", "email-verify", "verify-email", "2fa", "mfa", "otp", "consent",
];
const FILES = /\.(png|jpe?g|gif|svg|webp|ico|mp3|mp4|avi|mov|wmv|flv|zip|tar|gz|rar|7z|exe|dmg|pkg|msi|pdf|docx?|xlsx?|pptx?)$/i;

export function isWebPage(address: string | undefined): address is string {
  return /^https?:\/\//.test(address ?? "");
}

export function mayBeSavedAutomatically(address: string | undefined): address is string {
  if (!isWebPage(address)) return false;
  const { pathname } = new URL(address);
  const parts = pathname.toLowerCase().split("/");
  return pathname !== "/" && !FILES.test(pathname) && !parts.some((part) => PRIVATE_PATHS.includes(part));
}

export function addressOfSelection(address: string, selection: string): string {
  const line = selection.trim().split(/\s*\n/)[0] ?? "";
  const start = line.split(/\s+/).slice(0, 8).join(" ");
  const url = new URL(address);
  url.hash = "";
  return `${url.href}#:~:text=${encodeURIComponent(start).replaceAll("-", "%2D")}`;
}
