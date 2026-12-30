import {
  createCipheriv,
  createDecipheriv,
  randomBytes,
} from "node:crypto";
import { connect, type Socket } from "node:net";

import { AppError } from "./errors.ts";

export const CONTROL_PROTOCOL_VERSION = 1;
export const CONTROL_MAGIC = Buffer.from("ROGC", "ascii");
export const CONTROL_HELLO_BYTES = 24;
export const CONTROL_RANDOM_BYTES = 16;
export const CONTROL_PREFIX_BYTES = 8;
export const CONTROL_HEADER_BYTES = 10;
export const CONTROL_LENGTH_BYTES = 2;
export const CONTROL_MAX_PLAINTEXT_BYTES = 1024;
export const CONTROL_TAG_BYTES = 16;
export const CONTROL_MAX_BODY_BYTES =
  CONTROL_HEADER_BYTES + CONTROL_MAX_PLAINTEXT_BYTES + CONTROL_TAG_BYTES;

export type ControlKeys = {
  c2sKey: Buffer;
  s2cKey: Buffer;
};

export type ControlMessage =
  | {
      type: "register";
      requestId: number;
      sessionId: Buffer;
      streamId: bigint;
      userId: bigint;
      c2sKey: Buffer;
      s2cKey: Buffer;
    }
  | {
      type: "register_result";
      requestId: number;
      accepted: boolean;
      reason: number;
    }
  | { type: "revoke"; requestId: number; sessionId: Buffer }
  | { type: "revoke_result"; requestId: number; removed: boolean }
  | { type: "ping"; nonce: bigint }
  | { type: "pong"; nonce: bigint }
  | { type: "error"; code: number };

export const REGISTER_REJECT_REASON = {
  none: 0,
  duplicateSessionId: 1,
  invalidRegistration: 2,
  streamIdInUse: 3,
  internalError: 4,
} as const;

function isZero(buffer: Buffer): boolean {
  for (const byte of buffer) {
    if (byte !== 0) return false;
  }
  return true;
}

export function parseControlToken(token: string): ControlKeys {
  if (!/^[0-9a-fA-F]{128}$/.test(token)) {
    throw new Error(
      "VOICE_CONTROL_TOKEN must be 128 hex characters (64 random bytes)",
    );
  }
  const bytes = Buffer.from(token, "hex");
  const c2sKey = Buffer.from(bytes.subarray(0, 32));
  const s2cKey = Buffer.from(bytes.subarray(32, 64));
  bytes.fill(0);
  if (isZero(c2sKey) || isZero(s2cKey)) {
    throw new Error("VOICE_CONTROL_TOKEN halves must not be all zero");
  }
  return { c2sKey, s2cKey };
}

export function buildHello(): { hello: Buffer; random: Buffer } {
  const random = randomBytes(CONTROL_RANDOM_BYTES);
  const hello = Buffer.alloc(CONTROL_HELLO_BYTES);
  CONTROL_MAGIC.copy(hello, 0);
  hello.writeUInt8(CONTROL_PROTOCOL_VERSION, 4);
  random.copy(hello, 8);
  return { hello, random };
}

export function parseHello(hello: Buffer): Buffer {
  if (hello.length !== CONTROL_HELLO_BYTES) {
    throw new Error("invalid control hello length");
  }
  if (!hello.subarray(0, 4).equals(CONTROL_MAGIC)) {
    throw new Error("invalid control hello magic");
  }
  if (hello.readUInt8(4) !== CONTROL_PROTOCOL_VERSION) {
    throw new Error("unsupported control protocol version");
  }
  if (hello.readUInt8(5) !== 0 || hello.readUInt8(6) !== 0 || hello.readUInt8(7) !== 0) {
    throw new Error("invalid control hello reserved bytes");
  }
  return Buffer.from(hello.subarray(8, 24));
}

export function deriveConnectionPrefix(
  clientRandom: Buffer,
  serverRandom: Buffer,
): Buffer {
  if (clientRandom.length !== 16 || serverRandom.length !== 16) {
    throw new Error("invalid handshake random length");
  }
  const prefix = Buffer.alloc(CONTROL_PREFIX_BYTES);
  for (let i = 0; i < CONTROL_PREFIX_BYTES; i += 1) {
    const a = clientRandom[i] ?? 0;
    const b = serverRandom[i] ?? 0;
    prefix[i] = a ^ b;
  }
  return prefix;
}

function encodeMessage(message: ControlMessage): Buffer {
  switch (message.type) {
    case "register": {
      if (
        message.sessionId.length !== 16 ||
        message.c2sKey.length !== 32 ||
        message.s2cKey.length !== 32
      ) {
        throw new Error("invalid register message field length");
      }
      const out = Buffer.alloc(101);
      out[0] = 1;
      out.writeUInt32BE(message.requestId >>> 0, 1);
      message.sessionId.copy(out, 5);
      out.writeBigUInt64BE(message.streamId, 21);
      out.writeBigUInt64BE(message.userId, 29);
      message.c2sKey.copy(out, 37);
      message.s2cKey.copy(out, 69);
      return out;
    }
    case "register_result": {
      const out = Buffer.alloc(7);
      out[0] = 2;
      out.writeUInt32BE(message.requestId >>> 0, 1);
      out[5] = message.accepted ? 1 : 0;
      out[6] = message.reason & 0xff;
      return out;
    }
    case "revoke": {
      if (message.sessionId.length !== 16) {
        throw new Error("invalid revoke message field length");
      }
      const out = Buffer.alloc(21);
      out[0] = 3;
      out.writeUInt32BE(message.requestId >>> 0, 1);
      message.sessionId.copy(out, 5);
      return out;
    }
    case "revoke_result": {
      const out = Buffer.alloc(6);
      out[0] = 4;
      out.writeUInt32BE(message.requestId >>> 0, 1);
      out[5] = message.removed ? 1 : 0;
      return out;
    }
    case "ping": {
      const out = Buffer.alloc(9);
      out[0] = 5;
      out.writeBigUInt64BE(message.nonce, 1);
      return out;
    }
    case "pong": {
      const out = Buffer.alloc(9);
      out[0] = 6;
      out.writeBigUInt64BE(message.nonce, 1);
      return out;
    }
    case "error": {
      const out = Buffer.alloc(2);
      out[0] = 7;
      out[1] = message.code & 0xff;
      return out;
    }
  }
}

function readBool(value: number): boolean {
  if (value === 0) return false;
  if (value === 1) return true;
  throw new Error("invalid boolean in control message");
}

function decodeMessage(bytes: Buffer): ControlMessage {
  if (bytes.length === 0) throw new Error("empty control message");
  const tag = bytes[0];
  switch (tag) {
    case 1: {
      if (bytes.length !== 101) throw new Error("invalid register message length");
      return {
        type: "register",
        requestId: bytes.readUInt32BE(1),
        sessionId: Buffer.from(bytes.subarray(5, 21)),
        streamId: bytes.readBigUInt64BE(21),
        userId: bytes.readBigUInt64BE(29),
        c2sKey: Buffer.from(bytes.subarray(37, 69)),
        s2cKey: Buffer.from(bytes.subarray(69, 101)),
      };
    }
    case 2: {
      if (bytes.length !== 7) {
        throw new Error("invalid register_result message length");
      }
      const reason = bytes[6] ?? 255;
      if (reason > 4) throw new Error("invalid register result reason");
      return {
        type: "register_result",
        requestId: bytes.readUInt32BE(1),
        accepted: readBool(bytes[5] ?? 255),
        reason,
      };
    }
    case 3: {
      if (bytes.length !== 21) throw new Error("invalid revoke message length");
      return {
        type: "revoke",
        requestId: bytes.readUInt32BE(1),
        sessionId: Buffer.from(bytes.subarray(5, 21)),
      };
    }
    case 4: {
      if (bytes.length !== 6) {
        throw new Error("invalid revoke_result message length");
      }
      return {
        type: "revoke_result",
        requestId: bytes.readUInt32BE(1),
        removed: readBool(bytes[5] ?? 255),
      };
    }
    case 5: {
      if (bytes.length !== 9) throw new Error("invalid ping message length");
      return { type: "ping", nonce: bytes.readBigUInt64BE(1) };
    }
    case 6: {
      if (bytes.length !== 9) throw new Error("invalid pong message length");
      return { type: "pong", nonce: bytes.readBigUInt64BE(1) };
    }
    case 7: {
      if (bytes.length !== 2) throw new Error("invalid error message length");
      return { type: "error", code: bytes[1] ?? 0 };
    }
    default:
      throw new Error("unknown control message tag");
  }
}

export class ControlCipher {
  private readonly sendKey: Buffer;
  private readonly recvKey: Buffer;
  private readonly prefix: Buffer;
  private sendCounter = 1;
  private sendExhausted = false;
  private recvExpected = 1;
  private recvExhausted = false;

  constructor(role: "client" | "server", prefix: Buffer, keys: ControlKeys) {
    if (prefix.length !== CONTROL_PREFIX_BYTES) {
      throw new Error("invalid control prefix");
    }
    this.sendKey = Buffer.from(role === "client" ? keys.c2sKey : keys.s2cKey);
    this.recvKey = Buffer.from(role === "client" ? keys.s2cKey : keys.c2sKey);
    this.prefix = Buffer.from(prefix);
  }

  private takeSendCounter(): number {
    if (this.sendExhausted) throw new Error("control send counter exhausted");
    const counter = this.sendCounter;
    if (counter === 0xffff_ffff) {
      this.sendExhausted = true;
    } else {
      this.sendCounter += 1;
    }
    return counter;
  }

  private nonce(counter: number): Buffer {
    const nonce = Buffer.alloc(12);
    this.prefix.copy(nonce, 0);
    nonce.writeUInt32BE(counter >>> 0, 8);
    return nonce;
  }

  destroy(): void {
    this.sendKey.fill(0);
    this.recvKey.fill(0);
    this.prefix.fill(0);
  }

  encodeFrame(message: ControlMessage): Buffer {
    const plaintext = encodeMessage(message);
    if (plaintext.length > CONTROL_MAX_PLAINTEXT_BYTES) {
      throw new Error("control message too large");
    }
    const counter = this.takeSendCounter();
    const header = Buffer.alloc(CONTROL_HEADER_BYTES);
    header[0] = CONTROL_PROTOCOL_VERSION;
    header.writeUInt32BE(counter, 4);
    header.writeUInt16BE(plaintext.length, 8);
    const cipher = createCipheriv(
      "chacha20-poly1305",
      this.sendKey,
      this.nonce(counter),
      { authTagLength: CONTROL_TAG_BYTES },
    );
    cipher.setAAD(header);
    const ciphertext = Buffer.concat([cipher.update(plaintext), cipher.final()]);
    const tag = cipher.getAuthTag();
    const body = Buffer.concat([header, ciphertext, tag]);
    if (body.length > CONTROL_MAX_BODY_BYTES) {
      throw new Error("control frame too large");
    }
    const out = Buffer.alloc(CONTROL_LENGTH_BYTES + body.length);
    out.writeUInt16BE(body.length, 0);
    body.copy(out, CONTROL_LENGTH_BYTES);
    return out;
  }

  decodeFrame(frame: Buffer): ControlMessage {
    if (frame.length < CONTROL_LENGTH_BYTES + CONTROL_HEADER_BYTES + CONTROL_TAG_BYTES) {
      throw new Error("control frame too short");
    }
    const bodyLength = frame.readUInt16BE(0);
    if (frame.length !== CONTROL_LENGTH_BYTES + bodyLength) {
      throw new Error("control frame length mismatch");
    }
    if (
      bodyLength < CONTROL_HEADER_BYTES + CONTROL_TAG_BYTES ||
      bodyLength > CONTROL_MAX_BODY_BYTES
    ) {
      throw new Error("control frame body length invalid");
    }
    const body = frame.subarray(CONTROL_LENGTH_BYTES);
    const header = body.subarray(0, CONTROL_HEADER_BYTES);
    if (header[0] !== CONTROL_PROTOCOL_VERSION) {
      throw new Error("unsupported control frame version");
    }
    if (header[1] !== 0 || header[2] !== 0 || header[3] !== 0) {
      throw new Error("invalid control frame reserved bytes");
    }
    const counter = header.readUInt32BE(4);
    const plaintextLength = header.readUInt16BE(8);
    if (
      plaintextLength > CONTROL_MAX_PLAINTEXT_BYTES ||
      bodyLength !== CONTROL_HEADER_BYTES + plaintextLength + CONTROL_TAG_BYTES
    ) {
      throw new Error("control frame plaintext length invalid");
    }
    if (this.recvExhausted || counter !== this.recvExpected) {
      throw new Error("control frame sequence mismatch");
    }
    const ciphertext = body.subarray(
      CONTROL_HEADER_BYTES,
      CONTROL_HEADER_BYTES + plaintextLength,
    );
    const tag = body.subarray(CONTROL_HEADER_BYTES + plaintextLength);
    const decipher = createDecipheriv(
      "chacha20-poly1305",
      this.recvKey,
      this.nonce(counter),
      { authTagLength: CONTROL_TAG_BYTES },
    );
    decipher.setAAD(header);
    decipher.setAuthTag(tag);
    let plaintext: Buffer;
    try {
      plaintext = Buffer.concat([decipher.update(ciphertext), decipher.final()]);
    } catch {
      throw new Error("control frame authentication failed");
    }
    const message = decodeMessage(plaintext);
    if (counter === 0xffff_ffff) {
      this.recvExhausted = true;
    } else {
      this.recvExpected += 1;
    }
    return message;
  }
}

export type ControlClientOptions = {
  host: string;
  port: number;
  token: string;
  reconnectDelayMs?: number;
  requestTimeoutMs?: number;
  handshakeTimeoutMs?: number;
  heartbeatIntervalMs?: number;
  heartbeatTimeoutMs?: number;
  onReady?: () => void;
  onDisconnected?: () => void;
  onWarning?: (message: string) => void;
};

type PendingKind = "register" | "revoke";

type PendingRequest = {
  kind: PendingKind;
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer: NodeJS.Timeout;
};

export class VoiceControlClient {
  private readonly options: Required<
    Pick<
      ControlClientOptions,
      | "reconnectDelayMs"
      | "requestTimeoutMs"
      | "handshakeTimeoutMs"
      | "heartbeatIntervalMs"
      | "heartbeatTimeoutMs"
    >
  > &
    ControlClientOptions;
  private readonly keys: ControlKeys;
  private socket: Socket | null = null;
  private cipher: ControlCipher | null = null;
  private phase: "idle" | "connecting" | "handshaking" | "awaiting_pong" | "ready" | "stopped" =
    "idle";
  private recvBuffer: Buffer = Buffer.alloc(0);
  private clientRandom: Buffer | null = null;
  private firstPingNonce: bigint | null = null;
  private nextPingNonce = 1n;
  private lastPongAt = 0;
  private nextRequestId = 1;
  private readonly pending = new Map<number, PendingRequest>();
  private reconnectTimer: NodeJS.Timeout | null = null;
  private handshakeTimer: NodeJS.Timeout | null = null;
  private heartbeatTimer: NodeJS.Timeout | null = null;
  private watchdogTimer: NodeJS.Timeout | null = null;

  constructor(options: ControlClientOptions) {
    this.options = {
      ...options,
      reconnectDelayMs: options.reconnectDelayMs ?? 1_000,
      requestTimeoutMs: options.requestTimeoutMs ?? 5_000,
      handshakeTimeoutMs: options.handshakeTimeoutMs ?? 5_000,
      heartbeatIntervalMs: options.heartbeatIntervalMs ?? 2_000,
      heartbeatTimeoutMs: options.heartbeatTimeoutMs ?? 8_000,
    };
    this.keys = parseControlToken(options.token);
  }

  isReady(): boolean {
    return this.phase === "ready";
  }

  start(): void {
    if (this.phase !== "idle") return;
    this.connectNow();
  }

  stop(): void {
    this.phase = "stopped";
    this.clearTimers();
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.rejectAllPending(new AppError(503, "voice_unavailable", "voice control stopped"));
    this.cipher?.destroy();
    this.keys.c2sKey.fill(0);
    this.keys.s2cKey.fill(0);
    const socket = this.socket;
    this.socket = null;
    this.cipher = null;
    if (socket !== null) {
      socket.removeAllListeners();
      socket.destroy();
    }
  }

  private clearTimers(): void {
    if (this.handshakeTimer !== null) {
      clearTimeout(this.handshakeTimer);
      this.handshakeTimer = null;
    }
    if (this.heartbeatTimer !== null) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
    if (this.watchdogTimer !== null) {
      clearInterval(this.watchdogTimer);
      this.watchdogTimer = null;
    }
  }

  private warn(message: string): void {
    this.options.onWarning?.(message);
  }

  private connectNow(): void {
    if (this.phase === "stopped") return;
    this.phase = "connecting";
    this.recvBuffer = Buffer.alloc(0);
    this.cipher = null;
    this.clientRandom = null;
    this.firstPingNonce = null;
    const socket = connect({ host: this.options.host, port: this.options.port });
    this.socket = socket;
    socket.setNoDelay(true);
    const handshake = buildHello();
    const clientRandom = handshake.random;
    socket.on("connect", () => {
      if (this.socket !== socket || this.phase === "stopped") return;
      this.phase = "handshaking";
      this.clientRandom = clientRandom;
      this.handshakeTimer = setTimeout(() => {
        this.warn("voice control handshake timed out");
        this.dropConnection(socket);
      }, this.options.handshakeTimeoutMs);
      socket.write(handshake.hello);
    });
    socket.on("data", (chunk: Buffer) => {
      if (this.socket !== socket) return;
      this.onData(chunk);
    });
    socket.on("error", () => {
      // Error details may include peer addresses; reconnect silently and let
      // connection state report availability.
      this.dropConnection(socket);
    });
    socket.on("close", () => {
      this.dropConnection(socket);
    });
  }

  private dropConnection(socket: Socket): void {
    if (this.socket !== socket) return;
    const wasReady = this.phase === "ready";
    this.socket = null;
    this.cipher?.destroy();
    this.cipher = null;
    this.phase = "idle";
    this.clearTimers();
    socket.removeAllListeners();
    socket.destroy();
    this.rejectAllPending(new AppError(503, "voice_unavailable", "voice control unavailable"));
    if (wasReady) {
      this.options.onDisconnected?.();
    }
    if (this.reconnectTimer === null) {
      this.reconnectTimer = setTimeout(() => {
        this.reconnectTimer = null;
        if (this.phase === "idle") this.connectNow();
      }, this.options.reconnectDelayMs);
    }
  }

  private rejectAllPending(error: Error): void {
    for (const [id, pending] of this.pending) {
      clearTimeout(pending.timer);
      this.pending.delete(id);
      pending.reject(error);
    }
  }

  private onData(chunk: Buffer): void {
    this.recvBuffer = Buffer.concat([this.recvBuffer, chunk]);
    if (this.recvBuffer.length > 64 * 1024) {
      this.dropConnection(this.socket as Socket);
      return;
    }
    if (this.phase === "handshaking") {
      if (this.recvBuffer.length < CONTROL_HELLO_BYTES) return;
      const hello = this.recvBuffer.subarray(0, CONTROL_HELLO_BYTES);
      this.recvBuffer = this.recvBuffer.subarray(CONTROL_HELLO_BYTES);
      try {
        const serverRandom = parseHello(hello);
        if (this.clientRandom === null) throw new Error("missing client random");
        const prefix = deriveConnectionPrefix(this.clientRandom, serverRandom);
        this.cipher = new ControlCipher("client", prefix, this.keys);
      } catch {
        this.warn("voice control handshake failed");
        if (this.socket !== null) this.dropConnection(this.socket);
        return;
      }
      if (this.handshakeTimer !== null) {
        clearTimeout(this.handshakeTimer);
        this.handshakeTimer = null;
      }
      this.phase = "awaiting_pong";
      this.firstPingNonce = this.nextPingNonce;
      this.nextPingNonce = (this.nextPingNonce % 0xffff_ffff_ffff_ffffn) + 1n;
      try {
        this.sendMessage({ type: "ping", nonce: this.firstPingNonce });
      } catch {
        if (this.socket !== null) this.dropConnection(this.socket);
        return;
      }
      if (this.handshakeTimer === null) {
        this.handshakeTimer = setTimeout(() => {
          this.warn("voice control heartbeat handshake timed out");
          if (this.socket !== null) this.dropConnection(this.socket);
        }, this.options.requestTimeoutMs);
      }
    }
    if (this.phase !== "awaiting_pong" && this.phase !== "ready") return;
    this.processFrames();
  }

  private processFrames(): void {
    while (true) {
      if (this.recvBuffer.length < CONTROL_LENGTH_BYTES) return;
      const bodyLength = this.recvBuffer.readUInt16BE(0);
      if (
        bodyLength < CONTROL_HEADER_BYTES + CONTROL_TAG_BYTES ||
        bodyLength > CONTROL_MAX_BODY_BYTES
      ) {
        this.warn("voice control frame length invalid");
        if (this.socket !== null) this.dropConnection(this.socket);
        return;
      }
      const total = CONTROL_LENGTH_BYTES + bodyLength;
      if (this.recvBuffer.length < total) return;
      const frame = this.recvBuffer.subarray(0, total);
      this.recvBuffer = this.recvBuffer.subarray(total);
      if (this.cipher === null) {
        if (this.socket !== null) this.dropConnection(this.socket);
        return;
      }
      let message: ControlMessage;
      try {
        message = this.cipher.decodeFrame(frame);
      } catch {
        this.warn("voice control frame rejected");
        if (this.socket !== null) this.dropConnection(this.socket);
        return;
      }
      this.handleMessage(message);
      if (this.phase === "idle" || this.phase === "stopped") return;
    }
  }

  private handleMessage(message: ControlMessage): void {
    switch (message.type) {
      case "pong": {
        this.lastPongAt = Date.now();
        if (this.phase === "awaiting_pong") {
          this.phase = "ready";
          if (this.handshakeTimer !== null) {
            clearTimeout(this.handshakeTimer);
            this.handshakeTimer = null;
          }
          this.startHeartbeat();
          this.options.onReady?.();
        }
        break;
      }
      case "register_result": {
        const pending = this.pending.get(message.requestId);
        if (pending !== undefined && pending.kind === "register") {
          clearTimeout(pending.timer);
          this.pending.delete(message.requestId);
          pending.resolve({
            accepted: message.accepted,
            reason: message.reason,
          });
        }
        break;
      }
      case "revoke_result": {
        const pending = this.pending.get(message.requestId);
        if (pending !== undefined && pending.kind === "revoke") {
          clearTimeout(pending.timer);
          this.pending.delete(message.requestId);
          pending.resolve({ removed: message.removed });
        }
        break;
      }
      case "error": {
        this.warn("voice control protocol error");
        if (this.socket !== null) this.dropConnection(this.socket);
        break;
      }
      case "ping": {
        // The backend is the client role and does not expect Ping from the
        // voice server; ignore valid server frames that are not responses.
        break;
      }
      case "register":
      case "revoke":
        break;
    }
  }

  private startHeartbeat(): void {
    this.lastPongAt = Date.now();
    this.heartbeatTimer = setInterval(() => {
      if (this.phase !== "ready") return;
      const nonce = this.nextPingNonce;
      this.nextPingNonce = (this.nextPingNonce % 0xffff_ffff_ffff_ffffn) + 1n;
      try {
        this.sendMessage({ type: "ping", nonce });
      } catch {
        if (this.socket !== null) this.dropConnection(this.socket);
      }
    }, this.options.heartbeatIntervalMs);
    this.watchdogTimer = setInterval(() => {
      if (this.phase !== "ready") return;
      if (Date.now() - this.lastPongAt > this.options.heartbeatTimeoutMs) {
        this.warn("voice control heartbeat timed out");
        if (this.socket !== null) this.dropConnection(this.socket);
      }
    }, Math.max(50, this.options.heartbeatIntervalMs));
  }

  private sendMessage(message: ControlMessage): void {
    if (this.socket === null || this.cipher === null) {
      throw new AppError(503, "voice_unavailable", "voice control unavailable");
    }
    const frame = this.cipher.encodeFrame(message);
    this.socket.write(frame);
  }

  private allocateRequestId(): number {
    for (let attempt = 0; attempt < 0xffff_ffff; attempt += 1) {
      const id = this.nextRequestId;
      this.nextRequestId = id >= 0xffff_ffff ? 1 : id + 1;
      if (!this.pending.has(id)) return id;
    }
    throw new AppError(503, "voice_unavailable", "voice control request ids exhausted");
  }

  private request<T>(
    kind: PendingKind,
    build: (requestId: number) => ControlMessage,
  ): Promise<T> {
    if (this.phase !== "ready") {
      return Promise.reject(
        new AppError(503, "voice_unavailable", "voice control unavailable"),
      );
    }
    const requestId = this.allocateRequestId();
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(requestId);
        reject(new AppError(503, "voice_unavailable", "voice control request timed out"));
      }, this.options.requestTimeoutMs);
      this.pending.set(requestId, {
        kind,
        resolve: resolve as (value: unknown) => void,
        reject,
        timer,
      });
      try {
        this.sendMessage(build(requestId));
      } catch (error) {
        clearTimeout(timer);
        this.pending.delete(requestId);
        reject(
          error instanceof Error
            ? error
            : new AppError(503, "voice_unavailable", "voice control unavailable"),
        );
      }
    });
  }

  async register(input: {
    sessionId: Buffer;
    streamId: bigint;
    userId: bigint;
    c2sKey: Buffer;
    s2cKey: Buffer;
  }): Promise<{ accepted: boolean; reason: number }> {
    return this.request<{ accepted: boolean; reason: number }>("register", (requestId) => ({
      type: "register",
      requestId,
      sessionId: input.sessionId,
      streamId: input.streamId,
      userId: input.userId,
      c2sKey: input.c2sKey,
      s2cKey: input.s2cKey,
    }));
  }

  async revoke(sessionId: Buffer): Promise<{ removed: boolean }> {
    return this.request<{ removed: boolean }>("revoke", (requestId) => ({
      type: "revoke",
      requestId,
      sessionId,
    }));
  }
}

