// The browser entry of the served build.

import { mount } from "./app/mount";

const root = document.getElementById("root");
if (root !== null) mount(root);
