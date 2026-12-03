// Runs the echo driver on stdio: `node main.js`, then speak the driver protocol to it.

import { runStdioDriver } from "../stdio.js";
import { createEchoDriver } from "./echo.js";

void runStdioDriver(createEchoDriver(20));
