type Item = { kind: string; title: string; text: string };
const items: Record<string, Item> = {
  bread: { kind: "Page", title: "Sourdough for patient people", text: "Feed the culture twice a day until it doubles in size." },
  oven: { kind: "Note", title: "Weekend baking", text: "Lid on for twenty minutes, then off for the crust." },
  sunset: { kind: "Video", title: "Colour in the atmosphere", text: "4:12  Short waves scatter away long before dusk." },
  prism: { kind: "Page", title: "What a prism really does", text: "Each wavelength bends by a slightly different amount." },
  bike: { kind: "Video", title: "Silence a creaking crank", text: "2:05  Pull the arm, clean the spindle, grease it lightly." },
  tools: { kind: "PDF", title: "Home workshop checklist", text: "Hex keys, chain whip, degreaser and a clean rag." },
  names: { kind: "PDF", title: "Faces, places and recall", text: "Tie the person to a picture you would struggle to forget." },
};
const prompts: Record<string, string[]> = {
  "that bread thing with the starter": ["bread", "oven"],
  "why the evening sky goes red": ["sunset", "prism"],
  "fix my squeaky bicycle": ["bike", "tools"],
  "how to remember names": ["names"],
};

const input = document.querySelector<HTMLInputElement>("#q")!;
const list = document.querySelector<HTMLElement>("#found")!;
const tries = document.querySelectorAll<HTMLButtonElement>("[data-q]");

function show(results: [Item, string][]) {
  list.replaceChildren(
    ...results.map(([item, label], i) => {
      const row = document.createElement("li");
      row.style.setProperty("--i", String(i));
      const kind = Object.assign(document.createElement("span"), { className: "kind", textContent: item.kind });
      const body = document.createElement("div");
      body.append(
        Object.assign(document.createElement("b"), { textContent: item.title }),
        Object.assign(document.createElement("p"), { textContent: item.text }),
      );
      row.append(kind, body, Object.assign(document.createElement("em"), { textContent: label }));
      return row;
    }),
  );
  if (!results.length) {
    list.append(
      Object.assign(document.createElement("li"), {
        className: "none",
        textContent: "This sample only knows seven saved items. Try one of the questions above.",
      }),
    );
  }
}

function search() {
  const query = input.value.trim().toLowerCase();
  tries.forEach((button) => button.setAttribute("aria-pressed", String(button.dataset.q === query)));
  if (prompts[query]) {
    show(prompts[query].map((id, i) => [items[id], i ? "Related" : "Matched by meaning"]));
    return;
  }
  const words = query.split(/\s+/).filter((word) => word.length > 2);
  show(
    Object.values(items)
      .filter((item) => words.some((word) => `${item.title} ${item.text}`.toLowerCase().includes(word)))
      .slice(0, 4)
      .map((item) => [item, "Matched by word"]),
  );
}
input.addEventListener("input", search);
for (const button of tries) {
  button.addEventListener("click", () => {
    input.value = button.dataset.q!;
    search();
  });
}

// Star map: a question lands near saved items that mean something similar.
const NS = "http://www.w3.org/2000/svg";
const map = document.querySelector<SVGSVGElement>("#map")!;
const lines = map.querySelector("#lines")!;
const you = map.querySelector<SVGGElement>("#you")!;
const stars = [...map.querySelectorAll<SVGGElement>("[data-x]")];
const asks = document.querySelectorAll<HTMLButtonElement>("[data-at]");
for (const ask of asks) {
  ask.addEventListener("click", () => {
    asks.forEach((other) => other.setAttribute("aria-pressed", String(other === ask)));
    const [x, y] = ask.dataset.at!.split(",").map(Number);
    if (matchMedia("(max-width: 720px)").matches) map.setAttribute("viewBox", `${x - 200} ${y - 180} 400 360`);
    you.setAttribute("transform", `translate(${x} ${y})`);
    you.querySelector("text")!.textContent = ask.textContent;
    const far = (star: SVGGElement) => Math.hypot(Number(star.dataset.x) - x, Number(star.dataset.y) - y);
    const near = [...stars].sort((a, b) => far(a) - far(b)).slice(0, 3);
    stars.forEach((star) => star.classList.toggle("near", near.includes(star)));
    lines.replaceChildren(
      ...near.map((star) => {
        const line = document.createElementNS(NS, "line");
        const ends = { x1: x, y1: y, x2: star.dataset.x!, y2: star.dataset.y!, pathLength: 1 };
        Object.entries(ends).forEach(([key, value]) => line.setAttribute(key, String(value)));
        return line;
      }),
    );
  });
}
asks[0].click();
