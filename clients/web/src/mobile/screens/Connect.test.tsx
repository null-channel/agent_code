import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { Connect } from "./Connect";

const ADDRESS = "wss://devbox.example.com/ws";

it("starts with pairing instructions and submits the entered code", async () => {
  const user = userEvent.setup();
  const connect = vi.fn();
  render(
    <Connect
      busy={false}
      error={null}
      initialAddress={ADDRESS}
      onConnect={connect}
      onCancel={vi.fn()}
    />,
  );

  expect(screen.getByText("agentcode pair --name phone")).toBeTruthy();
  const code = screen.getByLabelText<HTMLInputElement>("One-time code");
  await user.type(code, "F927");
  expect(code.value).toBe("F927-");
  await user.keyboard("cvvf");
  expect(code.value).toBe("F927-CVVF");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  expect(connect).toHaveBeenCalledExactlyOnceWith(ADDRESS, "F927-CVVF", "pair");
});

it("lets backspace cross the dash and keeps the cursor in place for edits", async () => {
  const user = userEvent.setup();
  render(
    <Connect
      busy={false}
      error={null}
      initialAddress={ADDRESS}
      onConnect={vi.fn()}
      onCancel={vi.fn()}
    />,
  );
  const code = screen.getByLabelText<HTMLInputElement>("One-time code");
  await user.type(code, "F927-");
  expect(code.value).toBe("F927-");
  await user.keyboard("{Backspace}");
  expect(code.value).toBe("F92");
  await user.keyboard("7CVVF");
  expect(code.value).toBe("F927-CVVF");
  code.setSelectionRange(5, 5);
  await user.keyboard("{Backspace}8");
  expect(code.value).toBe("F928-CVVF");
  expect(code.selectionStart).toBe(5);
});

it.each(["F927-CVVF", "f927cvvf", " F927 CVVF "])("formats pasted code %s", async (text) => {
  const user = userEvent.setup();
  render(
    <Connect
      busy={false}
      error={null}
      initialAddress={ADDRESS}
      onConnect={vi.fn()}
      onCancel={vi.fn()}
    />,
  );
  const code = screen.getByLabelText<HTMLInputElement>("One-time code");
  await user.click(code);
  await user.paste(text);
  expect(code.value).toBe("F927-CVVF");
});

it("clears the pairing code when switching to a masked server token", async () => {
  const user = userEvent.setup();
  const connect = vi.fn();
  render(
    <Connect busy={false} error={null} initialAddress="" onConnect={connect} onCancel={vi.fn()} />,
  );
  await user.type(screen.getByLabelText("Server address"), ADDRESS);
  await user.type(screen.getByLabelText("One-time code"), "F927-CVVF");
  await user.click(screen.getByRole("radio", { name: "Server token" }));

  const token = screen.getByLabelText<HTMLInputElement>("Server token", {
    selector: "input[type=password]",
  });
  expect(token.value).toBe("");
  expect(screen.getByText("agentcode token create phone --expires-in 30d")).toBeTruthy();
  await user.type(token, "act_test");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  expect(connect).toHaveBeenCalledExactlyOnceWith(ADDRESS, "act_test", "token");
});

it("clears a credential when the server address is edited", async () => {
  const user = userEvent.setup();
  render(
    <Connect
      busy={false}
      error={null}
      initialAddress={ADDRESS}
      onConnect={vi.fn()}
      onCancel={vi.fn()}
    />,
  );
  const code = screen.getByLabelText<HTMLInputElement>("One-time code");
  await user.type(code, "F927-CVVF");
  await user.type(screen.getByLabelText("Server address"), "2");
  expect(code.value).toBe("");
  expect(screen.getByText("Sign-in stays in memory for this app session.")).toBeTruthy();
});

it("shows connection progress, supports canceling, and surfaces the server error", async () => {
  const user = userEvent.setup();
  const props = {
    onConnect: vi.fn(),
    onCancel: vi.fn(),
    initialAddress: ADDRESS,
  };
  const { rerender } = render(<Connect {...props} busy={false} error={null} />);
  await user.type(screen.getByLabelText("One-time code"), "F927-CVVF");
  rerender(<Connect {...props} busy={true} error={null} />);

  expect(screen.getByRole("status").textContent).toBe("Waiting for the server");
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Connecting…" }).disabled).toBe(
    true,
  );
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(props.onCancel).toHaveBeenCalledOnce();

  rerender(<Connect {...props} busy={false} error="The pairing code expired." />);
  expect(screen.getByRole("alert").textContent).toBe("The pairing code expired.");
  expect(screen.getByLabelText<HTMLInputElement>("One-time code").value).toBe("");
});

it("explains the optional prefix and previews the secure endpoint", async () => {
  const user = userEvent.setup();
  render(
    <Connect busy={false} error={null} initialAddress="" onConnect={vi.fn()} onCancel={vi.fn()} />,
  );
  expect(screen.getByText(/Secure WebSocket only/)).toBeTruthy();
  expect(screen.getByText(/Settings → Access/)).toBeTruthy();
  const input = screen.getByLabelText("Server address");
  await user.type(input, "192.168.1.20");
  expect(screen.getByText(/Port 443 \(default\)/)).toBeTruthy();
  await user.clear(input);
  await user.type(input, "devbox.example:7450");
  expect(screen.getByText(/Port 7450/)).toBeTruthy();
  expect(screen.getByText("wss://devbox.example:7450/ws")).toBeTruthy();
  await user.clear(input);
  await user.type(input, "ws://devbox.example");
  expect(screen.queryByText(/Connects to/)).toBeNull();
  expect(screen.getByText(/Secure WebSocket only/)).toBeTruthy();
});

it("opts in to saving the login by default on a phone with secure storage", async () => {
  const user = userEvent.setup();
  const connect = vi.fn();
  render(
    <Connect
      busy={false}
      error={null}
      initialAddress={ADDRESS}
      onConnect={connect}
      onCancel={vi.fn()}
      canRemember
    />,
  );
  const option = screen.getByRole<HTMLInputElement>("checkbox", { name: /Stay signed in/ });
  expect(option.checked).toBe(true);
  await user.click(option);
  await user.type(screen.getByLabelText("One-time code"), "F927CVVF");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  expect(connect).toHaveBeenCalledWith(ADDRESS, "F927-CVVF", "pair", false);
});
