import { useState, type FormEvent } from "react";

import type { AuthResponse } from "../protocol.ts";
import { api, errorMessage } from "../lib/api.ts";
import { normalizeServerUrl } from "../lib/serverUrl.ts";
import { desktop, type AppSettings, type IdentityStatus } from "../lib/tauri.ts";

type Props = {
  settings: AppSettings;
  identity: IdentityStatus | null;
  onIdentityChange: (status: IdentityStatus) => void;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onAuthenticated: (serverUrl: string, auth: AuthResponse) => void;
};

export function AuthScreen({
  settings,
  identity,
  onIdentityChange,
  onSaveSettings,
  onAuthenticated,
}: Props) {
  const [mode, setMode] = useState<"login" | "register">("login");
  const [serverUrl, setServerUrl] = useState(settings.serverUrl ?? "");
  const [serverPassword, setServerPassword] = useState("");
  const [name, setName] = useState("");
  const [invite, setInvite] = useState("");
  const [importHex, setImportHex] = useState("");
  const [showImport, setShowImport] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  async function generateIdentity() {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const status = await desktop.identityGenerate();
      onIdentityChange(status);
      setNotice("Generated a new Ed25519 identity. Back up your private key later from the account menu.");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function importIdentity() {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const status = await desktop.identityImport(importHex.trim());
      onIdentityChange(status);
      setImportHex("");
      setShowImport(false);
      setNotice("Imported Ed25519 identity.");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (identity?.publicKey == null) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const normalized = normalizeServerUrl(serverUrl);
      await onSaveSettings({ ...settings, serverUrl: normalized });
      setServerUrl(normalized);
      if (mode === "login") {
        const challenge = await api.loginChallenge(normalized, identity.publicKey);
        const signature = await desktop.identitySign("login", challenge.challenge);
        const auth = await api.login(
          normalized,
          challenge.challengeId,
          signature,
          serverPassword,
        );
        onAuthenticated(normalized, auth);
      } else {
        const trimmedName = name.trim();
        if (trimmedName.length === 0) throw new Error("Name is required");
        if (invite.trim().length === 0) throw new Error("Invite token is required");
        const challenge = await api.registerChallenge(
          normalized,
          identity.publicKey,
          trimmedName,
        );
        const signature = await desktop.identitySign("register", challenge.challenge);
        const auth = await api.register(
          normalized,
          challenge.challengeId,
          invite.trim(),
          signature,
          serverPassword,
        );
        onAuthenticated(normalized, auth);
      }
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="auth-page">
      <section className="auth-card">
        <header className="auth-header">
          <h1>roger</h1>
          <p>Self-hosted chat and voice</p>
        </header>

        {identity?.exists && identity.publicKey ? (
          <>
            <div className="identity-box">
              <span className="label">Ed25519 identity</span>
              <code className="key-text">{identity.publicKey}</code>
            </div>

            <div className="tabs" role="tablist">
              <button
                type="button"
                className={mode === "login" ? "tab active" : "tab"}
                onClick={() => {
                  setMode("login");
                  setError(null);
                }}
              >
                Sign in
              </button>
              <button
                type="button"
                className={mode === "register" ? "tab active" : "tab"}
                onClick={() => {
                  setMode("register");
                  setError(null);
                }}
              >
                Register with invite
              </button>
            </div>

            <form className="form" onSubmit={submit}>
              <label className="field">
                <span>Server URL</span>
                <input
                  type="url"
                  value={serverUrl}
                  onChange={(event) => setServerUrl(event.target.value)}
                  placeholder="https://chat.example.com"
                  required
                  disabled={busy}
                />
              </label>
              {mode === "register" ? (
                <>
                  <label className="field">
                    <span>Name</span>
                    <input
                      value={name}
                      onChange={(event) => setName(event.target.value)}
                      maxLength={32}
                      placeholder="e.g. alice"
                      required
                      disabled={busy}
                    />
                  </label>
                  <label className="field">
                    <span>Invite token</span>
                    <input
                      value={invite}
                      onChange={(event) => setInvite(event.target.value)}
                      placeholder="One-time invite token"
                      required
                      disabled={busy}
                    />
                  </label>
                </>
              ) : null}
              <label className="field">
                <span>Server password (optional)</span>
                <input
                  type="password"
                  value={serverPassword}
                  onChange={(event) => setServerPassword(event.target.value)}
                  autoComplete="off"
                  disabled={busy}
                />
              </label>
              {error ? <div className="banner error">{error}</div> : null}
              {notice ? <div className="banner info">{notice}</div> : null}
              <button className="primary-button" type="submit" disabled={busy}>
                {busy ? "Working…" : mode === "login" ? "Sign in" : "Register"}
              </button>
            </form>
          </>
        ) : (
          <div className="identity-setup">
            <p>No Ed25519 identity exists on this machine yet.</p>
            {error ? <div className="banner error">{error}</div> : null}
            {notice ? <div className="banner info">{notice}</div> : null}
            <button
              type="button"
              className="primary-button"
              onClick={generateIdentity}
              disabled={busy}
            >
              Generate new identity
            </button>
            <button
              type="button"
              className="secondary-button"
              onClick={() => setShowImport((value) => !value)}
              disabled={busy}
            >
              {showImport ? "Cancel import" : "Import backup private key"}
            </button>
            {showImport ? (
              <div className="form">
                <label className="field">
                  <span>Private key (64 hex characters)</span>
                  <textarea
                    value={importHex}
                    onChange={(event) => setImportHex(event.target.value)}
                    rows={3}
                    spellCheck={false}
                    disabled={busy}
                  />
                </label>
                <button
                  type="button"
                  className="primary-button"
                  onClick={importIdentity}
                  disabled={busy || importHex.trim().length === 0}
                >
                  Import identity
                </button>
              </div>
            ) : null}
          </div>
        )}
      </section>
    </main>
  );
}
