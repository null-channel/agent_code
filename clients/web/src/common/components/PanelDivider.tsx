// A split-pane boundary. Preview sizes directly on the layout during a drag so the
// transcript doesn't re-render on every pointer move. Save the percentage on release.
import { type PointerEvent, useLayoutEffect, useRef, useState } from "react";
import type { PanelSize } from "../../app/layout";
import { useApp } from "../hooks/app";
import { cx } from "./cx";

interface DividerProps {
  readonly panel: PanelSize;
  readonly controls: string;
  readonly label: string;
  /** The edge of the controlled pane on which the handle sits. */
  readonly edge: "left" | "right" | "top";
  readonly minPx: number;
  readonly maxPercent: number;
  readonly className?: string;
  /** A shared ancestor when another element (such as the tab bar) needs the same size. */
  readonly scope?: string;
}

export function PanelDivider({
  panel,
  controls,
  label,
  edge,
  minPx,
  maxPercent,
  className,
  scope,
}: DividerProps) {
  const { layout } = useApp();
  const drag = useRef<{ id: number; start: number; pixels: number; percent: number | null } | null>(
    null,
  );
  const vertical = edge !== "top";
  const dimension = vertical ? "width" : "height";
  const sign = edge === "right" ? 1 : -1;
  const variable = `--panel-${panel}`;
  const [metrics, setMetrics] = useState({ pixels: 0, maximum: 0 });

  useLayoutEffect(() => {
    const target = document.getElementById(controls);
    const container = target?.parentElement;
    const owner = scope ? target?.closest<HTMLElement>(scope) : target;
    if (!target || !container || !owner) return;
    const saved = layout.panelSize(panel);
    if (saved !== null) owner.style.setProperty(variable, sizeValue(saved, minPx, maxPercent));
    target.toggleAttribute("data-resized", saved !== null);
    const measure = () =>
      setMetrics({
        pixels: Math.round(target.getBoundingClientRect()[dimension]),
        maximum: Math.round((contentSize(container, vertical) * maxPercent) / 100),
      });
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(target);
    observer?.observe(container);
    return () => {
      observer?.disconnect();
      owner.style.removeProperty(variable);
      target.removeAttribute("data-resized");
      drag.current = null;
    };
  }, [controls, dimension, layout, maxPercent, minPx, panel, scope, variable, vertical]);

  const change = (pixels: number | null, save: boolean) => {
    const target = document.getElementById(controls);
    const container = target?.parentElement;
    const owner = scope ? target?.closest<HTMLElement>(scope) : target;
    if (!container || !owner) return;
    let percent: number | null = null;
    if (pixels === null) owner.style.removeProperty(variable);
    else {
      const total = contentSize(container, vertical);
      if (total <= 0) return;
      percent = Math.min(maxPercent, (Math.max(minPx, pixels) / total) * 100);
      owner.style.setProperty(variable, sizeValue(percent, minPx, maxPercent));
    }
    target?.toggleAttribute("data-resized", percent !== null);
    if (drag.current) drag.current.percent = percent;
    if (save) layout.setPanelSize(panel, percent);
  };
  const coordinate = (e: PointerEvent) => (vertical ? e.clientX : e.clientY);
  const finish = (e: PointerEvent<HTMLDivElement>) => {
    const active = drag.current;
    if (active?.id !== e.pointerId) return;
    drag.current = null;
    layout.setPanelSize(panel, active.percent);
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: this is a keyboard-adjustable window splitter.
    <div
      role="separator"
      aria-label={label}
      aria-controls={controls}
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-valuemin={Math.min(minPx, metrics.pixels, metrics.maximum)}
      aria-valuemax={Math.max(metrics.pixels, metrics.maximum)}
      aria-valuenow={metrics.pixels}
      aria-valuetext={`${metrics.pixels} pixels`}
      tabIndex={0}
      title={`${label} · Drag or use arrow keys to resize. Double-click to reset.`}
      className={cx("panel-divider", className)}
      onPointerDown={(e) => {
        const target = document.getElementById(controls);
        if (!e.isPrimary || e.button !== 0 || !target || drag.current) return;
        e.preventDefault();
        e.currentTarget.focus({ preventScroll: true });
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = {
          id: e.pointerId,
          start: coordinate(e),
          pixels: target.getBoundingClientRect()[dimension],
          percent: layout.panelSize(panel),
        };
      }}
      onPointerMove={(e) => {
        const active = drag.current;
        if (active?.id === e.pointerId)
          change(active.pixels + sign * (coordinate(e) - active.start), false);
      }}
      onPointerUp={finish}
      onLostPointerCapture={finish}
      onDoubleClick={() => change(null, true)}
      onKeyDown={(e) => {
        const target = document.getElementById(controls);
        if (!target) return;
        const step = (e.shiftKey ? 64 : 16) * sign;
        const pixels = target.getBoundingClientRect()[dimension];
        if (e.key === (vertical ? "ArrowLeft" : "ArrowUp")) change(pixels - step, true);
        else if (e.key === (vertical ? "ArrowRight" : "ArrowDown")) change(pixels + step, true);
        else if (e.key === "Home") change(minPx, true);
        else if (e.key === "End") change(Infinity, true);
        else if (e.key === "Enter") change(null, true);
        else return;
        e.preventDefault();
        e.stopPropagation();
      }}
    />
  );
}

// Cap the pane even when the available space drops below its preferred minimum.
function sizeValue(percent: number, minPx: number, maxPercent: number) {
  return `min(${maxPercent}%, max(${minPx}px, ${percent}%))`;
}

function contentSize(container: HTMLElement, vertical: boolean) {
  const css = getComputedStyle(container);
  return vertical
    ? container.clientWidth -
        Number.parseFloat(css.paddingLeft) -
        Number.parseFloat(css.paddingRight)
    : container.clientHeight -
        Number.parseFloat(css.paddingTop) -
        Number.parseFloat(css.paddingBottom);
}
