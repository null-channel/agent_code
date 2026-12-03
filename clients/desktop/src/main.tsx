// The window's entry. Inside the shell it boots the app; opened anywhere else it says so.

import { boot } from "./boot";
import { errorText, inTauri, tauriHost } from "./host";

const root = document.getElementById("root");

function fail(text: string): void {
  if (root === null) return;
  const p = document.createElement("p");
  p.style.padding = "2rem";
  p.textContent = text;
  root.replaceChildren(p);
}

if (root !== null) {
  if (!inTauri()) {
    fail(
      "This is the agentcode desktop app's page and only works inside the app. In a browser, open the web UI an agentcode server serves.",
    );
  } else {
    tauriHost()
      .then((host) => boot({ host, element: root }))
      .catch((error: unknown) => fail(`The app could not start: ${errorText(error)}`));
  }
}
