import { useEffect, useState } from "react";

import type { AuthResponse } from "./protocol.ts";
import { errorMessage } from "./lib/api.ts";
import { desktop, type AppSettings, type IdentityStatus } from "./lib/tauri.ts";
import { AuthScreen } from "./components/AuthScreen.tsx";
import { MainScreen } from "./components/MainScreen.tsx";

const DEFAULT_SETTINGS: AppSettings = {
  serverUrl: null,
  lastChannelId: null,
  inputDeviceId: null,
  outputDeviceId: null,
  perUserVolumes: {},
};

type Session = {
  serverUrl: string;
  token: string;
  user: AuthResponse["user"];
};

export function App() {
  const [ready, setReady] = useState(false);
  const [bootError, setBootError] = useState<string | null>(null);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [identity, setIdentity] = useState<IdentityStatus | null>(null);
  const [session, setSession] = useState<Session | null>(null);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const loadedSettings = await desktop.settingsLoad().catch((err) => {
          setBootError(`Settings could not be loaded: ${errorMessage(err)}`);
          return DEFAULT_SETTINGS;
        });
        const status = await desktop.identityStatus();
        if (cancelled) return;
        setSettings(loadedSettings);
        setIdentity(status);
      } catch (err) {
        if (!cancelled) setBootError(errorMessage(err));
      } finally {
        if (!cancelled) setReady(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  async function saveSettings(next: AppSettings): Promise<void> {
    const saved = await desktop.settingsSave(next);
    setSettings(saved);
  }

  if (!ready) {
    return (
      <main className="auth-page">
        <section className="auth-card">
          <h1>roger</h1>
          <p>Loading…</p>
        </section>
      </main>
    );
  }

  if (session !== null) {
    return (
      <MainScreen
        key={session.token}
        serverUrl={session.serverUrl}
        token={session.token}
        user={session.user}
        settings={settings}
        onSaveSettings={saveSettings}
        onLogout={() => setSession(null)}
      />
    );
  }

  return (
    <>
      {bootError ? <div className="banner error global-banner">{bootError}</div> : null}
      <AuthScreen
        settings={settings}
        identity={identity}
        onIdentityChange={setIdentity}
        onSaveSettings={saveSettings}
        onAuthenticated={(serverUrl, auth) =>
          setSession({ serverUrl, token: auth.token, user: auth.user })
        }
      />
    </>
  );
}
