import type { IncomingMessage } from "node:http";
import type { Duplex } from "node:stream";
import { WebSocket, WebSocketServer, type RawData } from "ws";

import {
  API_VERSION,
  CLOSE_CODES,
  MAX_WS_MESSAGE_BYTES,
  VOICE_PROTOCOL_VERSION,
  WS_PATH,
  type ErrorCode,
  type ServerMessage,
  type User,
} from "../../../packages/protocol/src/index.ts";
import { authenticateToken } from "./store.ts";
import type { BackendContext } from "./context.ts";
import { AppError } from "./errors.ts";
import { TokenBucketLimiter } from "./rate-limit.ts";
import {
  ValidationError,
  isPlainObject,
  parseId,
  validateClientId,
  validateMessageContent,
  validateRequestId,
  validateToken,
} from "./validation.ts";
import {
  createMessage,
  deleteMessage,
  listChannels,
} from "./store.ts";

type ClientConn = {
  ws: WebSocket;
  authenticated: boolean;
  user: User | null;
  sessionId: string | null;
  authTimer: NodeJS.Timeout | null;
  limiter: TokenBucketLimiter;
  queue: Promise<void>;
  cleaned: boolean;
};

const AUTH_TIMEOUT_MS = 5_000;

function rawDataToBuffer(data: RawData): Buffer {
  if (Buffer.isBuffer(data)) return data;
  if (Array.isArray(data)) return Buffer.concat(data);
  return Buffer.from(data);
}

function safeStringField(body: Record<string, unknown>, field: string): string | undefined {
  const value = body[field];
  if (typeof value === "string" && value.length <= 64) return value;
  return undefined;
}

export class RealtimeHub {
  private readonly context: BackendContext;
  private readonly wss: WebSocketServer;
  private readonly clients = new Set<ClientConn>();
  private readonly bySession = new Map<string, Set<ClientConn>>();
  private readonly byUser = new Map<string, Set<ClientConn>>();

  constructor(context: BackendContext) {
    this.context = context;
    this.wss = new WebSocketServer({
      noServer: true,
      perMessageDeflate: false,
      maxPayload: MAX_WS_MESSAGE_BYTES,
    });
    this.wss.on("connection", (ws, _req) => this.onConnection(ws));
    this.wss.on("error", () => {
      console.error("backend: websocket server error");
    });
  }

  handleUpgrade(req: IncomingMessage, socket: Duplex, head: Buffer): void {
    if (req.method !== "GET") {
      socket.write("HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n");
      socket.destroy();
      return;
    }
    let pathname: string;
    try {
      pathname = new URL(req.url ?? "/", "https://placeholder.invalid").pathname;
    } catch {
      socket.write("HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
      socket.destroy();
      return;
    }
    if (pathname !== WS_PATH) {
      socket.write("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
      socket.destroy();
      return;
    }
    this.wss.handleUpgrade(req, socket, head, (ws) => {
      this.wss.emit("connection", ws, req);
    });
  }

  private onConnection(ws: WebSocket): void {
    const conn: ClientConn = {
      ws,
      authenticated: false,
      user: null,
      sessionId: null,
      authTimer: null,
      limiter: new TokenBucketLimiter(60, 1_000),
      queue: Promise.resolve(),
      cleaned: false,
    };
    this.clients.add(conn);
    conn.authTimer = setTimeout(() => {
      if (conn.authenticated || conn.cleaned) return;
      this.send(conn, {
        type: "error",
        code: "unauthorized",
        message: "authentication timeout",
      });
      ws.close(CLOSE_CODES.authTimeout, "authentication timeout");
    }, AUTH_TIMEOUT_MS);

    ws.on("message", (data, isBinary) => {
      conn.queue = conn.queue
        .then(async () => {
          if (conn.cleaned || conn.ws.readyState !== WebSocket.OPEN) return;
          const decision = conn.limiter.check("ws");
          if (!decision.allowed) {
            this.send(conn, {
              type: "error",
              code: "rate_limited",
              message: "too many messages",
            });
            ws.close(CLOSE_CODES.rateLimited, "rate limited");
            return;
          }
          if (isBinary) {
            ws.close(1003, "text messages only");
            return;
          }
          await this.handleTextMessage(conn, rawDataToBuffer(data).toString("utf8"));
        })
        .catch(() => {
          // Defensive: handleTextMessage catches all expected failures.
          if (!conn.cleaned) {
            this.send(conn, {
              type: "error",
              code: "internal_error",
              message: "internal server error",
            });
          }
        });
    });
    ws.on("close", () => this.cleanup(conn));
    ws.on("error", () => this.cleanup(conn));
  }

  private cleanup(conn: ClientConn): void {
    if (conn.cleaned) return;
    conn.cleaned = true;
    if (conn.authTimer !== null) {
      clearTimeout(conn.authTimer);
      conn.authTimer = null;
    }
    this.clients.delete(conn);
    if (conn.sessionId !== null) {
      const set = this.bySession.get(conn.sessionId);
      if (set !== undefined) {
        set.delete(conn);
        if (set.size === 0) this.bySession.delete(conn.sessionId);
      }
    }
    if (conn.user !== null) {
      const user = conn.user;
      const set = this.byUser.get(user.id);
      if (set !== undefined) {
        set.delete(conn);
        if (set.size === 0) {
          this.byUser.delete(user.id);
          this.context.voice.onUserDisconnected(user.id);
        }
      }
    }
  }

  private send(conn: ClientConn, event: ServerMessage): void {
    if (conn.cleaned || conn.ws.readyState !== WebSocket.OPEN) return;
    if (conn.ws.bufferedAmount > 1_048_576) {
      conn.ws.terminate();
      return;
    }
    conn.ws.send(JSON.stringify(event));
  }

  private sendError(
    conn: ClientConn,
    code: ErrorCode,
    message: string,
    requestId?: string,
  ): void {
    this.send(conn, {
      type: "error",
      ...(requestId !== undefined ? { requestId } : {}),
      code,
      message,
    });
  }

  broadcast(event: ServerMessage): void {
    const payload = JSON.stringify(event);
    for (const conn of this.clients) {
      if (!conn.authenticated || conn.cleaned) continue;
      if (conn.ws.readyState !== WebSocket.OPEN) continue;
      if (conn.ws.bufferedAmount > 1_048_576) {
        conn.ws.terminate();
        continue;
      }
      conn.ws.send(payload);
    }
  }

  closeSession(sessionId: string): void {
    const set = this.bySession.get(sessionId);
    if (set === undefined) return;
    for (const conn of [...set]) {
      conn.ws.close(CLOSE_CODES.unauthorized, "session revoked");
    }
  }

  stop(): void {
    for (const conn of [...this.clients]) {
      if (conn.authTimer !== null) clearTimeout(conn.authTimer);
      conn.cleaned = true;
      conn.ws.close(1001, "server shutdown");
    }
    this.clients.clear();
    this.bySession.clear();
    this.byUser.clear();
    this.wss.close();
  }

  private async handleTextMessage(conn: ClientConn, text: string): Promise<void> {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      this.sendError(conn, "bad_request", "invalid JSON");
      return;
    }
    if (!isPlainObject(parsed)) {
      this.sendError(conn, "bad_request", "message must be a JSON object");
      return;
    }
    const body = parsed;
    const requestId = safeStringField(body, "requestId");
    try {
      if (!conn.authenticated) {
        await this.handleAuth(conn, body);
        return;
      }
      await this.dispatch(conn, body, requestId);
    } catch (error) {
      if (error instanceof ValidationError) {
        this.sendError(conn, "bad_request", error.message, requestId);
        return;
      }
      if (error instanceof AppError) {
        this.sendError(conn, error.code, error.message, requestId);
        return;
      }
      console.error("backend: websocket handler failed");
      this.sendError(conn, "internal_error", "internal server error", requestId);
    }
  }

  private async handleAuth(
    conn: ClientConn,
    body: Record<string, unknown>,
  ): Promise<void> {
    if (body.type !== "auth") {
      this.sendError(conn, "unauthorized", "first message must be auth");
      conn.ws.close(CLOSE_CODES.unauthorized, "authentication required");
      return;
    }
    if (body.apiVersion !== API_VERSION) {
      const message = `API version mismatch: client ${String(body.apiVersion)}, server ${API_VERSION}`;
      this.send(conn, { type: "error", code: "version_mismatch", message });
      conn.ws.close(CLOSE_CODES.versionMismatch, "API version mismatch");
      return;
    }
    if (body.voiceProtocolVersion !== VOICE_PROTOCOL_VERSION) {
      const message = `voice protocol version mismatch: client ${String(body.voiceProtocolVersion)}, server ${VOICE_PROTOCOL_VERSION}`;
      this.send(conn, { type: "error", code: "version_mismatch", message });
      conn.ws.close(CLOSE_CODES.versionMismatch, "voice protocol version mismatch");
      return;
    }
    let token: string;
    try {
      token = validateToken(body.token, "token");
    } catch {
      this.sendError(conn, "unauthorized", "authentication failed");
      conn.ws.close(CLOSE_CODES.unauthorized, "authentication failed");
      return;
    }
    const auth = await authenticateToken(this.context.pool, token);
    if (auth === null) {
      this.sendError(conn, "unauthorized", "authentication failed");
      conn.ws.close(CLOSE_CODES.unauthorized, "authentication failed");
      return;
    }
    if (conn.cleaned || conn.ws.readyState !== WebSocket.OPEN) return;
    if (conn.authTimer !== null) {
      clearTimeout(conn.authTimer);
      conn.authTimer = null;
    }
    conn.authenticated = true;
    conn.user = auth.user;
    conn.sessionId = auth.sessionId;
    let sessionSet = this.bySession.get(auth.sessionId);
    if (sessionSet === undefined) {
      sessionSet = new Set();
      this.bySession.set(auth.sessionId, sessionSet);
    }
    sessionSet.add(conn);
    let userSet = this.byUser.get(auth.user.id);
    if (userSet === undefined) {
      userSet = new Set();
      this.byUser.set(auth.user.id, userSet);
    }
    userSet.add(conn);
    this.context.voice.onUserConnected(auth.user.id);
    const channels = await listChannels(this.context.pool);
    if (conn.cleaned || conn.ws.readyState !== WebSocket.OPEN) return;
    this.send(conn, {
      type: "ready",
      user: auth.user,
      channels,
      voice: this.context.voice.snapshotForUser(auth.user.id),
      apiVersion: API_VERSION,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
    });
  }

  private async dispatch(
    conn: ClientConn,
    body: Record<string, unknown>,
    requestId: string | undefined,
  ): Promise<void> {
    const user = conn.user;
    if (user === null) return;
    const type = body.type;
    switch (type) {
      case "auth":
        throw new AppError(400, "bad_request", "already authenticated");
      case "ping": {
        let validatedRequestId: string | undefined;
        if (body.requestId !== undefined) {
          validatedRequestId = validateRequestId(body.requestId);
        }
        this.send(conn, {
          type: "pong",
          ...(validatedRequestId !== undefined ? { requestId: validatedRequestId } : {}),
        });
        return;
      }
      case "send_message": {
        const reqId = validateRequestId(body.requestId);
        const channelId = parseId(body.channelId, "channelId");
        const clientId = validateClientId(body.clientId);
        const content = validateMessageContent(body.content);
        const result = await createMessage(this.context.pool, {
          channelId,
          author: { id: user.id, name: user.name },
          clientId,
          content,
        });
        if (!result.duplicate) {
          this.broadcast({ type: "message_created", message: result.message });
        }
        this.send(conn, {
          type: "message_ack",
          requestId: reqId,
          message: result.message,
          duplicate: result.duplicate,
        });
        return;
      }
      case "delete_message": {
        const reqId = validateRequestId(body.requestId);
        const messageId = parseId(body.messageId, "messageId");
        const deleted = await deleteMessage(this.context.pool, messageId, {
          id: user.id,
          role: user.role,
        });
        this.broadcast({
          type: "message_deleted",
          channelId: deleted.channelId,
          messageId: deleted.id,
        });
        this.send(conn, {
          type: "delete_ack",
          requestId: reqId,
          messageId: deleted.id,
        });
        return;
      }
      case "join_voice": {
        const reqId = validateRequestId(body.requestId);
        const joined = await this.context.voice.joinVoice(user);
        this.send(conn, {
          type: "voice_joined",
          requestId: reqId,
          voice: joined.voice,
          streams: joined.streams,
        });
        return;
      }
      case "leave_voice": {
        const reqId = validateRequestId(body.requestId);
        await this.context.voice.leaveVoice(user);
        this.send(conn, { type: "voice_left", requestId: reqId });
        return;
      }
      default:
        this.sendError(conn, "unknown_message", "unknown message type", requestId);
    }
  }
}
