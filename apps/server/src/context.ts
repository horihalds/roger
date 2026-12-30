import type { Pool } from "pg";

import type { ServerMessage } from "../../../packages/protocol/src/index.ts";
import type { ChallengeStore } from "./auth.ts";
import type { ServerConfig } from "./config.ts";
import type { TokenBucketLimiter } from "./rate-limit.ts";
import type { TrustedProxySet } from "./trusted-proxy.ts";
import type { VoiceManager } from "./voice.ts";

export type BackendContext = {
  pool: Pool;
  config: ServerConfig;
  proxies: TrustedProxySet;
  challenges: ChallengeStore;
  loginLimiter: TokenBucketLimiter;
  registerLimiter: TokenBucketLimiter;
  voice: VoiceManager;
  broadcast(event: ServerMessage): void;
  closeSessionConnections(sessionId: string): void;
};
