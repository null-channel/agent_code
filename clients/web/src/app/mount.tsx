// Mounting the app into a page. `main.tsx` does this for the served build; the desktop
// shell can import `mount` and pass its own options (servers, client kind).

import "../styles.css";
import { createRoot } from "react-dom/client";
import { App, type AppOptions, createServices, disposeServices } from "./App";
import type { AppServices } from "./context";

/** Mounts the app into `element`. Returns a function that unmounts it and closes the connection. */
export function mount(element: HTMLElement, options: AppOptions = {}): () => void {
  const services: AppServices = createServices(options);
  const root = createRoot(element);
  root.render(<App services={services} />);
  return () => {
    root.unmount();
    disposeServices(services);
  };
}
