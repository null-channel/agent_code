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
  routes: [{ path: "/workflows", title: "Workflows", component: WorkflowsPage }],
  sidebar: [{ id: "workflows", label: "Workflows", icon: "subagent", to: "/workflows", order: 5 }],
});
