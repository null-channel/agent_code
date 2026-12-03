// The bridge process: the Claude driver on stdio. The host starts it and speaks the stdio driver
// protocol to it (docs/agents.md section 6).

import { runStdioDriver } from "@agentcode/driver-sdk";
import { createClaudeDriver } from "./driver.js";

void runStdioDriver(createClaudeDriver());
