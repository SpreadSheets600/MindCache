import Defuddle from "defuddle";
import type { Page } from "./service";

declare global {
  var mindcacheRead: () => Page & { hasPassword: boolean };
}

globalThis.mindcacheRead = () => {
  const found = new Defuddle(document, { url: location.href }).parse();
  return {
    url: location.href,
    title: found.title || document.title,
    site: found.site,
    author: found.author,
    description: found.description,
    html: found.content,
    text: found.content ? "" : (document.body?.innerText ?? ""),
    hasPassword: document.querySelector("input[type=password]") !== null,
  };
};
