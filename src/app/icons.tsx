import { useEffect, useRef } from "react";
import { BANDS, type Cell, DOTS, drawing, path, ROUND, SIGNS } from "../pixels";

/** Pixel icons. Each takes the text colour. */
function Icon({ cells, box, className }: { cells: Cell[]; box: string; className?: string }) {
  return (
    <svg className={`icon${className ? ` ${className}` : ""}`} viewBox={box} aria-hidden="true">
      <path d={path(cells)} fill="currentColor" />
    </svg>
  );
}

const HEART = drawing(
  "..##.##..",
  ".#######.",
  "#########",
  "#########",
  ".#######.",
  "..#####..",
  "...###...",
  "....#....",
);
// The shape says "no favourite" too, not only the colour.
const HEART_OFF = drawing(
  "..##.##..",
  ".#..#..#.",
  "#.......#",
  "#.......#",
  ".#.....#.",
  "..#...#..",
  "...#.#...",
  "....#....",
);
export const Heart = ({ on }: { on: boolean }) => (
  <Icon cells={on ? HEART : HEART_OFF} box="0 0 9 8" />
);

const SEARCH = drawing(
  ".####....",
  "#....#...",
  "#....#...",
  "#....#...",
  "#....#...",
  ".#####...",
  ".....##..",
  "......##.",
  ".......##",
);
export const Search = () => <Icon cells={SEARCH} box="0 0 9 9" />;

const EYE = drawing(
  "...#####...",
  ".##.....##.",
  "#...###...#",
  "#...###...#",
  "#...###...#",
  ".##.....##.",
  "...#####...",
);
const EYE_OFF = drawing(
  ".#.#####...",
  "..#.....##.",
  "#..#.##...#",
  "#...#.#...#",
  "#...##.#..#",
  ".##.....#..",
  "...#####.#.",
);
export const Eye = ({ open }: { open: boolean }) => (
  <Icon cells={open ? EYE : EYE_OFF} box="0 0 11 7" />
);

const SPEAKER = drawing(
  "....#......",
  "...##...#..",
  "..###....#.",
  "#####.#..#.",
  "#####..#.#.",
  "#####..#.#.",
  "#####.#..#.",
  "..###....#.",
  "...##...#..",
  "....#......",
);
export const Speaker = () => <Icon cells={SPEAKER} box="0 -0.5 11 11" />;

const WAVES = drawing(
  "....#......",
  "....#...#..",
  "..#.#...#..",
  "..#.#.#.#..",
  "#.#.#.#.#.#",
  "#.#.#.#.#.#",
  "..#.#.#.#..",
  "..#.#...#..",
  "....#...#..",
  "....#......",
);
export const Waves = () => <Icon cells={WAVES} box="0 -0.5 11 11" />;

const HANDS = drawing(...Array(5).fill(""), ".......#", ".......#", ".......###");
export const Clock = () => <Icon cells={[...ROUND, ...HANDS]} box="2 2 11 11" />;

export const Note = () => <Icon cells={SIGNS.note} box="2 2 11 11" />;

/** The ring in its fire colours, with the dot: Tune's sign. */
export const TuneRing = () => (
  <svg className="icon" viewBox="2 2 11 11" aria-hidden="true">
    {BANDS.map((colour, i) => (
      <path key={colour} d={path(ROUND.filter(([, y]) => Math.floor(y / 3) === i))} fill={colour} />
    ))}
    <path d={path(DOTS[2])} fill={BANDS[1]} transform="scale(0.5)" />
  </svg>
);

const STOP = drawing(...Array(6).fill(""), "......###", "......###", "......###");

/** The clip control: a play sign, or a stop sign in a ring that fills up while the clip plays.
 * It reads the position each frame and colours its own cells, so the list does not render
 * again while a clip plays. */
export function Clip({ progress }: { progress: (() => number) | null }) {
  const ring = useRef<SVGGElement>(null);
  useEffect(() => {
    if (!progress) return;
    let frame = 0;
    const draw = () => {
      const done = progress() * ROUND.length;
      [...(ring.current?.children ?? [])].forEach((cell, i) =>
        cell.classList.toggle("done", i < done),
      );
      frame = requestAnimationFrame(draw);
    };
    draw();
    return () => cancelAnimationFrame(frame);
  }, [progress]);
  if (!progress) return <Icon cells={SIGNS.play} box="2 2 11 11" />;
  return (
    <svg className="icon" viewBox="2 2 11 11" aria-hidden="true">
      <g ref={ring}>
        {ROUND.map((cell) => (
          <path key={`${cell}`} d={path([cell])} fill={BANDS[Math.floor(cell[1] / 3)]} />
        ))}
      </g>
      <path d={path(STOP)} fill="currentColor" />
    </svg>
  );
}
