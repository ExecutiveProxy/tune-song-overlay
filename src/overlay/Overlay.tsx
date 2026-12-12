import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type Look, Ring } from "./ring";

type State = "listening" | "music" | "identifying" | "paused";
type Track = {
  key: string;
  title: string;
  artist: string;
  favourite: boolean;
  /** Tune found the song now. If not, the user asked to see the card again. */
  found: boolean;
};
/** The settings that the overlay uses (DESIGN.md §3.6). */
type Settings = { card_secs: number; corner: string };
/** The ring, the ring as a note for a found song, or the song card. */
type View = "ring" | "note" | "card";

/** How long the note shows before the card opens, in ms. */
const NOTE = 1100;
/** How long the button stays after a click on the ring, in ms. */
const LINGER = 4000;

const LABELS: Record<State, string> = {
  listening: "Tune is listening. Pause",
  music: "Music detected. Pause",
  identifying: "Identifying song. Pause",
  paused: "Tune is paused. Resume",
};

/** An element's box in the window at its full size, also while it slides or opens. */
function box(el: HTMLElement) {
  const parent = el.offsetParent!.getBoundingClientRect();
  const [left, top] = [parent.left + el.offsetLeft, parent.top + el.offsetTop];
  return [left, top, left + el.offsetWidth, top + el.offsetHeight];
}

export function Overlay() {
  const [state, setState] = useState<State>("listening");
  const [track, setTrack] = useState<Track | null>(null);
  const [favourite, setFavourite] = useState(false);
  const [view, setView] = useState<View>("ring");
  // The box under the cursor: the ring (0) or its button (1). While the card shows, the card (0).
  const [hover, setHover] = useState<number | null>(null);
  // Each click on the ring counts, so a new one starts the time of the button again.
  const [clicks, setClicks] = useState(0);
  const [linger, setLinger] = useState(false);
  // The cursor is still on the ring after a click. The play sign shows only after it came back.
  const [clicked, setClicked] = useState(false);
  const [pop, setPop] = useState(false);
  const [corner, setCorner] = useState("bottom-right");
  const canvas = useRef<HTMLCanvasElement>(null);
  const ring = useRef<Ring>(null);
  const pause = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLButtonElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const bar = useRef<HTMLDivElement>(null);
  // The timer reads these on each frame, so a change doesn't restart it.
  const hovering = useRef(false);
  // How long the card stays, in ms. The time doesn't run while hovered.
  const hold = useRef(6000);

  const open = view !== "card" && (hover !== null || linger);

  useEffect(() => {
    const drawn = (ring.current = new Ring(canvas.current!));
    return () => drawn.stop();
  }, []);

  useEffect(() => {
    const use = (settings: Settings) => {
      hold.current = settings.card_secs * 1000;
      setCorner(settings.corner);
      // The CSS puts the ring and the card in this corner.
      document.documentElement.dataset.corner = settings.corner;
    };
    void invoke<Settings>("get_settings").then(use);
    const listeners = [
      listen<Settings>("settings-changed", (e) => use(e.payload)),
      listen<State>("state-changed", (e) => {
        setState(e.payload);
        if (e.payload === "paused") setView("ring");
      }),
      listen<number>("level-changed", (e) => ring.current?.setLevel(e.payload)),
      listen<Track>("track-identified", (e) => {
        setTrack(e.payload);
        setFavourite(e.payload.favourite);
        // A card that is open changes its text at once.
        setView((view) => (e.payload.found && view !== "card" ? "note" : "card"));
      }),
      // The window is click-through unless the cursor is over a box, so the webview gets no
      // reliable mouseleave. Rust watches the cursor and tells us.
      listen<number | null>("overlay-hover", (e) => {
        hovering.current = e.payload !== null;
        setHover(e.payload);
        setClicked(false);
      }),
    ];
    const noMenu = (e: Event) => e.preventDefault();
    addEventListener("contextmenu", noMenu);
    return () => {
      listeners.forEach((l) => void l.then((unlisten) => unlisten()));
      removeEventListener("contextmenu", noMenu);
    };
  }, []);

  useEffect(() => {
    let look: Look = state;
    if (view !== "ring") look = "found";
    else if (state === "paused" && hover === 0 && !clicked) look = "resume";
    ring.current?.show(look);
  }, [state, view, hover, clicked]);

  // Tell Rust which boxes take clicks. The button's box is there only while the button shows,
  // and it reaches to the ring, so the cursor can cross the gap.
  useEffect(() => {
    let boxes: number[][] = [];
    if (view === "card" && card.current) {
      boxes = [box(card.current)];
    } else if (pause.current && menu.current) {
      boxes = [box(pause.current)];
      if (open) {
        const [left, top, right, bottom] = box(menu.current);
        const [ringLeft, , ringRight] = boxes[0];
        boxes.push([
          left < ringLeft ? left : ringRight,
          top,
          left < ringLeft ? ringLeft : right,
          bottom,
        ]);
      }
    }
    void invoke("set_boxes", { boxes });
  }, [view, track, corner, open]);

  useEffect(() => {
    if (view !== "note") return;
    const timer = setTimeout(() => setView("card"), NOTE);
    return () => clearTimeout(timer);
  }, [view, track]);

  useEffect(() => {
    if (!linger) return;
    const timer = setTimeout(() => setLinger(false), LINGER);
    return () => clearTimeout(timer);
  }, [linger, clicks]);

  // The countdown. A new track starts it again.
  useEffect(() => {
    if (view !== "card") return;
    const total = hold.current;
    let remain = total;
    let last = 0;
    let frame = requestAnimationFrame(function tick(now) {
      if (last && !hovering.current) remain -= now - last;
      last = now;
      const gone = 100 * (1 - Math.max(0, remain / total));
      if (bar.current) bar.current.style.clipPath = `inset(0 ${gone}% 0 0)`;
      if (remain <= 0) setView("ring");
      else frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [view, track]);

  function toggle() {
    setClicked(true);
    setLinger(true);
    setClicks((n) => n + 1);
    void invoke("toggle_pause");
  }

  async function heart() {
    if (!track) return;
    setFavourite(await invoke<boolean>("toggle_favourite", { key: track.key }));
    setPop(true);
    setTimeout(() => setPop(false), 160);
  }

  return (
    <>
      <div className={`zone${view === "card" ? " away" : ""}${open ? " open" : ""}`}>
        <button className="ring" ref={pause} aria-label={LABELS[state]} onClick={toggle}>
          <canvas ref={canvas} />
        </button>
        <button
          className={`menu${hover === 1 ? " hover" : ""}`}
          ref={menu}
          aria-label="Open Tune"
          onClick={() => void invoke("open_app")}
        >
          <svg viewBox="0 0 11 11" aria-hidden="true">
            <path d="M2 2h7v1H2zM2 5h7v1H2zM2 8h7v1H2z" />
          </svg>
        </button>
      </div>
      {/* The whole card is the heart's click target (DESIGN.md §3.2). */}
      <div
        className={`card${view === "card" ? " show" : ""}`}
        ref={card}
        aria-live="polite"
        onClick={heart}
      >
        <div className="text">
          <div className="t">{track?.title}</div>
          <div className="a">{track?.artist}</div>
        </div>
        <button
          className={`heart${pop ? " pop" : ""}`}
          aria-pressed={favourite}
          aria-label={favourite ? "Remove from Favourites" : "Add to Favourites"}
        >
          <svg viewBox="0 0 9 8" aria-hidden="true">
            <path d="M1 1h1V0h2v1h1V0h2v1h1v1h1v2H8v1H7v1H6v1H5v1H4V7H3V6H2V5H1V4H0V2h1z" />
          </svg>
        </button>
        <div className="bar" ref={bar} />
      </div>
    </>
  );
}
