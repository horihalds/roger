import http from "node:http";
import type { AddressInfo } from "node:net";

import { ChallengeStore } from "./auth.ts";
import type { ServerConfig } from "./config.ts";
import type { BackendContext } from "./context.ts";
import type { ControlClientOptions } from "./control-client.ts";
import { createPool, runMigrations } from "./db.ts";
import { createRequestHandler } from "./http.ts";
import { TokenBucketLimiter } from "./rate-limit.ts";
import { parseTrustedProxies } from "./trusted-proxy.ts";
import { VoiceManager } from "./voice.ts";
import { RealtimeHub } from "./ws.ts";

export type StartBackendOptions = {
  controlOverrides?: Partial<ControlClientOptions>;
  onWarning?: (message: string) => void;
};

export type RunningBackend = {
  httpPort: number;
  voice: VoiceManager;
  close(): Promise<void>;
};

export async function startBackend(
  config: ServerConfig,
  options: StartBackendOptions = {},
): Promise<RunningBackend> {
  const pool = createPool(config.databaseUrl);
  try {
    await runMigrations(pool);
  } catch (error) {
    await pool.end().catch(() => undefined);
    throw error;
  }

  const proxies = parseTrustedProxies(config.trustedProxies);
  const challenges = new ChallengeStore();
  const loginLimiter = new TokenBucketLimiter(20, 60_000);
  const registerLimiter = new TokenBucketLimiter(30, 60_000);
  let hub: RealtimeHub | null = null;
  const context: BackendContext = {
    pool,
    config,
    proxies,
    challenges,
    loginLimiter,
    registerLimiter,
    voice: undefined as unknown as VoiceManager,
    broadcast: (event) => {
      hub?.broadcast(event);
    },
    closeSessionConnections: (sessionId) => {
      hub?.closeSession(sessionId);
    },
  };
  const voice = new VoiceManager({
    config,
    broadcast: context.broadcast,
    ...(options.controlOverrides !== undefined
      ? { controlOverrides: options.controlOverrides }
      : {}),
    ...(options.onWarning !== undefined ? { onWarning: options.onWarning } : {}),
  });
  context.voice = voice;
  const realtime = new RealtimeHub(context);
  hub = realtime;

  const server = http.createServer(createRequestHandler(context));
  server.on("clientError", (_error, socket) => {
    socket.destroy();
  });
  server.on("upgrade", (req, socket, head) => {
    realtime.handleUpgrade(req, socket, head);
  });

  voice.start();

  let httpPort: number;
  try {
    await new Promise<void>((resolve, reject) => {
      const onError = (error: Error): void => reject(error);
      server.once("error", onError);
      server.listen(config.httpPort, "0.0.0.0", () => {
        server.off("error", onError);
        resolve();
      });
    });
    const address = server.address() as AddressInfo | null;
    if (address === null || typeof address === "string") {
      throw new Error("backend did not bind a TCP port");
    }
    httpPort = address.port;
  } catch (error) {
    realtime.stop();
    voice.stop();
    await pool.end().catch(() => undefined);
    throw error;
  }

  let closed = false;
  return {
    httpPort,
    voice,
    async close(): Promise<void> {
      if (closed) return;
      closed = true;
      realtime.stop();
      voice.stop();
      await new Promise<void>((resolve) => {
        server.close(() => resolve());
        server.closeAllConnections();
      });
      await pool.end();
    },
  };
}
