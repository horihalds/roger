import { randomBytes } from "node:crypto";

import {
  VOICE_FIRST_REPLY_TIMEOUT_MS,
  VOICE_KEEPALIVE_INTERVAL_MS,
  VOICE_KEEPALIVE_RETRY_MS,
  VOICE_PROTOCOL_VERSION,
  VOICE_ESTABLISHED_TIMEOUT_MS,
  type ServerMessage,
  type User,
  type VoiceCredentials,
  type VoiceState,
  type VoiceStream,
} from "../../../packages/protocol/src/index.ts";
import type { ServerConfig } from "./config.ts";
import {
  REGISTER_REJECT_REASON,
  VoiceControlClient,
  type ControlClientOptions,
} from "./control-client.ts";
import { AppError } from "./errors.ts";

type VoiceManagerOptions = {
  config: ServerConfig;
  broadcast: (event: ServerMessage) => void;
  controlOverrides?: Partial<ControlClientOptions>;
  onWarning?: (message: string) => void;
};

type VoiceSession = {
  sessionId: Buffer;
  streamId: bigint;
  userId: string;
  name: string;
  c2sKey: Buffer;
  s2cKey: Buffer;
};

function isAllZero(buffer: Buffer): boolean {
  for (const byte of buffer) {
    if (byte !== 0) return false;
  }
  return true;
}

function randomNonZero(bytes: number): Buffer {
  for (;;) {
    const value = randomBytes(bytes);
    if (!isAllZero(value)) return value;
  }
}

export class VoiceManager {
  private readonly config: ServerConfig;
  private readonly broadcast: (event: ServerMessage) => void;
  private readonly control: VoiceControlClient;
  private readonly sessions = new Map<string, VoiceSession>();
  private readonly graceTimers = new Map<string, NodeJS.Timeout>();
  private readonly locks = new Map<string, Promise<void>>();
  private readonly warn: (message: string) => void;
  private stopped = false;
  private ready = false;

  constructor(options: VoiceManagerOptions) {
    this.config = options.config;
    this.broadcast = options.broadcast;
    this.warn = options.onWarning ?? ((message) => console.error(`backend: ${message}`));
    this.control = new VoiceControlClient({
      host: this.config.voiceControlHost,
      port: this.config.voiceControlPort,
      token: this.config.voiceControlToken,
      onReady: () => {
        this.ready = true;
        // A fresh control connection invalidates all voice sessions on the
        // voice server; ensure local state agrees.
        this.clearAllSessions();
      },
      onDisconnected: () => {
        this.ready = false;
        // The voice server clears sessions shortly after control loss, and a
        // new control connection will clear them immediately. Fail safe now.
        this.clearAllSessions();
      },
      onWarning: (message) => this.warn(`voice control: ${message}`),
      ...options.controlOverrides,
    });
  }

  start(): void {
    this.control.start();
  }

  stop(): void {
    this.stopped = true;
    this.control.stop();
    this.clearAllSessions(false);
    for (const timer of this.graceTimers.values()) clearTimeout(timer);
    this.graceTimers.clear();
  }

  isControlReady(): boolean {
    return this.ready;
  }

  hasSession(userId: string): boolean {
    return this.sessions.has(userId);
  }

  private credentialsFor(session: VoiceSession): VoiceCredentials {
    return {
      host: this.config.voicePublicHost,
      port: this.config.voicePort,
      protocolVersion: VOICE_PROTOCOL_VERSION,
      sessionId: session.sessionId.toString("hex"),
      streamId: session.streamId.toString(),
      c2sKey: session.c2sKey.toString("hex"),
      s2cKey: session.s2cKey.toString("hex"),
      keepaliveRetryMs: VOICE_KEEPALIVE_RETRY_MS,
      keepaliveIntervalMs: VOICE_KEEPALIVE_INTERVAL_MS,
      firstReplyTimeoutMs: VOICE_FIRST_REPLY_TIMEOUT_MS,
      establishedTimeoutMs: VOICE_ESTABLISHED_TIMEOUT_MS,
    };
  }

  private streamFor(session: VoiceSession): VoiceStream {
    return {
      streamId: session.streamId.toString(),
      userId: session.userId,
      name: session.name,
    };
  }

  snapshotForUser(userId: string): VoiceState {
    const streams: VoiceStream[] = [];
    for (const session of this.sessions.values()) {
      streams.push(this.streamFor(session));
    }
    streams.sort((a, b) => {
      const left = BigInt(a.streamId);
      const right = BigInt(b.streamId);
      return left < right ? -1 : left > right ? 1 : 0;
    });
    const own = this.sessions.get(userId);
    return {
      streams,
      self: own === undefined ? null : this.credentialsFor(own),
    };
  }

  private zeroize(session: VoiceSession): void {
    session.c2sKey.fill(0);
    session.s2cKey.fill(0);
    session.sessionId.fill(0);
  }

  private removeSessionLocal(userId: string, broadcast = true): VoiceSession | null {
    const session = this.sessions.get(userId);
    if (session === undefined) return null;
    this.sessions.delete(userId);
    const timer = this.graceTimers.get(userId);
    if (timer !== undefined) {
      clearTimeout(timer);
      this.graceTimers.delete(userId);
    }
    const stream = this.streamFor(session);
    this.zeroize(session);
    if (broadcast) {
      this.broadcast({ type: "voice_stream_removed", streamId: stream.streamId });
    }
    return session;
  }

  private clearAllSessions(broadcast = true): void {
    if (this.sessions.size === 0) {
      for (const timer of this.graceTimers.values()) clearTimeout(timer);
      this.graceTimers.clear();
      return;
    }
    for (const session of this.sessions.values()) {
      this.zeroize(session);
    }
    this.sessions.clear();
    for (const timer of this.graceTimers.values()) clearTimeout(timer);
    this.graceTimers.clear();
    if (broadcast) {
      this.broadcast({ type: "voice_reset" });
    }
  }

  private async withUserLock<T>(userId: string, fn: () => Promise<T>): Promise<T> {
    const previous = this.locks.get(userId) ?? Promise.resolve();
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const tail = previous.then(() => gate);
    this.locks.set(userId, tail);
    await previous;
    try {
      return await fn();
    } finally {
      release();
      if (this.locks.get(userId) === tail) {
        this.locks.delete(userId);
      }
    }
  }

  onUserConnected(userId: string): void {
    const timer = this.graceTimers.get(userId);
    if (timer !== undefined) {
      clearTimeout(timer);
      this.graceTimers.delete(userId);
    }
  }

  onUserDisconnected(userId: string): void {
    if (this.stopped) return;
    if (!this.sessions.has(userId)) return;
    const existing = this.graceTimers.get(userId);
    if (existing !== undefined) clearTimeout(existing);
    const timer = setTimeout(() => {
      this.graceTimers.delete(userId);
      void this.handleGraceExpired(userId);
    }, this.config.voiceWssGraceMs);
    this.graceTimers.set(userId, timer);
  }

  private async handleGraceExpired(userId: string): Promise<void> {
    if (this.stopped) return;
    await this.withUserLock(userId, async () => {
      if (this.stopped) return;
      const session = this.sessions.get(userId);
      if (session === undefined) return;
      if (this.control.isReady()) {
        await this.control.revoke(session.sessionId).catch(() => undefined);
      }
      this.removeSessionLocal(userId);
    }).catch((error: unknown) => {
      this.warn(
        `voice grace expiry failed: ${error instanceof Error ? error.name : "error"}`,
      );
    });
  }

  async joinVoice(user: User): Promise<{ voice: VoiceCredentials; streams: VoiceStream[] }> {
    return this.withUserLock(user.id, async () => {
      if (this.stopped || !this.control.isReady()) {
        throw new AppError(503, "voice_unavailable", "voice server is unavailable");
      }
      const existing = this.sessions.get(user.id);
      if (existing !== undefined) {
        try {
          await this.control.revoke(existing.sessionId);
        } catch {
          throw new AppError(503, "voice_unavailable", "voice server is unavailable");
        }
        this.removeSessionLocal(user.id);
      }
      if (!this.control.isReady()) {
        throw new AppError(503, "voice_unavailable", "voice server is unavailable");
      }

      const sessionId = randomNonZero(16);
      let streamId = 0n;
      do {
        streamId = randomNonZero(8).readBigUInt64BE(0);
      } while (
        streamId === 0n ||
        [...this.sessions.values()].some((session) => session.streamId === streamId)
      );
      const c2sKey = randomNonZero(32);
      const s2cKey = randomNonZero(32);

      let result;
      try {
        result = await this.control.register({
          sessionId,
          streamId,
          userId: BigInt(user.id),
          c2sKey,
          s2cKey,
        });
      } catch {
        c2sKey.fill(0);
        s2cKey.fill(0);
        sessionId.fill(0);
        throw new AppError(503, "voice_unavailable", "voice server is unavailable");
      }
      if (!result.accepted) {
        c2sKey.fill(0);
        s2cKey.fill(0);
        sessionId.fill(0);
        const reason = result.reason;
        const message =
          reason === REGISTER_REJECT_REASON.streamIdInUse
            ? "voice stream id collision"
            : reason === REGISTER_REJECT_REASON.duplicateSessionId
              ? "voice session id collision"
              : "voice server rejected registration";
        throw new AppError(503, "voice_join_failed", message);
      }
      const session: VoiceSession = {
        sessionId,
        streamId,
        userId: user.id,
        name: user.name,
        c2sKey,
        s2cKey,
      };
      this.sessions.set(user.id, session);
      this.broadcast({ type: "voice_stream_added", stream: this.streamFor(session) });
      return {
        voice: this.credentialsFor(session),
        streams: this.snapshotForUser(user.id).streams,
      };
    });
  }

  async leaveVoice(user: User): Promise<void> {
    return this.withUserLock(user.id, async () => {
      const session = this.sessions.get(user.id);
      if (session === undefined) return;
      if (this.control.isReady()) {
        await this.control.revoke(session.sessionId).catch(() => undefined);
      }
      this.removeSessionLocal(user.id);
    });
  }
}
