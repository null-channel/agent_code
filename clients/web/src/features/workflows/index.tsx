import { lazy, Suspense } from "react";
import { defineFeature } from "../../extensions/types";

const Editor = lazy(() => import("./Editor"));

function WorkflowsPage() {
  return (
    <Suspense fallback={<p className="p-6 text-sm text-muted">Loading workflows…</p>}>
      <Editor />
    </Suspense>
  );
}

export const feature = defineFeature({
  id: "workflows",
  routes: [
    { path: "/workflows", title: "Workflows", menuIcon: "subagent", component: WorkflowsPage },
  ],
});
