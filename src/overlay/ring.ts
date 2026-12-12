import { BANDS, type Cell, DOTS, GRID, SIGNS } from "../pixels";

/** What the ring shows (DESIGN.md §3.1). "found" is the note before the song card. */
export type Look = "listening" | "music" | "identifying" | "found" | "paused" | "resume";

const CREAM = "#fff6df";
const FAINT = "rgba(255, 246, 223, 0.35)";
const SHADOW = "rgba(30, 26, 23, 0.4)";
/** Cells in a second: the orange cell of "listening", and the chase of "identifying". */
const WALK = 5;
const CHASE = 22;

const COUNT = SIGNS.ring.length;
const SIGN: Record<Look, Cell[]> = {
  listening: SIGNS.ring,
  music: SIGNS.ring,
  identifying: SIGNS.ring,
  found: SIGNS.note,
  paused: SIGNS.pause,
  resume: SIGNS.play,
};
/** A cell leaves up to 0.21 s after the first one and travels for 0.3 s. */
const DELAY = 0.035;
const TRAVEL = 0.3;
const MOVED = 6 * DELAY + TRAVEL;

/**
 * Draws the ring on a canvas. The same 28 cells make each sign, and they travel from one to the
 * next. It draws only when a pixel can change: Tune runs all day, so a still ring costs nothing.
 */
export class Ring {
  private g: CanvasRenderingContext2D;
  private calm = matchMedia("(prefers-reduced-motion: reduce)");
  private look: Look = "listening";
  private now = SIGNS.ring.map(([x, y]): Cell => [x, y]);
  private from = this.now;
  /** Seconds since the last change of sign. */
  private since = MOVED;
  private clock = 0;
  /** How much of the dot and of the fire colours shows, 0 to 1. */
  private dot = 0;
  private fire = 0;
  private level = 0;
  private last = performance.now();
  private frame = 0;
  private timer = 0;

  constructor(canvas: HTMLCanvasElement) {
    // Each cell is 2 x 2 canvas pixels, so the dot can be finer.
    canvas.width = canvas.height = GRID * 2;
    this.g = canvas.getContext("2d")!;
    this.draw();
  }

  show(look: Look) {
    if (look === this.look) return;
    this.advance();
    if (SIGN[look] !== SIGN[this.look]) {
      this.from = this.now.map(([x, y]) => [x, y]);
      this.since = 0;
    }
    this.look = look;
    this.draw();
  }

  /** The loudness of the music, 0 to 3. */
  setLevel(level: number) {
    this.level = level;
    if (this.look === "music") this.draw();
  }

  stop() {
    cancelAnimationFrame(this.frame);
    clearTimeout(this.timer);
  }

  /** Moves the time on to now. */
  private advance() {
    const now = performance.now();
    const passed = (now - this.last) / 1000;
    this.last = now;
    const calm = this.calm.matches;
    this.since += calm ? MOVED : passed;
    if (!calm) this.clock += passed;
    const go = (from: number, to: number, speed: number) =>
      calm ? to : from + Math.max(-speed * passed, Math.min(speed * passed, to - from));
    this.dot = go(this.dot, this.dotGoal(), this.look === "music" ? 3 : 7);
    this.fire = go(this.fire, this.fireGoal(), 3.5);
  }

  /** The dot waits until the ring is whole again. */
  private dotGoal() {
    return this.look === "music" && this.since > 0.45 ? 1 : 0;
  }

  private fireGoal() {
    return this.look === "music" || this.look === "found" ? 1 : 0;
  }

  private draw() {
    this.stop();
    this.advance();
    this.paint();
    if (this.calm.matches) return;
    const next = () => this.draw();
    if (this.since < MOVED || this.dot !== this.dotGoal() || this.fire !== this.fireGoal()) {
      this.frame = requestAnimationFrame(next);
    } else if (this.look === "listening" || this.look === "identifying") {
      const pace = this.look === "listening" ? WALK : CHASE;
      const left = 1 - ((this.clock * pace) % 1);
      this.timer = window.setTimeout(next, (left / pace) * 1000 + 1);
    }
  }

  private colour(i: number, y: number) {
    if (this.look === "identifying") {
      const behind = ((Math.floor(this.clock * CHASE) % COUNT) - i + COUNT) % COUNT;
      return behind < 15 ? BANDS[Math.floor(behind / 3)] : FAINT;
    }
    if (this.look === "listening" && i === Math.floor(this.clock * WALK) % COUNT) return BANDS[2];
    return i / COUNT < this.fire ? BANDS[Math.floor(y / 3)] : CREAM;
  }

  private paint() {
    const { g } = this;
    // Cells leave one after the other and land on the grid.
    SIGN[this.look].forEach((to, i) => {
      const k = Math.min(1, Math.max(0, (this.since - ((i * 5) % 7) * DELAY) / TRAVEL));
      const eased = k * k * (3 - 2 * k);
      const at = (axis: 0 | 1) =>
        Math.round(this.from[i][axis] + (to[axis] - this.from[i][axis]) * eased);
      this.now[i] = [at(0), at(1)];
    });
    // Two cells can share a place. The last one is on top.
    const top = new Map(this.now.map(([x, y], i) => [x + y * GRID, this.colour(i, y)]));
    const square = (place: number, shift: number, fill: string | null) => {
      const x = (place % GRID) * 2 + shift;
      const y = Math.floor(place / GRID) * 2 + shift;
      if (fill) g.fillStyle = fill;
      if (fill) g.fillRect(x, y, 2, 2);
      else g.clearRect(x, y, 2, 2);
    };

    g.clearRect(0, 0, GRID * 2, GRID * 2);
    // A shadow keeps the ring readable on a bright picture. It is see-through, so it must not
    // lie under a cell that is see-through too.
    for (const place of top.keys()) square(place, 2, SHADOW);
    for (const place of top.keys()) square(place, 0, null);
    if (this.dot > 0) {
      const level = this.calm.matches ? 0 : this.level;
      const dot = DOTS[Math.round(level * this.dot)];
      g.fillStyle = SHADOW;
      for (const [x, y] of dot) g.fillRect(x + 1, y + 1, 1, 1);
      for (const [x, y] of dot) g.clearRect(x, y, 1, 1);
      g.fillStyle = BANDS[3 - level];
      for (const [x, y] of dot) g.fillRect(x, y, 1, 1);
    }
    for (const [place, fill] of top) square(place, 0, fill);
  }
}
