import { createRoot } from "react-dom/client";
import { MobileConnection } from "./connection";
import { devicePorts } from "./login";
import { MobileApp } from "./MobileApp";

const root = document.getElementById("root");
if (root) {
  void devicePorts().then((ports) => {
    const connection = new MobileConnection(undefined, ports?.login);
    void connection.restore();
    createRoot(root).render(<MobileApp connection={connection} alerts={ports?.alerts} />);
    window.addEventListener("pagehide", () => connection.close());
  });
}
