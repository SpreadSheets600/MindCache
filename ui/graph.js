const SETTLED = 0.02;
const REPULSION = 900;
const SPRING = 0.04;
const LENGTH = 60;
const CENTER = 0.012;
const MARGIN = 96;

function layout(nodes, links, heat) {
  for (let first = 0; first < nodes.length; first++) {
    const a = nodes[first];
    for (let second = first + 1; second < nodes.length; second++) {
      const b = nodes[second];
      const x = b.x - a.x || 0.1;
      const y = b.y - a.y || 0.1;
      const force = (REPULSION * heat) / Math.max(x * x + y * y, 100);
      a.dx -= x * force;
      a.dy -= y * force;
      b.dx += x * force;
      b.dy += y * force;
    }
  }
  for (const { from, to } of links) {
    const x = to.x - from.x;
    const y = to.y - from.y;
    const distance = Math.hypot(x, y) || 1;
    const force = (SPRING * heat * (distance - LENGTH)) / distance;
    from.dx += x * force;
    from.dy += y * force;
    to.dx -= x * force;
    to.dy -= y * force;
  }
  for (const node of nodes) {
    node.dx -= node.x * CENTER * heat;
    node.dy -= node.y * CENTER * heat;
    if (!node.held) {
      node.x += Math.max(-30, Math.min(30, node.dx));
      node.y += Math.max(-30, Math.min(30, node.dy));
    }
    node.dx *= 0.6;
    node.dy *= 0.6;
  }
}

export function drawGraph(canvas, graph, label, { open, go }) {
  const nodes = new Map();
  const add = (key, value) => {
    const angle = nodes.size * 2.4;
    const radius = 14 * Math.sqrt(nodes.size);
    nodes.set(key, { ...value, x: Math.cos(angle) * radius, y: Math.sin(angle) * radius, dx: 0, dy: 0, near: new Set() });
  };
  for (const topic of graph.topics) add(`topic ${topic.name}`, { topic: topic.name, title: topic.name, radius: 5 + Math.min(9, Math.sqrt(topic.items) * 1.5) });
  for (const item of graph.items) add(item.id, { item, title: item.title, radius: 4 });
  const links = [];
  for (const link of graph.links) {
    const from = nodes.get(link.item);
    const to = nodes.get(link.topic ? `topic ${link.topic}` : link.related);
    if (!from || !to) continue;
    links.push({ from, to });
    from.near.add(to);
    to.near.add(from);
  }
  const all = [...nodes.values()];
  const context = canvas.getContext("2d");
  const hint = label.textContent;
  const camera = { x: 0, y: 0, zoom: 1 };
  let heat = 1;
  let frame = 0;
  let hovered = null;
  let grabbed = null;
  let moved = false;
  let steered = false;
  const pointers = new Map();

  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const steps = still ? 300 : 80;
  for (let step = 0; step < steps; step++) cool();

  function cool() {
    layout(all, links, heat);
    heat *= 0.985;
  }

  function fit() {
    if (steered || !all.length) return;
    const xs = all.map((node) => node.x);
    const ys = all.map((node) => node.y);
    const [left, right, top, bottom] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
    camera.zoom = Math.min(2, (canvas.clientWidth - MARGIN) / (right - left + 1), (canvas.clientHeight - MARGIN) / (bottom - top + 1));
    camera.x = (left + right) / 2;
    camera.y = (top + bottom) / 2;
  }

  function draw() {
    const scale = devicePixelRatio;
    const { clientWidth: width, clientHeight: height } = canvas;
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
    }
    fit();
    const style = getComputedStyle(canvas);
    const probe = (name) => {
      canvas.style.color = `var(${name})`;
      return style.color;
    };
    const [text, muted, accent] = ["--text", "--muted", "--accent"].map(probe);
    context.setTransform(scale, 0, 0, scale, 0, 0);
    context.clearRect(0, 0, width, height);
    context.translate(width / 2, height / 2);
    context.scale(camera.zoom, camera.zoom);
    context.translate(-camera.x, -camera.y);
    const shown = (node) => !hovered || node === hovered || hovered.near.has(node);
    context.lineWidth = 1 / camera.zoom;
    for (const { from, to } of links) {
      const chosen = hovered && (from === hovered || to === hovered);
      context.strokeStyle = chosen ? accent : muted;
      context.globalAlpha = chosen ? 1 : hovered ? 0.15 : 0.4;
      context.beginPath();
      context.moveTo(from.x, from.y);
      context.lineTo(to.x, to.y);
      context.stroke();
    }
    for (const node of all) {
      context.globalAlpha = shown(node) ? 1 : 0.25;
      context.fillStyle = node.topic ? accent : muted;
      context.beginPath();
      context.arc(node.x, node.y, node.radius / Math.sqrt(camera.zoom), 0, Math.PI * 2);
      context.fill();
    }
    context.textAlign = "center";
    context.font = `500 ${13 / camera.zoom}px system-ui, sans-serif`;
    const taken = [];
    const urgency = (node) => (node === hovered ? 2 : hovered?.near.has(node) ? 1 : 0);
    const named = [...all].sort((a, b) => urgency(b) - urgency(a) || b.radius - a.radius);
    for (const node of named) {
      const most = node === hovered ? 60 : 24;
      const name = node.title.length > most ? `${node.title.slice(0, most - 1).trimEnd()}…` : node.title;
      const half = context.measureText(name).width / 2 + 4 / camera.zoom;
      const y = node.y - (node.radius + 7) / camera.zoom;
      const box = [node.x - half, node.x + half, y - 14 / camera.zoom, y + 4 / camera.zoom];
      if (taken.some((other) => box[0] < other[1] && box[1] > other[0] && box[2] < other[3] && box[3] > other[2])) continue;
      taken.push(box);
      context.globalAlpha = shown(node) ? 1 : 0.25;
      context.fillStyle = node.topic || node === hovered ? text : muted;
      context.fillText(name, node.x, y);
    }
    context.globalAlpha = 1;
  }

  function tick() {
    frame = 0;
    if (heat > SETTLED) cool();
    draw();
    if (heat > SETTLED) wake();
  }
  function wake() {
    frame ||= requestAnimationFrame(tick);
  }

  const point = (event) => {
    const box = canvas.getBoundingClientRect();
    return {
      x: (event.clientX - box.left - box.width / 2) / camera.zoom + camera.x,
      y: (event.clientY - box.top - box.height / 2) / camera.zoom + camera.y,
    };
  };
  const nearest = (event) => {
    const { x, y } = point(event);
    let best = null;
    let closest = (event.pointerType === "touch" ? 22 : 14) / camera.zoom;
    for (const node of all) {
      const distance = Math.hypot(node.x - x, node.y - y);
      if (distance < closest) [best, closest] = [node, distance];
    }
    return best;
  };
  const zoom = (event, factor) => {
    const before = point(event);
    camera.zoom = Math.max(0.05, Math.min(6, camera.zoom * factor));
    const after = point(event);
    camera.x += before.x - after.x;
    camera.y += before.y - after.y;
    steered = true;
    wake();
  };
  const spread = () => {
    const [a, b] = [...pointers.values()];
    return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
  };

  const listening = new AbortController();
  const listen = (target, name, handler, options = {}) => target.addEventListener(name, handler, { ...options, signal: listening.signal });
  listen(canvas, "wheel", (event) => {
    event.preventDefault();
    zoom(event, Math.exp(-event.deltaY * 0.0015));
  }, { passive: false });
  listen(canvas, "pointerdown", (event) => {
    canvas.setPointerCapture(event.pointerId);
    pointers.set(event.pointerId, event);
    grabbed = nearest(event);
    moved = pointers.size > 1;
  });
  listen(canvas, "pointermove", (event) => {
    const last = pointers.get(event.pointerId);
    if (!last) {
      const over = nearest(event);
      if (over === hovered) return;
      hovered = over;
      canvas.style.cursor = over ? "pointer" : "";
      label.textContent = over ? over.title : hint;
      return wake();
    }
    const before = pointers.size === 2 ? spread() : 0;
    pointers.set(event.pointerId, event);
    if (before) return zoom(event, spread() / before);
    const [x, y] = [event.clientX - last.clientX, event.clientY - last.clientY];
    if (!moved && Math.hypot(x, y) < 4) return pointers.set(event.pointerId, last);
    moved = true;
    steered = true;
    if (grabbed) {
      Object.assign(grabbed, point(event), { held: true });
      heat = Math.max(heat, 0.3);
    } else {
      camera.x -= x / camera.zoom;
      camera.y -= y / camera.zoom;
    }
    wake();
  });
  const release = (event) => {
    pointers.delete(event.pointerId);
    if (grabbed) grabbed.held = false;
    if (event.type === "pointerup" && grabbed && !moved) {
      if (grabbed.topic) go(grabbed.topic);
      else open(grabbed.item);
    }
    grabbed = null;
  };
  listen(canvas, "pointerup", release);
  listen(canvas, "pointercancel", release);
  listen(matchMedia("(prefers-color-scheme: dark)"), "change", wake);
  const size = new ResizeObserver(wake);
  size.observe(canvas);
  wake();
  return () => {
    listening.abort();
    size.disconnect();
    cancelAnimationFrame(frame);
  };
}
