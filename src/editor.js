// The picture of the desk: monitors, LEDs and the capture areas, which can be
// dragged and resized when editing.

const HANDLES = [[0, 0], [0.5, 0], [1, 0], [1, 0.5], [1, 1], [0.5, 1], [0, 1], [0, 0.5]];
const CURSORS = ["nwse-resize", "ns-resize", "nesw-resize", "ew-resize", "nwse-resize", "ns-resize", "nesw-resize", "ew-resize"];
const MIN_SIZE = 16;
const SNAP = 8; // canvas pixels
const GRAB = 8; // how close to an edge starts a resize

export function createEditor(canvas, { onSelect, onChange }) {
  let state = { settings: null, monitors: [], zones: [], colors: [], editing: false };
  let selected = null;
  let drag = null;
  let guides = { x: null, y: null };
  let frame = 0;
  let view = { zoom: 1, offX: 0, offY: 0, minX: 0, minY: 0 };

  const at = (x, y) => [view.offX + (x - view.minX) * view.zoom, view.offY + (y - view.minY) * view.zoom];

  // One entry per path segment that has LEDs: its number, area and whether it was placed by hand.
  function areas() {
    const boxes = new Map();
    for (const z of state.zones) {
      const b = boxes.get(z.segment) ?? { x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity, count: 0 };
      boxes.set(z.segment, { x0: Math.min(b.x0, z.x0), y0: Math.min(b.y0, z.y0), x1: Math.max(b.x1, z.x1), y1: Math.max(b.y1, z.y1), count: b.count + 1 });
    }
    return [...boxes].sort((a, b) => a[0] - b[0]).map(([segment, b]) => {
      const placed = state.settings.areas.find((a) => a.segment === segment);
      const rect = drag?.segment === segment ? drag.rect
        : placed ?? { x: Math.round(b.x0), y: Math.round(b.y0), width: Math.round(b.x1) - Math.round(b.x0), height: Math.round(b.y1) - Math.round(b.y0) };
      return { segment, count: b.count, placed: Boolean(placed), x: rect.x, y: rect.y, width: rect.width, height: rect.height, label: label(segment) };
    });
  }

  // "Display 3 · left": the monitor just inside the segment, and which edge it is.
  function label(segment) {
    const [a, b] = [state.settings.path[segment], state.settings.path[segment + 1]];
    const length = Math.hypot(b.x - a.x, b.y - a.y) || 1;
    const x = (a.x + b.x) / 2 - ((b.y - a.y) / length) * 5;
    const y = (a.y + b.y) / 2 + ((b.x - a.x) / length) * 5;
    const m = state.monitors.find((m) => x >= m.x && x < m.x + m.width && y >= m.y && y < m.y + m.height);
    const side = Math.abs(b.x - a.x) >= Math.abs(b.y - a.y) ? (b.x > a.x ? "top" : "bottom") : (b.y > a.y ? "right" : "left");
    return `${m?.name ?? "Off screen"} · ${side}`;
  }

  // Same spacing rule as the engine: even between pinned points, then reverse and shift.
  function positions() {
    const { path, leds, reverse, offset } = state.settings;
    const distance = [0];
    for (let i = 1; i < path.length; i++) distance.push(distance[i - 1] + Math.hypot(path[i].x - path[i - 1].x, path[i].y - path[i - 1].y));
    const total = distance.at(-1);
    if (!total) return [];
    const marks = [[0, 0], ...path.flatMap((p, i) => (p.led ? [[p.led, distance[i]]] : [])), [leds, total]];
    const out = [];
    for (let led = 0; led < leds; led++) {
      const where = led + 0.5;
      const i = marks.findIndex((m, n) => n > 0 && where <= m[0]);
      const [a, b] = [marks[i - 1], marks[i]];
      const d = a[1] + ((where - a[0]) * (b[1] - a[1])) / (b[0] - a[0]);
      let edge = distance.findIndex((v, n) => n > 0 && d <= v && v > distance[n - 1]);
      if (edge < 0) edge = path.length - 1;
      const t = (d - distance[edge - 1]) / (distance[edge] - distance[edge - 1] || 1);
      out.push([path[edge - 1].x + (path[edge].x - path[edge - 1].x) * t, path[edge - 1].y + (path[edge].y - path[edge - 1].y) * t]);
    }
    if (reverse) out.reverse();
    return out.concat(out.splice(0, offset % leds));
  }

  function fit(width, height) {
    // Frozen while dragging so the picture does not rescale under the pointer.
    if (drag) return;
    const list = areas();
    const xs = [...state.monitors.flatMap((m) => [m.x, m.x + m.width]), ...list.flatMap((a) => [a.x, a.x + a.width]), ...state.settings.path.map((p) => p.x)];
    const ys = [...state.monitors.flatMap((m) => [m.y, m.y + m.height]), ...list.flatMap((a) => [a.y, a.y + a.height]), ...state.settings.path.map((p) => p.y)];
    const minX = Math.min(...xs), minY = Math.min(...ys);
    const spanX = Math.max(...xs) - minX || 1, spanY = Math.max(...ys) - minY || 1;
    const zoom = Math.min((width - 20) / spanX, (height - 20) / spanY);
    view = { zoom, minX, minY, offX: (width - spanX * zoom) / 2, offY: (height - spanY * zoom) / 2 };
  }

  // Redraws once per screen frame, however fast the pointer moves.
  function schedule() {
    frame ||= requestAnimationFrame(() => {
      frame = 0;
      draw();
      onSelect();
    });
  }

  function draw() {
    if (!state.settings) return;
    const ratio = devicePixelRatio;
    const { width, height } = canvas.getBoundingClientRect();
    if (!width) return;
    canvas.width = width * ratio;
    canvas.height = height * ratio;
    const g = canvas.getContext("2d");
    g.scale(ratio, ratio);
    fit(width, height);
    const css = getComputedStyle(document.documentElement);
    const color = (name) => css.getPropertyValue(name);
    const box = (r) => [...at(r.x, r.y), r.width * view.zoom, r.height * view.zoom];

    g.font = "11px 'Segoe UI'";
    for (const m of state.monitors) {
      const off = state.settings.off_monitors.some(([x, y]) => x === m.x && y === m.y);
      const r = box(m);
      g.fillStyle = color("--surface-2");
      if (!off) g.fillRect(...r);
      g.strokeStyle = color("--line-strong");
      g.setLineDash(off ? [4, 4] : []);
      g.strokeRect(...r);
      g.setLineDash([]);
      g.fillStyle = color("--text-3");
      g.textAlign = "center";
      g.fillText(off ? `${m.name} · off` : m.name, r[0] + r[2] / 2, r[1] + r[3] / 2 + 4);
      g.textAlign = "left";
    }

    if (state.editing) drawAreas(g, color, box);

    const dots = positions();
    dots.forEach(([x, y], i) => {
      const c = state.colors[i];
      g.fillStyle = c ? `rgb(${c.join(",")})` : color("--text-3");
      g.beginPath();
      g.arc(...at(x, y), i === 0 ? 5 : 3, 0, Math.PI * 2);
      g.fill();
    });
    if (dots.length) {
      const [x, y] = at(...dots[0]);
      g.fillStyle = color("--text-2");
      g.fillText("LED 1", Math.min(x + 8, width - 34), Math.max(y - 6, 10));
    }
    if (state.editing) drawDrag(g, color, width, height);
  }

  // The selected segment's slices inside its current box, with each LED's colour.
  function slices(area) {
    const own = state.zones.map((z, i) => ({ z, i })).filter(({ z }) => z.segment === area.segment);
    const [a, b] = [state.settings.path[area.segment], state.settings.path[area.segment + 1]];
    const flat = Math.abs(b.x - a.x) >= Math.abs(b.y - a.y);
    own.sort((p, q) => (flat ? p.z.x0 - q.z.x0 : p.z.y0 - q.z.y0));
    // Automatic areas overlap and are not equal cuts, so show the engine's own.
    if (!area.placed && !drag?.moved) return own.map(({ z, i }) => ({ i, x: z.x0, y: z.y0, width: z.x1 - z.x0, height: z.y1 - z.y0 }));
    const size = (flat ? area.width : area.height) / own.length;
    return own.map(({ i }, k) => (flat
      ? { i, x: area.x + size * k, y: area.y, width: size, height: area.height }
      : { i, x: area.x, y: area.y + size * k, width: area.width, height: size }));
  }

  function drawAreas(g, color, box) {
    // The selected one last, so it sits on top.
    for (const a of areas().sort((p, q) => (p.segment === selected) - (q.segment === selected))) {
      const active = a.segment === selected;
      const r = box(a);
      if (active) {
        g.lineWidth = 1;
        g.strokeStyle = color("--line-strong");
        for (const s of slices(a)) {
          const cell = box(s);
          if (state.colors[s.i]) {
            g.fillStyle = `rgba(${state.colors[s.i].join(",")},0.6)`;
            g.fillRect(...cell);
          }
          g.strokeRect(...cell);
        }
      }
      g.strokeStyle = active || a.placed ? color("--accent") : color("--text-3");
      g.lineWidth = active ? 2 : 1;
      g.strokeRect(...r);
      g.lineWidth = 1;
      if (active) {
        g.fillStyle = "#fff";
        g.strokeStyle = color("--accent");
        g.lineWidth = 2;
        for (const [hx, hy] of HANDLES) {
          g.beginPath();
          g.roundRect(r[0] + r[2] * hx - 5, r[1] + r[3] * hy - 5, 10, 10, 3);
          g.fill();
          g.stroke();
        }
        g.lineWidth = 1;
      }
    }
  }

  // Dashed lines where an edge has snapped, and the size while dragging.
  function drawDrag(g, color, width, height) {
    if (!drag?.moved || drag.done) return;
    g.strokeStyle = color("--accent");
    g.setLineDash([5, 4]);
    g.beginPath();
    if (guides.x !== null) {
      const [x] = at(guides.x, 0);
      g.moveTo(x, 0);
      g.lineTo(x, height);
    }
    if (guides.y !== null) {
      const [, y] = at(0, guides.y);
      g.moveTo(0, y);
      g.lineTo(width, y);
    }
    g.stroke();
    g.setLineDash([]);
    const r = drag.rect;
    const text = `${Math.round(r.width)} × ${Math.round(r.height)}`;
    const [x, y] = at(r.x + r.width / 2, r.y);
    const w = g.measureText(text).width + 12;
    const left = Math.max(2, Math.min(x - w / 2, width - w - 2)), top = Math.max(2, y - 24);
    g.fillStyle = color("--accent");
    g.beginPath();
    g.roundRect(left, top, w, 18, 6);
    g.fill();
    g.fillStyle = color("--on-accent");
    g.fillText(text, left + 6, top + 13);
  }

  // What is under the pointer. `edge` is [hx, hy]: 0 or 1 drags that side, 0.5 leaves it.
  // [0.5, 0.5] moves the box. Edges can be grabbed anywhere along their length.
  function hit(px, py) {
    const found = [];
    for (const area of areas()) {
      const [x, y] = at(area.x, area.y);
      const [w, h] = [area.width * view.zoom, area.height * view.zoom];
      if (px < x - GRAB || px > x + w + GRAB || py < y - GRAB || py > y + h + GRAB) continue;
      // Thin boxes keep a middle to move them by.
      const inX = Math.min(GRAB, w / 4), inY = Math.min(GRAB, h / 4);
      const hx = px <= x + inX ? 0 : px >= x + w - inX ? 1 : 0.5;
      const hy = py <= y + inY ? 0 : py >= y + h - inY ? 1 : 0.5;
      found.push({ area, edge: [hx, hy] });
    }
    found.sort((a, b) => a.area.width * a.area.height - b.area.width * b.area.height);
    return found.find((f) => f.area.segment === selected) ?? found[0] ?? null;
  }

  function cursorFor([hx, hy]) {
    if (hx === 0.5 && hy === 0.5) return "move";
    return CURSORS[HANDLES.findIndex(([x, y]) => x === hx && y === hy)];
  }

  // Snap lines, strongest first: monitor edges and middles, then the other areas' edges.
  function targets(axis) {
    const size = axis === "x" ? "width" : "height";
    return [
      state.monitors.flatMap((m) => [m[axis], m[axis] + m[size] / 2, m[axis] + m[size]]),
      areas().filter((a) => a.segment !== drag.segment).flatMap((a) => [a[axis], a[axis] + a[size]]),
    ];
  }

  // The closest line to any of the moving edges, as the shift that reaches it.
  function snap(edges, axis, free) {
    let best = { shift: 0, line: null, distance: SNAP / view.zoom };
    for (const lines of free ? [] : targets(axis)) {
      for (const line of lines) {
        for (const edge of edges) {
          if (Math.abs(line - edge) <= best.distance) best = { shift: line - edge, line, distance: Math.abs(line - edge) };
        }
      }
      if (best.line !== null) break;
    }
    return best;
  }

  function dragged(dx, dy, free) {
    const { start, edge: [hx, hy] } = drag;
    let [x0, y0, x1, y1] = [start.x, start.y, start.x + start.width, start.y + start.height];
    if (hx === 0.5 && hy === 0.5) {
      const sx = snap([x0 + dx, x1 + dx], "x", free), sy = snap([y0 + dy, y1 + dy], "y", free);
      guides = { x: sx.line, y: sy.line };
      return { x: Math.round(x0 + dx + sx.shift), y: Math.round(y0 + dy + sy.shift), width: start.width, height: start.height };
    }
    guides = { x: null, y: null };
    const move = (value, delta, axis) => {
      const s = snap([value + delta], axis, free);
      guides[axis] = s.line;
      return Math.round(value + delta + s.shift);
    };
    if (hx === 0) x0 = Math.min(move(x0, dx, "x"), x1 - MIN_SIZE);
    if (hx === 1) x1 = Math.max(move(x1, dx, "x"), x0 + MIN_SIZE);
    if (hy === 0) y0 = Math.min(move(y0, dy, "y"), y1 - MIN_SIZE);
    if (hy === 1) y1 = Math.max(move(y1, dy, "y"), y0 + MIN_SIZE);
    return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
  }

  function select(segment) {
    selected = segment;
    draw();
    onSelect();
  }

  const point = (e) => [e.offsetX, e.offsetY];

  canvas.addEventListener("pointerdown", (e) => {
    if (!state.editing || e.button !== 0) return;
    canvas.focus();
    const [px, py] = point(e);
    const found = hit(px, py);
    select(found?.area.segment ?? null);
    if (!found) return;
    const { x, y, width, height } = found.area;
    const start = { x, y, width, height };
    drag = { segment: found.area.segment, edge: found.edge, start, rect: start, from: [px, py], moved: false, done: false };
    guides = { x: null, y: null };
    canvas.setPointerCapture(e.pointerId);
  });

  canvas.addEventListener("pointermove", (e) => {
    if (!state.editing) return;
    const [px, py] = point(e);
    if (!drag || drag.done) {
      const found = hit(px, py);
      canvas.style.cursor = found ? cursorFor(found.edge) : "default";
      return;
    }
    const [dx, dy] = [px - drag.from[0], py - drag.from[1]];
    drag.moved ||= Math.hypot(dx, dy) > 2;
    if (!drag.moved) return;
    drag.rect = dragged(dx / view.zoom, dy / view.zoom, e.altKey);
    schedule();
  });

  const finish = async () => {
    if (!drag || drag.done) return;
    const mine = drag;
    mine.done = true;
    // Keeps showing the new box until it is saved; a newer drag may start meanwhile.
    if (mine.moved) await onChange(mine.segment, mine.rect);
    if (drag === mine) drag = null;
    draw();
    onSelect();
  };
  canvas.addEventListener("pointerup", finish);
  canvas.addEventListener("pointercancel", () => { drag = null; draw(); onSelect(); });
  canvas.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || !drag || drag.done) return;
    drag = null;
    draw();
    onSelect();
  });

  // Arrows move the selected area by 1 pixel (10 with Ctrl); Shift resizes instead.
  canvas.addEventListener("keydown", (e) => {
    const arrows = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const area = areas().find((a) => a.segment === selected);
    if (!state.editing || !area || !arrows[e.key]) return;
    e.preventDefault();
    const step = e.ctrlKey ? 10 : 1;
    const [dx, dy] = arrows[e.key].map((v) => v * step);
    const { x, y, width, height } = area;
    onChange(area.segment, e.shiftKey
      ? { x, y, width: Math.max(MIN_SIZE, width + dx), height: Math.max(MIN_SIZE, height + dy) }
      : { x: x + dx, y: y + dy, width, height }, `nudge${area.segment}`);
  });

  new ResizeObserver(draw).observe(canvas);

  return {
    update(next) { state = { ...state, ...next }; draw(); },
    areas: () => (state.settings ? areas() : []),
    selected: () => selected,
    select,
  };
}
