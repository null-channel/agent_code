import { createRoot } from "react-dom/client";
import { MobileConnection } from "./connection";
import { deviceLogin } from "./login";
import { MobileApp } from "./MobileApp";

const root = document.getElementById("root");
if (root) {
  void deviceLogin().then((storage) => {
    const connection = new MobileConnection(undefined, storage);
    void connection.restore();
    createRoot(root).render(<MobileApp connection={connection} />);
    window.addEventListener("pagehide", () => connection.close());
  });
}
