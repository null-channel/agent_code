import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, World } from "../sidebar/test-world";
import { HERE, MachineWorld, machine, there } from "./machine-world";

const policy = {
  revision: "a",
  active: null,
  saved: null,
  profiles: ["default", "review"],
  builtin_default: true,
  vault_endpoints: [],
  restart_required: false,
};
const secrets = {
  revision: "1",
  organizations: { Lab: ["desk"] },
  projects: {},
  membership: { prj_a: "Lab" },
  allow_entry: true,
};

function world() {
  const w = new World([project("prj_a", "alpha")], []);
  const handler = w.server.handler;
  w.server.handler = (req, s) => {
    if (req.method === "project/sandbox/get") return policy;
    if (req.method === "project/sandbox/set")
      return req.params.change === "disable"
        ? policy
        : { ...policy, revision: "b", saved: "review", restart_required: true };
    if (req.method === "secrets/get") return secrets;
    if (req.method === "secrets/set")
      return { ...secrets, revision: "2", projects: { prj_a: ["desk"] } };
    return handler(req, s);
  };
  window.location.hash = "#/p/prj_a/settings";
  return w;
}

describe("project sandbox and encrypted secrets", () => {
  it("saves the profile and endpoint allowlist, shows the real active state and cancels a pending policy", async () => {
    const user = userEvent.setup();
    const w = world().render();
    const region = within(await screen.findByRole("region", { name: "Sandbox" }));
    const select = await region.findByLabelText("nono profile");
    expect(region.getByText(/no workspace access/)).toBeTruthy();
    await user.selectOptions(select, "review");
    await user.type(region.getByLabelText(/Vault proxy endpoints/), "desk:GET:/items");
    await user.click(region.getByRole("button", { name: "Enable sandbox" }));
    expect((await region.findByRole("status")).textContent).toContain(
      "restart the agentcode server",
    );
    expect(region.getByText(/Active now/).textContent).toContain("Off");
    expect(w.calls("project/sandbox/set")).toEqual([
      {
        project_id: "prj_a",
        revision: "a",
        change: { profile: { name: "review", vault_endpoints: ["desk:GET:/items"] } },
      },
    ]);
    await user.selectOptions(region.getByLabelText("nono profile"), "");
    await user.click(region.getByRole("button", { name: "Disable sandbox" }));
    await region.findByRole("button", { name: "Enable sandbox" });
    expect(w.calls("project/sandbox/set")[1]).toEqual({
      project_id: "prj_a",
      revision: "b",
      change: "disable",
    });
  });

  it("only requests the checkout on the connected server", async () => {
    const w = new MachineWorld([HERE, there()], [], [machine("mch_laptop", "laptop")]);
    window.location.hash = "#/p/prj_there/settings";
    w.render();
    await screen.findByText(/Connect directly to this checkout/);
    await waitFor(() => expect(w.calls("project/sandbox/get")).toEqual([{ project_id: HERE.id }]));
    expect(w.calls("secrets/get")).toHaveLength(0);
  });

  it("explains the admin requirement without accessing settings", async () => {
    window.location.hash = "#/p/prj_a/settings";
    const w = new World([project("prj_a", "alpha")], [], { scopes: ["read", "operate"] }).render();
    await screen.findByText(/Admin access is required to manage the nono/);
    expect(w.calls("project/sandbox/get")).toHaveLength(0);
    expect(screen.queryByRole("button", { name: "Manage project secrets" })).toBeNull();
  });

  it("shows inherited service names and clears the masked field when a project overrides one", async () => {
    const user = userEvent.setup();
    const w = world().render();
    await user.click(await screen.findByRole("button", { name: "Manage project secrets" }));
    await screen.findByText(/Inherited from Lab · desk/);
    await user.type(screen.getByLabelText("Service name"), "desk");
    const input = screen.getByLabelText("Secret value") as HTMLInputElement;
    expect(input.type).toBe("password");
    await user.type(input, "dummy-credential");
    await user.click(screen.getByRole("button", { name: "Save secret" }));
    await screen.findByText(/Inherited from Lab · none/);
    expect(w.calls("secrets/set")).toEqual([
      {
        revision: "1",
        change: {
          kind: "put",
          name: "desk",
          value: "dummy-credential",
          target: { project: "prj_a" },
        },
      },
    ]);
    expect(input.value).toBe("");
    expect(document.body.textContent).not.toContain("dummy-credential");
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(w.calls("secrets/set")).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Confirm deletion" }));
    await waitFor(() =>
      expect(w.calls("secrets/set")[1]).toEqual({
        revision: "2",
        change: { kind: "delete", name: "desk", target: { project: "prj_a" } },
      }),
    );
  });

  it("never displays an error that echoed the submitted secret", async () => {
    const user = userEvent.setup();
    const w = world();
    const base = w.server.handler;
    w.server.handler = (req, s) => {
      if (req.method === "secrets/set") throw { code: -32602, message: "rejected dummy-value" };
      return base(req, s);
    };
    w.render();
    await user.click(await screen.findByRole("button", { name: "Manage project secrets" }));
    await user.type(await screen.findByLabelText("Service name"), "desk");
    await user.type(screen.getByLabelText("Secret value"), "dummy-value");
    await user.click(screen.getByRole("button", { name: "Save secret" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Couldn’t save");
    expect(document.body.textContent).not.toContain("dummy-value");
    expect((screen.getByLabelText("Secret value") as HTMLInputElement).value).toBe("");
  });

  it("lets admins add an unassigned local checkout to an organization", async () => {
    const user = userEvent.setup();
    const w = world();
    const base = w.server.handler;
    w.server.handler = (req, s) =>
      req.method === "secrets/get" ? { ...secrets, membership: {} } : base(req, s);
    window.location.hash = "#/settings/secrets";
    w.render();
    await user.selectOptions(await screen.findByLabelText("Add a project"), "prj_a");
    await user.click(screen.getByRole("button", { name: "Add to organization" }));
    await screen.findByRole("button", { name: "Remove from organization" });
    expect(w.calls("secrets/set")[0]).toEqual({
      revision: "1",
      change: { kind: "assign", project_id: "prj_a", organization: "Lab" },
    });
  });

  it("manages named organizations from Settings and scopes secret writes to the selected one", async () => {
    const user = userEvent.setup();
    const w = world();
    const base = w.server.handler;
    w.server.handler = (r, s) =>
      r.method === "secrets/set"
        ? { ...secrets, revision: "3", organizations: { Lab: ["desk"], Studio: [] } }
        : base(r, s);
    window.location.hash = "#/settings/secrets";
    w.render();
    const section = within(await screen.findByRole("region", { name: "Organization secrets" }));
    await user.type(await section.findByLabelText("New organization"), "Studio");
    await user.click(section.getByRole("button", { name: "Create organization" }));
    await section.findByText("Studio");
    expect(w.calls("secrets/set")[0]).toEqual({
      revision: "1",
      change: { kind: "create", organization: "Studio" },
    });
    await user.type(section.getByLabelText("Service name"), "desk");
    await user.type(section.getByLabelText("Secret value"), "dummy");
    await user.click(section.getByRole("button", { name: "Save secret" }));
    await waitFor(() =>
      expect(w.calls("secrets/set")[1]).toEqual({
        revision: "3",
        change: { kind: "put", name: "desk", value: "dummy", target: { organization: "Studio" } },
      }),
    );
  });
});

it("moves an existing token to deployment-only use without requesting its value", async () => {
  const user = userEvent.setup();
  const w = world();
  const handler = w.server.handler;
  w.server.handler = (req, s) =>
    req.method === "secrets/get"
      ? { ...secrets, supports_deployments: true, projects: { prj_a: ["publish"] } }
      : handler(req, s);
  w.render();
  await user.click(await screen.findByRole("button", { name: "Manage project secrets" }));
  await user.click(await screen.findByRole("button", { name: "Move to registry only" }));
  expect(w.calls("secrets/set")).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Confirm move" }));
  await waitFor(() =>
    expect(w.calls("secrets/set")).toEqual([
      {
        revision: "1",
        change: { kind: "restrict_to_registry", name: "publish", target: { project: "prj_a" } },
      },
    ]),
  );
});

it("imports a deployment key through secrets/set and clears the file on failure", async () => {
  const user = userEvent.setup();
  const w = world();
  const handler = w.server.handler;
  w.server.handler = (req, s) => {
    if (req.method === "secrets/get") return { ...secrets, supports_deployments: true };
    if (req.method === "secrets/set") throw { code: -32602, message: "sensitive-content" };
    return handler(req, s);
  };
  w.render();
  await user.click(await screen.findByRole("button", { name: "Manage project secrets" }));
  await user.selectOptions(await screen.findByLabelText("Use for"), "ssh:");
  await user.type(screen.getByLabelText("Secret name"), "deploy");
  const input = screen.getByLabelText("OpenSSH private key file") as HTMLInputElement;
  const value =
    "-----BEGIN OPENSSH PRIVATE KEY-----\nsensitive-content\n-----END OPENSSH PRIVATE KEY-----\n";
  const file = new File([value], "key");
  await user.upload(input, file);
  await user.click(screen.getByRole("button", { name: "Save secret" }));
  await screen.findByRole("alert");
  expect(w.calls("secrets/set")).toEqual([
    {
      revision: "1",
      change: { kind: "put", target: { project: "prj_a" }, name: "ssh:deploy", value },
    },
  ]);
  expect(input.value).toBe("");
  expect(document.body.textContent).not.toContain("sensitive-content");
});
