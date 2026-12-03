// Feature: projects in Settings. Every project with its trust: review and trust a project
// that has configuration of its own, or revoke trust after asking. The trust dialog and the
// project page (`#/p/<id>`) are the frame's; this page lists them all in one place.

import { defineFeature } from "../../extensions/types";
import { ProjectsPage } from "./ProjectsPage";

export const feature = defineFeature({
  id: "projects",
  settings: [{ id: "projects", title: "Projects", order: 25, component: ProjectsPage }],
});
