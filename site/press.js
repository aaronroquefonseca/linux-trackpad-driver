// The press picture of Trackpad Studio on a canvas. Follows app/src/draw/stage.rs
// and app/src/press.rs: same sizes, colors and rules for when something happens.
{
const TOP = 116, DEPTH = 200, HEIGHT = 398, COS = 0.812, SIN = 0.5836, TILT = 0.5;
const MAX = 253, MARGIN = 5, WINDOW = 2900, TAIL = 700, SHAKE = 320;
const $ = (id) => document.getElementById(id);
const canvas = $("stage"), pad = $("pad"), form = $("tune"), cr = canvas.getContext("2d");
const darkMode = matchMedia("(prefers-color-scheme: dark)");
const still = matchMedia("(prefers-reduced-motion: reduce)");
const themes = {
  light: { ink: "#242326", soft: "#66636a", card: "#ffffff", click: "#d9634a", force: "#8a2f4c", sheets: ["#e07a62", "#93405b"], tint: 0.11, edge: 0.6, stem: "#75727c", ball: ["#8b8890", "#242228"] },
  dark: { ink: "#f2f1f3", soft: "#b0adb5", card: "#36363a", click: "#ee8269", force: "#d7708f", sheets: ["#d9705a", "#8e3b57"], tint: 0.17, edge: 0.35, stem: "#c9c7ce", ball: ["#ffffff", "#a9a7b0"] },
};
const feel = {};
let width = 0, frame = 0, last = 0, shake = null;
let press = fresh();

function fresh() {
  return { p: 0, target: 0, time: 0, trace: [], held: false, mine: false, idle: TAIL, replay: null, level: {} };
}

const depth = (p) => Math.sqrt(Math.min(Math.max(p / MAX, 0), 1)) * DEPTH;
const faded = (hex, a) => hex + Math.round(a * 255).toString(16).padStart(2, "0");

// Moves to pressure `p` and tells what happened.
function step(level, p) {
  const out = [], { click, force } = level;
  if (!click && p >= feel.click) { level.click = true; out.push("Click"); }
  if (!force && p >= feel.force) { level.force = true; out.push("Force click"); }
  if (force && p <= Math.max(feel.force - MARGIN, feel.release + 1)) { level.force = false; out.push("Eases off"); }
  if (click && p <= feel.release) { level.click = false; out.push("Lets go"); }
  return out;
}

// A press that rests, clicks, force clicks and lets go.
function example() {
  const rest = feel.release * 0.3, click = feel.click + (feel.force - feel.click) * 0.38, deep = feel.force + (MAX - feel.force) * 0.2;
  const points = [[0, 0], [150, rest], [560, rest], [720, click], [1050, click], [1230, deep], [1680, deep], [1860, 0], [2760, 0]];
  const out = [];
  for (let i = 1; i < points.length; i++) {
    const [t0, a] = points[i - 1], [t1, b] = points[i];
    for (let t = t0; t < t1; t += 10) {
      const f = (t - t0) / (t1 - t0);
      out.push([t, a + (b - a) * f * f * (3 - 2 * f)]);
    }
  }
  return out;
}

function showExample() {
  press = fresh();
  press.trace = example();
  press.time = press.trace.at(-1)[0];
}

function play() {
  press = fresh();
  press.replay = example();
  press.mine = true;
  wake();
}

function advance(dt) {
  const s = press;
  if (s.replay) {
    const sample = s.replay.find(([t]) => t >= s.time + dt);
    if (sample) s.p = sample[1];
    else { s.replay = null; s.p = 0; s.idle = TAIL; }
  } else if (s.held) s.p += (s.target - s.p) * (1 - Math.exp(-dt / 95));
  else if (s.p > 0) { s.p *= Math.exp(-dt / 45); if (s.p < MAX * 0.002) s.p = 0; }
  else if (s.idle < TAIL && s.mine) s.idle += dt;
  else return false;
  s.time += dt;
  s.trace.push([s.time, s.p]);
  s.trace = s.trace.filter(([t]) => t >= s.time - WINDOW - 300);
  for (const what of step(s.level, s.p)) {
    // Straight up from a force click is one release.
    if (what === "Lets go" && s.time - s.eased < 150) continue;
    if (what === "Eases off") s.eased = s.time;
    const deep = what === "Force click" || what === "Eases off", release = what === "Lets go" || what === "Eases off";
    if (!s.replay) document.dispatchEvent(new CustomEvent("buzz", { detail: { deep, release, crisp: !feel.quiet } }));
    shake = { age: 0, strength: deep ? 0.031 : 0.012, at: deep ? feel.force : feel.click };
  }
  return true;
}

function tick(now) {
  const dt = Math.min(now - last, 40);
  last = now;
  if (shake && (shake.age += dt) > SHAKE) shake = null;
  const moving = advance(dt);
  draw();
  frame = moving || shake ? requestAnimationFrame(tick) : 0;
}

function wake() {
  if (frame) return;
  last = performance.now();
  frame = requestAnimationFrame(tick);
}

function draw() {
  const theme = themes[darkMode.matches ? "dark" : "light"];
  const w = width, ratio = devicePixelRatio || 1;
  const half = 98.5 * Math.min(Math.max(w * 0.00205, 0.72), 1.55), cx = w - half - 6, graph = cx - half - 26;
  const wide = w > 520, start = wide ? 138 : 78;
  const at = (p) => TOP + depth(p);
  const click = at(feel.click), force = at(feel.force), tip = at(press.p), bottom = TOP + DEPTH;
  cr.setTransform(ratio, 0, 0, ratio, 0, 0);
  cr.clearRect(0, 0, w, HEIGHT);

  const box = (x, y, bw, bh, c) => { cr.fillStyle = c; cr.fillRect(x, y, bw, bh); };
  const line = (points, size, c) => {
    cr.beginPath();
    points.forEach(([x, y]) => cr.lineTo(x, y));
    cr.strokeStyle = c; cr.lineWidth = size; cr.stroke();
  };
  const dot = (x, y, r, c) => { cr.beginPath(); cr.arc(x, y, r, 0, 7); cr.fillStyle = c; cr.fill(); };
  const text = (x, y, t, c, size, bold, align = "left", halo) => {
    cr.font = `${bold ? 600 : 400} ${size}px "Schibsted Grotesk", system-ui, sans-serif`;
    cr.textAlign = align;
    if (halo) { cr.lineJoin = "round"; cr.lineWidth = 4; cr.strokeStyle = halo; cr.strokeText(t, x, y); }
    cr.fillStyle = c; cr.fillText(t, x, y);
  };

  // What each depth means.
  box(0, TOP, graph, click - TOP, faded(theme.soft, 0.11));
  box(0, click, graph, force - click, faded(theme.click, theme.tint));
  box(0, force, graph, bottom - force, faded(theme.force, theme.tint + 0.04));

  // The press as a line.
  const xAt = (t) => graph - (press.time - t) * (graph - start) / WINDOW;
  const points = press.trace.filter(([t]) => xAt(t) >= start - 2).map(([t, p]) => [xAt(t), at(p)]);
  if (points.length) {
    cr.save();
    cr.beginPath(); cr.rect(start, 0, graph - start + 2, HEIGHT); cr.clip();
    cr.save();
    cr.beginPath(); cr.moveTo(points[0][0], TOP);
    points.forEach(([x, y]) => cr.lineTo(x, y));
    cr.lineTo(points.at(-1)[0], TOP); cr.closePath(); cr.clip();
    box(0, TOP, graph + 2, HEIGHT, faded(theme.soft, 0.24));
    box(0, click, graph + 2, HEIGHT, faded(theme.click, 0.75));
    box(0, force, graph + 2, HEIGHT, theme.force);
    cr.restore();
    cr.lineJoin = "round";
    line(points, 2.2, theme.ink);
    cr.restore();
  }

  const name = (a, b, title, sub, c) => {
    if (b - a < 17) return;
    const two = wide && b - a > 38, mid = (a + b) / 2;
    text(10, two ? mid - 2 : mid + 4, title, c, 14, true);
    if (two) text(10, mid + 15, sub, theme.soft, 13);
  };
  name(TOP, click, "Resting", "Moves the pointer", theme.ink);
  name(click, force, "Click", "Left click", theme.click);
  name(force, bottom, "Force click", "Move window", theme.force);
  text(10, TOP - 10, "Surface of the pad", theme.soft, 13);
  const rule = (y, c) => line([[0, y], [cx - half + 4, y]], 1.6, c);
  rule(TOP, theme.soft);

  // Each moment something happens, and how it feels.
  const level = {};
  cr.lineCap = "round";
  let eased = -1e9;
  for (const [t, p] of press.trace) {
    for (const what of step(level, p)) {
      const x = xAt(t), y = at(p), deep = what === "Force click" || what === "Eases off";
      if (what === "Eases off") eased = t;
      if (x < start) continue;
      const c = deep ? theme.force : theme.click, silent = what === "Lets go" && t - eased < 150;
      dot(x, y, 6, theme.card); dot(x, y, 4.5, c);
      if (silent) dot(x, y, 3, theme.card);
      else for (let i = 0; i < (deep ? 2 : 1); i++) {
        const r = 9.6 + i * 5, h = r * 0.62;
        for (const s of [-1, 1]) {
          const near = x + s * r * 0.76, far = x + s * r * 1.12;
          cr.beginPath(); cr.moveTo(near, y - h);
          if (!deep && feel.quiet) cr.bezierCurveTo(far, y - h * 0.4, far, y + h * 0.4, near, y + h);
          else { cr.lineTo(far, y); cr.lineTo(near, y + h); }
          cr.strokeStyle = c; cr.lineWidth = 2; cr.stroke();
        }
      }
      const before = what === "Click" || what === "Force click";
      if (wide) text(x + (before ? -8 : 8), y - 13, what, theme.ink, 13, true, before ? "right" : "left", theme.card);
    }
  }
  cr.lineCap = "butt";

  // The pad taken apart, seen from the front left.
  const mm = half / (80 * COS + 57.45 * SIN);
  const on = (y, x, slope, f) => {
    cr.save();
    cr.transform(mm * COS, mm * TILT * SIN, -mm * SIN, mm * TILT * COS - slope, cx + x, y);
    f();
    cr.restore();
  };
  const plate = (c) => { cr.beginPath(); cr.roundRect(-80, -57.45, 160, 114.9, 8); cr.fillStyle = c; cr.fill(); };
  const down = (a, b) => { const g = cr.createLinearGradient(0, -57.45, 0, 57.45); g.addColorStop(0, a); g.addColorStop(1, b); return g; };
  const slab = (y, thick, a, b, side, x) => {
    for (let i = thick; i > 0; i -= 1.2) on(y + i, x, 0, () => plate(side));
    on(y, x, 0, () => { plate(down(a, b)); cr.strokeStyle = faded("#ffffff", theme.edge); cr.lineWidth = 0.7; cr.stroke(); });
  };
  const hole = (y, x, hit, c) => on(y, x, 0, () => {
    cr.beginPath(); cr.arc(0, 0, 11.7 / Math.max(mm, 1), 0, 7);
    if (hit) { cr.fillStyle = faded(c, 0.6); cr.fill(); } else cr.setLineDash([3, 2.5]);
    cr.strokeStyle = c; cr.lineWidth = 1.1; cr.stroke();
    if (shake && !still.matches && Math.abs(at(shake.at) - y) < 14) {
      cr.setLineDash([]);
      cr.beginPath(); cr.arc(0, 0, 10 + shake.age * 0.16, 0, 7);
      cr.strokeStyle = "#ffffffe6"; cr.lineWidth = 3 * (1 - shake.age / SHAKE); cr.stroke();
    }
  });
  const finger = (end) => {
    cr.save();
    cr.beginPath(); cr.rect(cx - 16, 0, 32, end); cr.clip();
    let g = cr.createLinearGradient(0, 2, 0, tip - 8);
    g.addColorStop(0, faded(theme.stem, 0)); g.addColorStop(0.5, faded(theme.stem, 0.85)); g.addColorStop(1, theme.stem);
    cr.fillStyle = g; cr.fillRect(cx - 2.5, 2, 5, tip - 12);
    g = cr.createRadialGradient(cx - 4, tip - 11, 1, cx, tip - 6, 13);
    g.addColorStop(0, theme.ball[0]); g.addColorStop(1, theme.ball[1]);
    dot(cx, tip - 6, 12, g);
    cr.restore();
  };

  const floor = bottom + 4, up = mm * 0.866;
  for (let i = 12; i > 0; i--) on(floor + 7.9 * up * i / 12, 0, 6 / 114.9 * up * i / 12, () => plate("#a9abb0"));
  slab(floor, 0, "#e3e4e7", "#a9abb0", "", 0);
  const dx = shake && !still.matches ? Math.sqrt(shake.strength) * 9 * Math.exp(-shake.age / 90) * Math.sin(shake.age * 0.32) : 0;
  // Deepest first. Once the finger is through, it shows above each sheet.
  let through = false;
  for (const [y, paint] of [
    [force, () => { slab(force, 4, theme.sheets[1], theme.sheets[1], "#5d1e33", 0); hole(force, 0, press.level.force, "#ffd7e2"); }],
    [click, () => { slab(click, 4, theme.sheets[0], theme.sheets[0], "#a9462f", 0); hole(click, 0, press.level.click, "#4b160a"); }],
    [TOP, () => { slab(TOP, 4, "#303033db", "#17171adb", "#a9abb0", dx); hole(TOP, dx, press.p > 0, "#ffffff"); }],
  ]) {
    if (!through && y < tip - 0.01) { finger(HEIGHT); through = true; }
    paint();
    if (through) finger(y);
  }
  if (!through) finger(HEIGHT);

  rule(click, theme.click);
  rule(force, theme.force);
  if (press.p > 0) {
    cr.setLineDash([2, 4]);
    line([[graph, tip], [cx - 16, tip]], 1.2, faded(theme.ink, 0.6));
    cr.setLineDash([]);
    dot(graph, tip, 4.5, theme.ink);
  }
  Object.assign(pad.style, {
    left: `${canvas.offsetLeft + cx - half}px`, top: `${canvas.offsetTop + 40}px`, width: `${half * 2}px`, height: `${HEIGHT - 50}px`,
  });
}

function hold() {
  if (!press.mine || press.idle >= TAIL || press.replay) press = fresh();
  press.mine = press.held = true;
  press.idle = 0;
  press.replay = null;
  // Enough to click, but not to force click by accident.
  press.target = feel.click + Math.min((feel.force - feel.click) * 0.4, feel.click * 0.8 + 5);
  press.trace.push([press.time, 0]);
  wake();
}
function release() { press.held = false; }

let from = 0, base = 0;
pad.addEventListener("pointerdown", (e) => {
  if (e.button) return;
  pad.setPointerCapture(e.pointerId);
  hold();
  from = e.clientY;
  base = depth(press.target);
});
pad.addEventListener("pointermove", (e) => {
  if (press.held) press.target = MAX * (Math.min(Math.max(base + e.clientY - from, 0), DEPTH) / DEPTH) ** 2;
});
for (const type of ["pointerup", "pointercancel"]) pad.addEventListener(type, release);
// Space or Enter: a click, and a force click when held.
pad.addEventListener("keydown", (e) => {
  if (e.key !== " " && e.key !== "Enter") return;
  e.preventDefault();
  if (!press.held) hold();
  else if (e.repeat) press.target = Math.min(press.target + 6, MAX);
});
pad.addEventListener("keyup", release);
pad.addEventListener("blur", release);
pad.addEventListener("contextmenu", (e) => e.preventDefault());

function read() {
  feel.click = Number($("click").value);
  feel.offset = Number($("force").value);
  feel.force = feel.click + feel.offset;
  feel.release = feel.click - MARGIN;
  feel.quiet = form.elements.quiet.value === "true";
  form.querySelector("[for=click] output").value = feel.click;
  form.querySelector("[for=force] output").value = `+${feel.offset}`;
  $("config").textContent = `schema_version = 1
[click]
sensitivity = ${feel.click}
[haptics]
quiet_click = ${feel.quiet}
[force]
force_offset = ${feel.offset}
force_1 = "super+left"`;
}
form.addEventListener("submit", (e) => e.preventDefault());
form.addEventListener("input", () => {
  read();
  if (!press.held) showExample();
  draw();
});

// Safari on iPhone shows :active only when the page listens for touches.
document.addEventListener("touchstart", () => {}, { passive: true });

for (const button of document.querySelectorAll("[data-copy]")) {
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText($(button.dataset.copy).textContent);
      button.textContent = "Copied";
    } catch {
      getSelection().selectAllChildren($(button.dataset.copy));
      button.textContent = "Selected";
    }
    setTimeout(() => { button.textContent = "Copy"; }, 1500);
  });
}

read();
showExample();
const sized = new ResizeObserver(() => {
  width = canvas.clientWidth;
  canvas.width = width * (devicePixelRatio || 1);
  canvas.height = HEIGHT * (devicePixelRatio || 1);
  draw();
});
sized.observe(canvas);
darkMode.addEventListener("change", draw);
document.fonts.ready.then(draw);
if (!still.matches) {
  const seen = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) return;
    seen.disconnect();
    if (!press.mine) play();
  }, { threshold: 0.6 });
  seen.observe(canvas);
}
}
