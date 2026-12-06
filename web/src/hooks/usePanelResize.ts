import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { LS, getBool, getNumber, setBool, setNumber } from "../preferences/storage";
import { clamp } from "../utils/util";

// What a collapsed pane keeps, never zero — a pane with no edge left on screen has no way back.
export const RAIL_WIDTH = 28;

function columns(left: number, right: number): string {
  return `${left}px 6px 1fr 6px ${right}px`;
}

// A drag writes grid-template-columns straight to the DOM (a per-mousemove setState would re-render every mounted
// diff) and commits the width on release. A collapsed pane keeps its stored width, so reopening restores it.
const endpointKeys = {
  leftWidth: "reviewizard.endpoints.leftWidth",
  rightWidth: "reviewizard.endpoints.rightWidth",
  leftOpen: "reviewizard.endpoints.leftOpen",
  rightOpen: "reviewizard.endpoints.rightOpen",
};

export function usePanelResize(view: "review" | "endpoints" = "review") {
  const keys = view === "endpoints" ? endpointKeys : LS;
  const [leftW, setLeftW] = useState(() => getNumber(keys.leftWidth, 260));
  const [rightW, setRightW] = useState(() => getNumber(keys.rightWidth, 380));
  const [leftOpen, setLeftOpen] = useState(() => getBool(keys.leftOpen, true));
  const [rightOpen, setRightOpen] = useState(() => getBool(keys.rightOpen, true));
  const mainRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setNumber(keys.leftWidth, leftW);
  }, [keys, leftW]);
  useEffect(() => {
    setNumber(keys.rightWidth, rightW);
  }, [keys, rightW]);
  useEffect(() => {
    setBool(keys.leftOpen, leftOpen);
  }, [keys, leftOpen]);
  useEffect(() => {
    setBool(keys.rightOpen, rightOpen);
  }, [keys, rightOpen]);

  const gridTemplateColumns = columns(leftOpen ? leftW : RAIL_WIDTH, rightOpen ? rightW : RAIL_WIDTH);

  function startResize(e: ReactMouseEvent, side: "left" | "right") {
    e.preventDefault();
    const startX = e.clientX;
    const startLeft = leftW;
    const startRight = rightW;
    let finalLeft = startLeft;
    let finalRight = startRight;
    const onMove = (ev: MouseEvent) => {
      const dx = ev.clientX - startX;
      if (side === "left") finalLeft = clamp(startLeft + dx, 160, 560);
      else finalRight = clamp(startRight - dx, 220, 640);
      if (mainRef.current) {
        // A collapsed pane holds the rail width whatever its stored width is; the other resizer stays draggable.
        mainRef.current.style.gridTemplateColumns = columns(
          leftOpen ? finalLeft : RAIL_WIDTH,
          rightOpen ? finalRight : RAIL_WIDTH
        );
      }
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      document.body.style.userSelect = "";
      document.body.style.cursor = "";
      setLeftW(finalLeft);
      setRightW(finalRight);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    document.body.style.userSelect = "none";
    document.body.style.cursor = "col-resize";
  }

  function onResizeKey(e: ReactKeyboardEvent, side: "left" | "right") {
    const step = e.shiftKey ? 40 : 12;
    let delta = 0;
    if (e.key === "ArrowLeft") delta = -step;
    else if (e.key === "ArrowRight") delta = step;
    else return;
    e.preventDefault();
    if (side === "left") setLeftW((w) => clamp(w + delta, 160, 560));
    else setRightW((w) => clamp(w - delta, 220, 640));
  }

  return {
    leftW,
    rightW,
    leftOpen,
    rightOpen,
    toggleLeft: () => setLeftOpen((v) => !v),
    toggleRight: () => setRightOpen((v) => !v),
    gridTemplateColumns,
    mainRef,
    startResize,
    onResizeKey,
  };
}
