import { expect, test } from "bun:test";
import { addressOfSelection, mayBeSavedAutomatically } from "./rules";

test("only readable pages are saved automatically", () => {
  expect(mayBeSavedAutomatically("https://example.com/posts/tides")).toBe(true);
  expect(mayBeSavedAutomatically("https://example.com/blog/how-to-login-safely")).toBe(true);
  for (const address of [
    undefined,
    "chrome://settings",
    "file:///home/me/notes.html",
    "https://example.com/",
    "https://example.com/accounts/login",
    "https://example.com/Checkout/step-2",
    "https://example.com/report.PDF",
  ]) {
    expect(mayBeSavedAutomatically(address)).toBe(false);
  }
});

test("a selection links to its first words", () => {
  const address = addressOfSelection("https://example.com/a?b=1#top", " High-tide comes twice\n a day");
  expect(address).toBe("https://example.com/a?b=1#:~:text=High%2Dtide%20comes%20twice");
});
