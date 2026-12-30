import { useRef, useState } from "react";
import { Button } from "../components/Button";
import { ControlRow } from "../components/ControlRow";
import { SelectField, TextField } from "../components/Field";
import type { Save, Target } from "./Secrets";

export function Entries({
  target,
  names,
  save,
  deployments,
}: {
  target: Target;
  names: string[];
  save: Save;
  deployments: boolean | undefined;
}) {
  const [name, setName] = useState("");
  const [remove, setRemove] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const [kind, setKind] = useState("");
  const [move, setMove] = useState("");
  const [problem, setProblem] = useState("");
  const full = kind + name.trim();
  const put = async () => {
    const field = input.current;
    if (!field) return;
    let value = field.value;
    const file = field.files?.[0];
    field.value = "";
    setProblem("");
    if (kind === "ssh:") {
      if (!file || file.size > 32768)
        return setProblem("Choose an OpenSSH private key file up to 32 KiB.");
      try {
        value = (await file.text()).replaceAll("\r\n", "\n");
      } catch {
        return setProblem("Couldn’t read this key file.");
      }
      if (!value.startsWith("-----BEGIN OPENSSH PRIVATE KEY-----\n"))
        return setProblem("Choose a private key in OpenSSH format.");
      if (field !== input.current) return;
    }
    await save({ kind: "put", target, name: full, value });
  };
  return (
    <>
      <h3 className="border-t border-line pt-3 font-medium">Stored services</h3>
      {names.length === 0 && <p className="text-muted">No secrets saved here.</p>}
      {names.map((service) => (
        <div key={service} className="flex flex-wrap items-center gap-2">
          <code className="min-w-0 flex-1 break-all">{service}</code>
          <ControlRow id={`rotate:${service}`}>
            <Button
              size="sm"
              onClick={() => {
                const prefix =
                  service.split(":").length === 2 ? service.slice(0, service.indexOf(":") + 1) : "";
                setKind(prefix);
                setName(service.slice(prefix.length));
                setProblem("");
                if (input.current) input.current.value = "";
              }}
            >
              Replace
            </Button>
          </ControlRow>
          {deployments &&
            !service.includes(":") &&
            !names.includes(`docr:${service}`) &&
            (move === service ? (
              <div className="flex flex-col gap-2">
                <p className="text-warn">
                  Move to docr:{service}? Remove existing proxy grants and stop running proxies
                  first. This removes the old entry and may restore an inherited value.
                </p>
                <div className="flex gap-2">
                  <Button size="sm" onClick={() => setMove("")}>
                    Cancel
                  </Button>
                  <Button
                    size="sm"
                    onClick={() =>
                      void save({ kind: "restrict_to_registry", target, name: service })
                    }
                  >
                    Confirm move
                  </Button>
                </div>
              </div>
            ) : (
              <Button size="sm" onClick={() => setMove(service)}>
                Move to registry only
              </Button>
            ))}
          {remove === service ? (
            <>
              <ControlRow id="cancel">
                <Button size="sm" onClick={() => setRemove("")}>
                  Cancel
                </Button>
              </ControlRow>
              <ControlRow id="confirm">
                <Button
                  size="sm"
                  variant="danger"
                  onClick={() => void save({ kind: "delete", target, name: service })}
                >
                  Confirm deletion
                </Button>
              </ControlRow>
            </>
          ) : (
            <ControlRow id={`delete:${service}`}>
              <Button size="sm" onClick={() => setRemove(service)}>
                Delete
              </Button>
            </ControlRow>
          )}
        </div>
      ))}
      {remove && (
        <p className="text-warn">
          Deleting a secret can interrupt new launches. Removing a project override restores the
          organization value if available.
        </p>
      )}
      <div className="flex flex-wrap items-end gap-2">
        {deployments && (
          <ControlRow id="secret-use">
            <SelectField
              label="Use for"
              value={kind}
              onChange={(e) => {
                setKind(e.target.value);
                setProblem("");
              }}
            >
              <option value="">Agent proxy</option>
              <option value="docr:">DigitalOcean registry push only</option>
              <option value="ssh:">SSH deployment only</option>
            </SelectField>
          </ControlRow>
        )}
        <ControlRow id="service" className="min-w-36 flex-1">
          <TextField
            label={kind ? "Secret name" : "Service name"}
            autoComplete="off"
            spellCheck={false}
            placeholder={kind ? "production" : "openai"}
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
          />
        </ControlRow>
        <ControlRow id="value" className="min-w-36 flex-1">
          {kind === "ssh:" ? (
            <TextField key={kind} label="OpenSSH private key file" type="file" ref={input} />
          ) : (
            <TextField
              key={kind}
              label="Secret value"
              type="password"
              autoComplete="new-password"
              ref={input}
            />
          )}
        </ControlRow>
        <ControlRow id="save-secret">
          <Button
            variant="primary"
            disabled={!/^[a-z0-9][a-z0-9_-]{0,99}$/i.test(name.trim())}
            onClick={() => void put()}
          >
            {names.includes(full) ? "Replace secret" : "Save secret"}
          </Button>
        </ControlRow>
      </div>
      {problem && (
        <p role="alert" className="text-danger">
          {problem}
        </p>
      )}
      <p className="text-xs text-muted">
        {kind === "ssh:"
          ? "Use a dedicated OpenSSH key without a passphrase. Keep the original outside the checkout."
          : kind === "docr:"
            ? "Use a token with only the registry permissions you need. The local Docker Engine receives it for the push."
            : "Only grant proxy operations that won’t return credentials."}
        {kind && " Select the saved entry in Settings → Workflows → Deploy."}
      </p>
    </>
  );
}
