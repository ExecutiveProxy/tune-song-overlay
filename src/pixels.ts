/** The pixel shapes and colours that the overlay and the app window share.
 * docs/pixel-ring.html is the reference. */

export type Cell = [x: number, y: number];

/** The ring and the signs sit on a grid of 15 x 15 cells. */
export const GRID = 15;
const MIDDLE = 7;
/** Yellow at the top to red at the bottom. */
export const BANDS = ["#ffd800", "#ffaf00", "#ff8205", "#fa500f", "#e10500"];

const cells = (w: number, h: number, left = 0, top = 0) =>
  Array.from({ length: w * h }, (_, i): Cell => [left + (i % w), top + Math.floor(i / w)]);
/** The angle round the middle: 0 is the top, then clockwise. */
const turn = ([x, y]: Cell) =>
  (Math.atan2(y - MIDDLE, x - MIDDLE) + Math.PI * 2.5) % (Math.PI * 2);
/** The cells in order round the middle. */
const sign = (...parts: Cell[][]) => parts.flat().sort((a, b) => turn(a) - turn(b));

/** The ring, from the top and then clockwise. */
export const ROUND = sign(
  cells(GRID, GRID).filter(([x, y]) =>
    [16, 17, 18, 20].includes((x - MIDDLE) ** 2 + (y - MIDDLE) ** 2),
  ),
);
/** The overlay's signs. Each has exactly 28 cells, so a cell takes a short way to the next. */
export const SIGNS = {
  // The four cells at the top, right, bottom and left are there twice, to make 28.
  ring: sign(
    ROUND,
    ROUND.filter(([x, y]) => x === MIDDLE || y === MIDDLE),
  ),
  pause: sign(cells(2, 7, 4, 4), cells(2, 7, 9, 4)),
  // Each row is one cell longer or shorter than the last, so the sides are straight. The
  // three corners are there twice, to make 28.
  play: sign(
    ...[1, 2, 3, 4, 5, 4, 3, 2, 1].map((w, i) => cells(w, 1, 5, 3 + i)),
    [
      [5, 3],
      [9, 7],
      [5, 11],
    ],
  ),
  note: sign(
    cells(6, 2, 5, 3),
    cells(1, 4, 5, 5),
    cells(1, 4, 10, 5),
    cells(2, 2, 4, 9),
    cells(2, 2, 9, 9),
  ),
};
/** The dot in its four sizes. Its cells are half as large: the grid is 30 x 30. */
export const DOTS = [1, 1.6, 2.2, 2.6].map((radius) =>
  cells(8, 8, 11, 11).filter(([x, y]) => Math.hypot(x - 14.5, y - 14.5) <= radius),
);

/** The cells of a drawing in text: each `#` is one. */
export const drawing = (...rows: string[]) =>
  rows.flatMap((row, y) => [...row].flatMap((c, x): Cell[] => (c === "#" ? [[x, y]] : [])));

/** The cells as one SVG path. */
export const path = (list: Cell[]) => list.map(([x, y]) => `M${x} ${y}h1v1h-1z`).join("");
