// The moving pictures: the trackpad with its desktop, the scroll that presses,
// the actions table that plays, and the pointer in slow motion.
{
const CLICK = 30, FORCE = 160, MARGIN = 5; // the default click and the force click of the press demo
const LIGHT = 62, DEEP = 215; // how hard the pictures press
const $ = (query, root = document) => root.querySelector(query);
const still = matchMedia("(prefers-reduced-motion: reduce)");
const clamp = (v, a, b) => Math.min(Math.max(v, a), b);
let paused = still.matches;

// A ring that spreads from a place in `el`, as wide as the press is deep.
function ring(el, left, top, deep) {
  if (still.matches) return;
  const wave = document.createElement("i");
  wave.className = deep ? "wave deep" : "wave";
  wave.style.cssText = `left:${left};top:${top}`;
  el.append(wave);
  wave.animate([{ transform: "scale(.5)", opacity: 1 }, { transform: `scale(${deep ? 6 : 3.6})`, opacity: 0 }],
    { duration: deep ? 620 : 420, easing: "cubic-bezier(.1,.7,.3,1)" }).onfinish = () => wave.remove();
}

// A browser may suspend audio until the first gesture. Never queue clicks
// from a silent animation to play together when audio becomes available.
const speaker = $(".sound");
const muteKey = "ltd-demo-muted";
let audio, muted = false;
try { muted = localStorage.getItem(muteKey) === "true"; } catch {}
const audible = () => !muted && audio?.state === "running" && !document.hidden;
function showSound() {
  const silent = muted || audio?.state !== "running";
  speaker.classList.toggle("silent", silent);
  speaker.title = silent ? "Enable sound" : "Mute sound";
  speaker.setAttribute("aria-label", speaker.title);
}
function enableAudio() {
  if (muted || !window.AudioContext) return;
  if (!audio) {
    try { audio = new AudioContext(); } catch { return; }
    audio.addEventListener("statechange", showSound);
  }
  if (audio.state !== "running") audio.resume().catch(showSound);
}
if (window.AudioContext) {
  speaker.hidden = false;
  enableAudio();
  showSound();
  for (const type of ["pointerdown", "pointerup", "keydown"]) {
    document.addEventListener(type, (event) => {
      if (!speaker.contains(event.target)) enableAudio();
    }, true);
  }
  speaker.addEventListener("click", () => {
    muted = audible();
    try { localStorage.setItem(muteKey, String(muted)); } catch {}
    enableAudio();
    showSound();
  });
}

function buzz({ deep = false, crisp = false, release = false }) {
  if (!audible()) return;
  const now = audio.currentTime, length = deep ? 0.075 : 0.035, out = audio.createGain();
  out.gain.value = (deep ? 0.6 : 0.4) * (release ? 0.5 : 1);
  out.connect(audio.destination);
  // The thump of the pad.
  const body = audio.createOscillator(), fade = audio.createGain(), pitch = (deep ? 170 : 260) * (release ? 1.25 : 1);
  body.type = "triangle";
  body.frequency.setValueAtTime(pitch, now);
  body.frequency.exponentialRampToValueAtTime(pitch * 0.35, now + length);
  fade.gain.setValueAtTime(1, now);
  fade.gain.exponentialRampToValueAtTime(0.001, now + length);
  body.connect(fade).connect(out);
  body.start(now);
  body.stop(now + length);
  // The tick on top: short and bright when crisp, dull when soft.
  const samples = audio.createBuffer(1, audio.sampleRate * 0.012, audio.sampleRate), data = samples.getChannelData(0);
  for (let i = 0; i < data.length; i++) data[i] = (Math.random() * 2 - 1) * (1 - i / data.length) ** 4;
  const tick = audio.createBufferSource(), filter = audio.createBiquadFilter();
  tick.buffer = samples;
  filter.type = "lowpass";
  filter.frequency.value = crisp ? 7000 : 900;
  tick.connect(filter).connect(out);
  tick.start(now);
}
document.addEventListener("buzz", (e) => buzz(e.detail));

// Runs `frame(dt)` only while `el` is on screen.
function whileVisible(el, frame) {
  let id = 0, last = 0;
  const tick = (now) => { frame(clamp(now - last, 0, 40)); last = now; id = requestAnimationFrame(tick); };
  new IntersectionObserver(([entry]) => {
    cancelAnimationFrame(id);
    if (entry.isIntersecting) { last = performance.now(); id = requestAnimationFrame(tick); }
  }).observe(el);
}

// A pad above a click sheet and a force click sheet, as in the app icon.
// Pressing closes the first gap at a click and the second at a force click.
function makePad(el) {
  const plate = $(".plate", el);
  for (const sheet of el.querySelectorAll(".sheet")) {
    for (let i = 1; i < 7; i++) sheet.insertAdjacentHTML("afterbegin", `<i class="side" style="--i:${i}"></i>`);
  }
  plate.innerHTML = '<i class="finger"></i>'.repeat(5);
  const fingers = [...plate.children];
  let level = 0;
  const pad = {
    plate, fingers,
    place(points) {
      fingers.forEach((finger, i) => {
        const point = points[i];
        finger.classList.toggle("on", !!point);
        if (point) { finger.style.left = `${point[0] * 100}%`; finger.style.top = `${point[1] * 100}%`; }
      });
    },
    // Sets the pressure and returns the new level when it changed.
    press(p) {
      el.style.setProperty("--gap-click", 1 - clamp(p / CLICK, 0, 1));
      el.style.setProperty("--gap-force", 1 - clamp((p - CLICK) / (FORCE - CLICK), 0, 1));
      el.style.setProperty("--squash", 1 + Math.sqrt(p / 253) * 0.55);
      const keep = level === 2 && p > FORCE - MARGIN ? 2 : level >= 1 && p > CLICK - MARGIN ? 1 : 0;
      const next = Math.max(keep, p >= FORCE ? 2 : p >= CLICK ? 1 : 0);
      if (next === level) return null;
      const harder = next > level;
      level = next;
      el.dataset.level = level;
      if (harder) for (const { classList, style } of fingers) {
        if (classList.contains("on")) ring(plate, style.left, style.top, level === 2);
      }
      return level;
    },
  };
  pad.press(0);
  return pad;
}

// A small desktop with a pointer and two windows. Places are parts of its size.
function makeDesk(el) {
  el.append($("#desk").content.cloneNode(true));
  const arrow = $(".arrow", el), web = $(".web", el);
  const homes = { web: [0.07, 0.15, 0.56, 0.66], term: [0.47, 0.4, 0.44, 0.46] };
  const windows = Object.entries(homes).map(([name, home]) => ({ el: $(`.${name}`, el), home, box: [...home] }));
  let x = 0.5, y = 0.5, order = 2, held = null;
  const put = (win) => { win.el.style.left = `${win.box[0] * 100}%`; win.el.style.top = `${win.box[1] * 100}%`; };
  const desk = {
    el,
    under: () => windows.filter(({ box: [l, t, w, h] }) => x > l && x < l + w && y > t && y < t + h)
      .sort((a, b) => b.el.style.zIndex - a.el.style.zIndex)[0],
    move(nx, ny) {
      if (held) {
        held.box[0] = clamp(held.box[0] + nx - x, -0.2, 0.8);
        held.box[1] = clamp(held.box[1] + ny - y, 0.06, 0.8);
        put(held);
      }
      [x, y] = [nx, ny];
      arrow.style.left = `${x * 100}%`;
      arrow.style.top = `${y * 100}%`;
    },
    raise(win = desk.under()) {
      if (!win || win.el.classList.contains("focus")) return;
      if (!still.matches) win.el.animate([{ scale: 1 }, { scale: 1.04 }, { scale: 1 }], 260);
      for (const other of windows) other.el.classList.toggle("focus", other === win);
      win.el.style.zIndex = ++order;
    },
    grab() { held = desk.under(); desk.raise(held); held?.el.classList.add("held"); },
    drop() { held?.el.classList.remove("held"); held = null; },
    ring(deep) { ring(el, arrow.style.left, arrow.style.top, deep); },
    page(by) { web.dataset.page = clamp(Number(web.dataset.page) + by, 0, 2); },
    reset() {
      desk.drop();
      el.classList.remove("menu-open", "new-tab", "closed");
      web.dataset.page = 1;
      windows.forEach((win) => { win.box = [...win.home]; put(win); });
      desk.raise(windows[1]);
    },
  };
  desk.reset();
  desk.move(x, y);
  return desk;
}

// Straight up from a force click is one release.
let eased = -1e9;
function sound(level, before) {
  const release = level < before, now = performance.now();
  if (release && level === 0 && now - eased < 150) return;
  if (release && before === 2) eased = now;
  buzz({ deep: Math.max(level, before) === 2, release });
}

// 1. The trackpad at the top. It plays by itself until you take it.
{
  const scene = $("#play"), pad = makePad($(".pad3d", scene)), desk = makeDesk($(".desk", scene)), say = $("#say");
  // Time, place and pressure. A click brings the window behind to the front. A force click
  // moves a window from its middle: no title bar needed.
  // The window ends where it started, so this can repeat.
  const script = [
    [0, 0.42, 0.29, 0], [1100, 0.42, 0.29, LIGHT], [1500, 0.42, 0.29, 0],
    [2300, 0.8, 0.7, 0], [3300, 0.8, 0.7, DEEP], [3900, 0.86, 0.42, DEEP], [5100, 0.86, 0.42, 0],
    [5700, 0.42, 0.29, 0], [6700, 0.42, 0.29, LIGHT], [7100, 0.42, 0.29, 0],
    [7900, 0.86, 0.42, 0], [8900, 0.86, 0.42, DEEP], [9500, 0.8, 0.7, DEEP], [10700, 0.8, 0.7, 0],
  ];
  const END = 11500, words = ["Touch", "Click", "Force click"];
  let time = 0, x = 0.3, y = 0.3, p = 0, mine = false, down = 0, away = 0, level = 0;
  const goal = { x, y, p: 0 };
  const show = () => { pad.place([[x, y]]); desk.move(x, y); };

  // Only the first automatic cycle gets sound. Start on a fresh press,
  // never on the release of a press that happened before audio was ready.
  let firstCycle = true, autoPress = false;
  function updatePressure() {
    const next = pad.press(p);
    if (next !== null) {
      if (next === 2) desk.grab();
      else desk.drop();
      if (next === 1 && level === 0) desk.raise();
      // Phones that can vibrate let you feel it.
      if (next > level) desk.ring(next === 2);
      if (mine && next > level) navigator.vibrate?.(next === 2 ? 28 : 10);
      if (!mine && level === 0) autoPress = firstCycle && audible();
      if (mine && next === 1 && level === 0 && audio && !muted && !audible()) {
        // The first press may itself unlock audio. Drop it if the browser
        // waits for a later gesture instead of resuming promptly.
        const start = performance.now();
        audio.resume().then(() => {
          if (performance.now() - start < 150) sound(1, 0);
        }).catch(showSound);
      } else if (mine || autoPress) sound(next, level);
      if (!next) autoPress = false;
      level = next;
      say.textContent = words[level];
      say.dataset.level = level;
    }
  }

  // A tap may begin and end between frames. Register it at the press location.
  function press() {
    if (down) return;
    down = 1;
    if (level > 0) { p = 0; updatePressure(); }
    x = goal.x;
    y = goal.y;
    show();
    p = goal.p = LIGHT;
    updatePressure();
  }

  whileVisible(scene, (dt) => {
    if (mine) {
      if (down) { down += dt; goal.p = down > 420 ? DEEP : LIGHT; }
      else if ((away += dt) > 4000 && !paused && !pad.plate.matches(":hover, :focus-visible")) { mine = false; time = 0; desk.reset(); }
    } else if (paused) return;
    else {
      time += dt;
      if (time > END) { firstCycle = false; time = 0; desk.reset(); }
      [, goal.x, goal.y, goal.p] = script.findLast(([t]) => t <= time);
    }
    const near = 1 - Math.exp(-dt / (mine ? 28 : 190));
    x += (goal.x - x) * near;
    y += (goal.y - y) * near;
    p += (goal.p - p) * (1 - Math.exp(-dt / (goal.p > p ? 110 : 45)));
    updatePressure();
    show();
  });
  show();

  const take = () => {
    if (!mine) {
      // Hover can interrupt a scripted press. Reset it without a release sound.
      firstCycle = autoPress = false;
      p = goal.p = 0;
      updatePressure();
      mine = true;
    }
    away = 0;
  };
  const follow = (e) => {
    take();
    goal.x = clamp(e.offsetX / pad.plate.offsetWidth, 0.03, 0.97);
    goal.y = clamp(e.offsetY / pad.plate.offsetHeight, 0.05, 0.95);
  };
  const lift = () => { down = 0; goal.p = 0; away = 0; };
  pad.plate.addEventListener("pointermove", follow);
  pad.plate.addEventListener("pointerdown", (e) => {
    if (e.button) return;
    pad.plate.setPointerCapture(e.pointerId);
    follow(e);
    press();
  });
  for (const type of ["pointerup", "pointercancel", "blur"]) pad.plate.addEventListener(type, lift);
  pad.plate.addEventListener("keyup", (e) => { if (!e.key.startsWith("Arrow")) lift(); });
  pad.plate.addEventListener("contextmenu", (e) => e.preventDefault());
  pad.plate.addEventListener("keydown", (e) => {
    const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!step && e.key !== " " && e.key !== "Enter") return;
    e.preventDefault();
    take();
    if (step) {
      goal.x = clamp(goal.x + step[0] * 0.05, 0.03, 0.97);
      goal.y = clamp(goal.y + step[1] * 0.07, 0.05, 0.95);
    } else press();
  });
}

// 2. Scrolling presses. A click and a force click flood the page from the finger.
{
  const sink = $("#sink"), view = $(".sink-view", sink), pad = makePad($(".pad3d", sink)), gauge = $("#gauge");
  const points = [[0, 0], [0.08, 0], [0.3, 30], [0.46, 52], [0.68, 160], [0.84, 215], [1, 215]];
  pad.place([[0.5, 0.5]]);
  // A link that leads past this scene scrolls over one quiet screen of it, not the whole press.
  // Navigation can stop anywhere, including halfway through the scene.
  // Always restore its height. Keep the destination still if we're past it.
  let passing = false, stop = 0;
  const settle = () => {
    if (!passing) return;
    clearTimeout(stop);
    passing = false;
    const box = sink.getBoundingClientRect(), y = scrollY;
    sink.classList.remove("passing");
    const shift = box.bottom <= 0 ? sink.offsetHeight - box.height : 0;
    // Also cancel any outstanding smooth scroll before manual input takes over.
    scrollTo({ top: y + shift, behavior: "instant" });
    press();
  };
  const wait = () => { clearTimeout(stop); stop = setTimeout(settle, 200); };
  for (const type of ["wheel", "touchmove"]) {
    addEventListener(type, settle, { passive: true });
  }
  addEventListener("keydown", (e) => {
    if (["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(e.key)) settle();
  });
  document.addEventListener("click", (e) => {
    const link = e.target.closest('a[href^="#"]'), target = link && $(link.hash);
    if (!target || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
    if (sink.getBoundingClientRect().top < 0 || !(sink.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING)) return;
    passing = true;
    sink.classList.add("passing");
    wait();
  });
  // Back and forward: the browser knows its place on the full page, so only keep the scene at rest.
  addEventListener("popstate", () => {
    const box = sink.getBoundingClientRect();
    if (box.bottom > 0 && box.top < 0) return;
    passing = true;
    show(0);
    view.dataset.level = 0;
    wait();
  });

  const show = (p) => {
    gauge.textContent = Math.round(p);
    sink.style.setProperty("--weight", Math.round(400 + Math.sqrt(p / 215) * 300));
    return pad.press(p);
  };
  const press = (event) => {
    if (passing) return wait();
    const box = sink.getBoundingClientRect(), at = clamp(-box.top / (box.height - view.offsetHeight), 0, 1);
    const i = Math.max(points.findIndex(([q]) => q >= at), 1), [a, from] = points[i - 1], [b, to] = points[i];
    const p = from + (to - from) * (at - a) / (b - a);
    const finger = pad.fingers[0].getBoundingClientRect(), frame = view.getBoundingClientRect();
    view.style.setProperty("--x", `${finger.x + finger.width / 2 - frame.x}px`);
    view.style.setProperty("--y", `${finger.y + finger.height / 2 - frame.y}px`);
    const before = Number(view.dataset.level), level = show(p);
    if (level === null) return;
    view.dataset.level = level;
    if (box.bottom <= 0 || box.top > 0) return; // a link jumped past
    if (event?.type === "scroll") sound(level, before);
    if (level && !still.matches) {
      const far = level * 5;
      $(".sink-body", view).animate([0, far, -far * 0.7, far * 0.4, 0].map((y) => ({ transform: `translateY(${y}px)` })), 170);
    }
  };
  addEventListener("scroll", press, { passive: true });
  addEventListener("resize", press);
  press();
}

// 3. The actions table plays each action.
{
  const scene = $("#map-scene"), pad = makePad($(".pad3d", scene)), desk = makeDesk($(".desk", scene)), rows = [...document.querySelectorAll(".map tbody tr")];
  const hands = rows.map((row) => [...row.querySelectorAll("circle")].map((dot) => [dot.getAttribute("cx") / 52, dot.getAttribute("cy") / 36]));
  const act = {
    "Left click": () => desk.raise(),
    "Right click": () => desk.el.classList.add("menu-open"),
    "Middle click": () => desk.el.classList.add("new-tab"),
    "Move window": () => desk.grab(),
    Back: () => desk.page(-1),
    Forward: () => desk.page(1),
    "Close window": () => desk.el.classList.add("closed"),
  };
  const wait = (ms) => new Promise((done) => setTimeout(done, ms));
  const buttons = [];
  let run = 0, chosen = false, visible = false;

  async function play(button) {
    const mine = ++run, { hand, kind, name } = button.play;
    // Stops here when another action started.
    const next = async (ms) => { await wait(ms); return mine === run; };
    buttons.forEach((other) => other.setAttribute("aria-pressed", other === button));
    pad.press(0);
    desk.reset();
    desk.move(...(name === "Move window" ? [0.76, 0.7] : [0.25, 0.4]));
    pad.place(hands[hand]);
    if (!await next(650)) return;
    pad.press([0, LIGHT, DEEP][kind]);
    if (kind) desk.ring(kind === 2);
    if (kind && chosen) sound(kind, 0);
    act[name]();
    if (name === "Move window") {
      if (!await next(300)) return;
      desk.move(0.54, 0.5);
      pad.place(hands[hand].map(([x, y]) => [x - 0.12, y - 0.1]));
    }
    if (!await next(900)) return;
    pad.press(0);
    if (kind && chosen) sound(0, kind);
    desk.drop();
    if (!await next(1100)) return;
    if (!chosen && !paused && visible) play(buttons[(buttons.indexOf(button) + 1) % buttons.length]);
  }

  rows.forEach((row, hand) => row.querySelectorAll("td").forEach((cell, kind) => {
    if (!cell.textContent) return;
    const button = document.createElement("button");
    button.type = "button";
    button.play = { hand, kind, name: cell.firstChild.textContent.trim() };
    button.append(...cell.childNodes);
    button.addEventListener("click", () => { chosen = true; play(button); });
    cell.append(button);
    buttons.push(button);
  }));
  pad.place(hands[0]);
  const begin = () => { if (visible && !paused && !chosen) play(buttons[0]); };
  new IntersectionObserver(([entry]) => {
    if (visible === entry.isIntersecting) return;
    visible = entry.isIntersecting;
    begin();
  }, { threshold: 0.4 }).observe(scene);
  document.addEventListener("motion", () => {
    if (paused && !chosen) run++;
    else begin();
  });
}

// 4. The same movement twice: every report as it comes, and filled in between.
{
  const SLOW = 14, REPORT = 1000 / 90, FRAME = 1000 / 240, LOOP = REPORT * 44;
  const path = (t) => { const a = t / LOOP * Math.PI * 2; return [0.5 + 0.36 * Math.sin(a), 0.5 + 0.3 * Math.sin(2 * a)]; };
  // A curve through the reports. It runs one report behind, as in the driver.
  const between = (t) => {
    const n = Math.floor(t / REPORT) - 1, f = t / REPORT - n - 1;
    const [a, b, c, d] = [-1, 0, 1, 2].map((i) => path((n + i) * REPORT));
    return [0, 1].map((k) => 0.5 * (2 * b[k] + (c[k] - a[k]) * f + (2 * a[k] - 5 * b[k] + 4 * c[k] - d[k]) * f * f + (3 * b[k] - a[k] - 3 * c[k] + d[k]) * f ** 3));
  };
  const lanes = [[$("#raw"), REPORT, path], [$("#smooth"), FRAME, between]];
  let time = LOOP * 0.4;
  const draw = () => lanes.forEach(([canvas, every, at]) => {
    const ratio = devicePixelRatio || 1, w = canvas.clientWidth, h = canvas.clientHeight, cr = canvas.getContext("2d");
    if (canvas.width !== Math.round(w * ratio)) { canvas.width = Math.round(w * ratio); canvas.height = Math.round(h * ratio); }
    cr.setTransform(ratio, 0, 0, ratio, 0, 0);
    cr.clearRect(0, 0, w, h);
    const now = Math.floor(time / every), tail = Math.round(LOOP * 0.55 / every);
    cr.fillStyle = getComputedStyle(canvas).color;
    for (let i = tail; i >= 0; i--) {
      const [x, y] = at((now - i) * every);
      cr.globalAlpha = (1 - i / tail) ** 1.5 * 0.8;
      cr.beginPath(); cr.arc(x * w, y * h, 4, 0, 7); cr.fill();
    }
    const [x, y] = at(now * every);
    cr.globalAlpha = 1;
    cr.setTransform(ratio * 1.7, 0, 0, ratio * 1.7, x * w * ratio, y * h * ratio);
    const arrow = new Path2D("M0 0v17l4.6-4.3 3 6.8 3-1.3-3-6.7h6.2z");
    cr.fillStyle = "#1d1d20"; cr.strokeStyle = "#fff"; cr.lineWidth = 1.4; cr.lineJoin = "round";
    cr.stroke(arrow); cr.fill(arrow);
  });
  whileVisible($("#race"), (dt) => { if (!paused) time += dt / SLOW; draw(); });
}

// 5. The open trackpads get their thickness.
for (const [part, depth] of [[".tray", 8], [".engine", 14], [".switch", 14]]) {
  for (const block of document.querySelectorAll(part)) {
    for (let i = 1; i <= depth; i++) block.insertAdjacentHTML("afterbegin", `<i class="side" style="--i:${i}"></i>`);
  }
}

const pauses = document.querySelectorAll(".pause");
const label = () => {
  document.documentElement.classList.toggle("moving", !paused);
  pauses.forEach((button) => { button.textContent = paused ? "Play animations" : "Pause animations"; });
};
function setPaused(value) {
  paused = value;
  label();
  document.dispatchEvent(new Event("motion"));
}
pauses.forEach((button) => button.addEventListener("click", () => setPaused(!paused)));
still.addEventListener("change", () => { if (still.matches) setPaused(true); });
label();
}
