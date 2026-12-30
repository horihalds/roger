import type { IncomingMessage, ServerResponse } from "node:http";

import {
  API_VERSION,
  MAX_JSON_BODY_BYTES,
  VOICE_PROTOCOL_VERSION,
  type AuthResponse,
  type ErrorCode,
  type User,
} from "../../../packages/protocol/src/index.ts";
import {
  loginSigningPayload,
  registerSigningPayload,
  verifyEd25519,
  verifyServerPassword,
} from "./auth.ts";
import type { BackendContext } from "./context.ts";
import { AppError } from "./errors.ts";
import { resolveRequestOrigin } from "./trusted-proxy.ts";
import {
  ValidationError,
  isPlainObject,
  parseId,
  parsePublicKey,
  parseSignature,
  validateChannelName,
  validateChallengeId,
  validateClientId,
  validateExpiresInSeconds,
  validateMessageContent,
  validateServerPasswordField,
  validateToken,
  validateUserName,
} from "./validation.ts";
import {
  authenticateToken,
  createChannel,
  createInvite,
  createLoginSession,
  createMessage,
  deleteChannel,
  deleteMessage,
  findUserByPublicKey,
  listChannels,
  listMessages,
  registerUserWithInvite,
  renameChannel,
  revokeSession,
} from "./store.ts";

function sendJson(
  res: ServerResponse,
  status: number,
  body: unknown,
  headers: Record<string, string> = {},
): void {
  if (res.writableEnded) return;
  const data = Buffer.from(JSON.stringify(body), "utf8");
  const finalHeaders: Record<string, string> = {
    "content-type": "application/json; charset=utf-8",
    "content-length": String(data.length),
    "x-content-type-options": "nosniff",
    "cache-control": "no-store",
    ...headers,
  };
  res.writeHead(status, finalHeaders);
  res.end(data);
}

function sendError(
  res: ServerResponse,
  status: number,
  code: ErrorCode,
  message: string,
  headers: Record<string, string> = {},
): void {
  sendJson(res, status, { error: { code, message } }, headers);
}

async function readJsonObject(
  req: IncomingMessage,
  allowEmpty = false,
): Promise<Record<string, unknown>> {
  const contentType = req.headers["content-type"];
  if (
    typeof contentType !== "string" ||
    !/^application\/json(?:\s*;.*)?$/i.test(contentType)
  ) {
    throw new AppError(400, "bad_request", "content-type must be application/json");
  }
  const contentLengthHeader = req.headers["content-length"];
  if (contentLengthHeader !== undefined) {
    if (!/^[0-9]+$/.test(contentLengthHeader)) {
      throw new AppError(400, "bad_request", "invalid content-length");
    }
    if (Number(contentLengthHeader) > MAX_JSON_BODY_BYTES) {
      throw new AppError(413, "payload_too_large", "request body is too large");
    }
  }
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buffer = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk as Uint8Array);
    total += buffer.length;
    if (total > MAX_JSON_BODY_BYTES) {
      throw new AppError(413, "payload_too_large", "request body is too large");
    }
    chunks.push(buffer);
  }
  if (total === 0) {
    if (allowEmpty) return {};
    throw new AppError(400, "bad_request", "request body is required");
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(Buffer.concat(chunks).toString("utf8"));
  } catch {
    throw new AppError(400, "bad_request", "invalid JSON body");
  }
  if (!isPlainObject(parsed)) {
    throw new AppError(400, "bad_request", "request body must be a JSON object");
  }
  return parsed;
}

async function requireAuth(
  context: BackendContext,
  req: IncomingMessage,
): Promise<{ sessionId: string; user: User }> {
  const header = req.headers.authorization;
  if (typeof header !== "string") {
    throw new AppError(401, "unauthorized", "authentication required");
  }
  const match = /^Bearer ([A-Za-z0-9_-]{43})$/.exec(header.trim());
  if (match?.[1] === undefined) {
    throw new AppError(401, "unauthorized", "authentication required");
  }
  const auth = await authenticateToken(context.pool, match[1]);
  if (auth === null) {
    throw new AppError(401, "unauthorized", "authentication failed");
  }
  return auth;
}

function requireAdmin(user: { role: string }): void {
  if (user.role !== "admin") {
    throw new AppError(403, "forbidden", "admin permission required");
  }
}

function rateLimit(
  limiter: { check(key: string): { allowed: boolean; retryAfterSeconds: number } },
  key: string,
): void {
  const decision = limiter.check(key);
  if (!decision.allowed) {
    const error = new AppError(429, "rate_limited", "too many requests");
    (error as AppError & { retryAfterSeconds?: number }).retryAfterSeconds =
      decision.retryAfterSeconds;
    throw error;
  }
}

function parseOptionalCursor(raw: string | null, field: string): string | undefined {
  if (raw === null) return undefined;
  return parseId(raw, field);
}

function parseLimit(raw: string | null): number {
  if (raw === null) return 50;
  if (!/^[0-9]{1,3}$/.test(raw)) {
    throw new ValidationError("limit must be an integer between 1 and 100");
  }
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 1 || value > 100) {
    throw new ValidationError("limit must be an integer between 1 and 100");
  }
  return value;
}

async function route(
  context: BackendContext,
  req: IncomingMessage,
  res: ServerResponse,
): Promise<void> {
  const origin = resolveRequestOrigin(
    req.socket.remoteAddress,
    req.headers,
    context.proxies,
  );
  const url = new URL(req.url ?? "/", "https://placeholder.invalid");
  const pathname = url.pathname;
  const method = req.method ?? "GET";

  if (pathname === "/healthz") {
    if (method !== "GET") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    sendJson(res, 200, {
      ok: true,
      apiVersion: API_VERSION,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
    });
    return;
  }

  if (pathname === "/api/v1/auth/login/challenge") {
    if (method !== "POST") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    rateLimit(context.loginLimiter, origin.clientAddress);
    const body = await readJsonObject(req);
    const publicKey = parsePublicKey(body.publicKey);
    const challenge = context.challenges.issue({ purpose: "login", publicKey });
    sendJson(res, 200, {
      challengeId: challenge.id,
      challenge: challenge.challengeHex,
      expiresAt: challenge.expiresAt,
    });
    return;
  }

  if (pathname === "/api/v1/auth/login") {
    if (method !== "POST") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    rateLimit(context.loginLimiter, origin.clientAddress);
    const body = await readJsonObject(req);
    const challengeId = validateChallengeId(body.challengeId);
    const signature = parseSignature(body.signature);
    const password = validateServerPasswordField(body.serverPassword);
    const record = context.challenges.consume(challengeId);
    if (record === null || record.purpose !== "login") {
      throw new AppError(401, "invalid_challenge", "challenge is invalid or expired");
    }
    const signatureOk = verifyEd25519(
      record.publicKey,
      loginSigningPayload(record.challenge),
      signature,
    );
    const passwordOk = verifyServerPassword(context.config.serverPassword, password);
    if (!signatureOk || !passwordOk) {
      throw new AppError(401, "unauthorized", "authentication failed");
    }
    const user = await findUserByPublicKey(context.pool, record.publicKey);
    if (user === null) {
      throw new AppError(401, "unauthorized", "authentication failed");
    }
    const session = await createLoginSession(context.pool, user.id);
    const response: AuthResponse = {
      token: session.token,
      expiresAt: session.expiresAt,
      user: { id: user.id, name: user.name, role: user.role, createdAt: user.createdAt },
    };
    sendJson(res, 200, response);
    return;
  }

  if (pathname === "/api/v1/auth/register/challenge") {
    if (method !== "POST") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    rateLimit(context.registerLimiter, origin.clientAddress);
    const body = await readJsonObject(req);
    const publicKey = parsePublicKey(body.publicKey);
    const name = validateUserName(body.name);
    const challenge = context.challenges.issue({ purpose: "register", publicKey, name });
    sendJson(res, 200, {
      challengeId: challenge.id,
      challenge: challenge.challengeHex,
      expiresAt: challenge.expiresAt,
    });
    return;
  }

  if (pathname === "/api/v1/auth/register") {
    if (method !== "POST") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    rateLimit(context.registerLimiter, origin.clientAddress);
    const body = await readJsonObject(req);
    const challengeId = validateChallengeId(body.challengeId);
    const invite = validateToken(body.invite, "invite");
    const signature = parseSignature(body.signature);
    const password = validateServerPasswordField(body.serverPassword);
    const record = context.challenges.consume(challengeId);
    if (
      record === null ||
      record.purpose !== "register" ||
      record.name === undefined
    ) {
      throw new AppError(401, "invalid_challenge", "challenge is invalid or expired");
    }
    const signatureOk = verifyEd25519(
      record.publicKey,
      registerSigningPayload(record.challenge),
      signature,
    );
    const passwordOk = verifyServerPassword(context.config.serverPassword, password);
    if (!signatureOk || !passwordOk) {
      throw new AppError(401, "unauthorized", "authentication failed");
    }
    const registered = await registerUserWithInvite(context.pool, {
      name: record.name,
      publicKey: record.publicKey,
      inviteToken: invite,
    });
    const response: AuthResponse = {
      token: registered.token,
      expiresAt: registered.expiresAt,
      user: registered.user,
    };
    sendJson(res, 201, response);
    return;
  }

  if (pathname === "/api/v1/auth/logout") {
    if (method !== "POST") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    const auth = await requireAuth(context, req);
    await context.voice.leaveVoice(auth.user);
    await revokeSession(context.pool, auth.sessionId, auth.user.id);
    context.closeSessionConnections(auth.sessionId);
    sendJson(res, 200, { ok: true });
    return;
  }

  if (pathname === "/api/v1/me") {
    if (method !== "GET") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    const auth = await requireAuth(context, req);
    sendJson(res, 200, { user: auth.user });
    return;
  }

  if (pathname === "/api/v1/invites") {
    if (method !== "POST") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    const auth = await requireAuth(context, req);
    requireAdmin(auth.user);
    const body = await readJsonObject(req, true);
    const expiresInSeconds = validateExpiresInSeconds(body.expiresInSeconds);
    const invite = await createInvite(context.pool, auth.user.id, expiresInSeconds);
    sendJson(res, 201, invite);
    return;
  }

  if (pathname === "/api/v1/channels") {
    const auth = await requireAuth(context, req);
    if (method === "GET") {
      const channels = await listChannels(context.pool);
      sendJson(res, 200, { channels });
      return;
    }
    if (method === "POST") {
      requireAdmin(auth.user);
      const body = await readJsonObject(req);
      const name = validateChannelName(body.name);
      const channel = await createChannel(context.pool, name, auth.user.id);
      context.broadcast({ type: "channel_created", channel });
      sendJson(res, 201, { channel });
      return;
    }
    sendError(res, 405, "bad_request", "method not allowed");
    return;
  }

  const channelMessagesMatch = /^\/api\/v1\/channels\/([^/]+)\/messages$/.exec(pathname);
  if (channelMessagesMatch !== null) {
    const auth = await requireAuth(context, req);
    const channelId = parseId(channelMessagesMatch[1], "channelId");
    if (method === "GET") {
      const before = parseOptionalCursor(url.searchParams.get("before"), "before");
      const after = parseOptionalCursor(url.searchParams.get("after"), "after");
      if (before !== undefined && after !== undefined) {
        throw new ValidationError("before and after cannot be combined");
      }
      const limit = parseLimit(url.searchParams.get("limit"));
      const messages = await listMessages(context.pool, channelId, {
        ...(before !== undefined ? { before } : {}),
        ...(after !== undefined ? { after } : {}),
        limit,
      });
      sendJson(res, 200, { messages });
      return;
    }
    if (method === "POST") {
      const body = await readJsonObject(req);
      const clientId = validateClientId(body.clientId);
      const content = validateMessageContent(body.content);
      const result = await createMessage(context.pool, {
        channelId,
        author: { id: auth.user.id, name: auth.user.name },
        clientId,
        content,
      });
      if (!result.duplicate) {
        context.broadcast({ type: "message_created", message: result.message });
      }
      sendJson(res, result.duplicate ? 200 : 201, {
        message: result.message,
        duplicate: result.duplicate,
      });
      return;
    }
    sendError(res, 405, "bad_request", "method not allowed");
    return;
  }

  const channelMatch = /^\/api\/v1\/channels\/([^/]+)$/.exec(pathname);
  if (channelMatch !== null) {
    const auth = await requireAuth(context, req);
    requireAdmin(auth.user);
    const channelId = parseId(channelMatch[1], "channelId");
    if (method === "PATCH") {
      const body = await readJsonObject(req);
      const name = validateChannelName(body.name);
      const channel = await renameChannel(context.pool, channelId, name);
      if (channel === null) {
        throw new AppError(404, "not_found", "channel not found");
      }
      context.broadcast({ type: "channel_renamed", channel });
      sendJson(res, 200, { channel });
      return;
    }
    if (method === "DELETE") {
      const deleted = await deleteChannel(context.pool, channelId);
      if (!deleted) {
        throw new AppError(404, "not_found", "channel not found");
      }
      context.broadcast({ type: "channel_deleted", channelId });
      sendJson(res, 200, { channelId });
      return;
    }
    sendError(res, 405, "bad_request", "method not allowed");
    return;
  }

  const messageMatch = /^\/api\/v1\/messages\/([^/]+)$/.exec(pathname);
  if (messageMatch !== null) {
    if (method !== "DELETE") {
      sendError(res, 405, "bad_request", "method not allowed");
      return;
    }
    const auth = await requireAuth(context, req);
    const messageId = parseId(messageMatch[1], "messageId");
    const deleted = await deleteMessage(context.pool, messageId, {
      id: auth.user.id,
      role: auth.user.role,
    });
    context.broadcast({
      type: "message_deleted",
      channelId: deleted.channelId,
      messageId: deleted.id,
    });
    sendJson(res, 200, { messageId: deleted.id, channelId: deleted.channelId });
    return;
  }

  sendError(res, 404, "not_found", "not found");
}

export const ALLOWED_CORS_ORIGINS: ReadonlySet<string> = new Set([
  "tauri://localhost",
  "http://tauri.localhost",
  "https://tauri.localhost",
  "http://localhost:5173",
  "http://127.0.0.1:5173",
]);

export function createRequestHandler(
  context: BackendContext,
): (req: IncomingMessage, res: ServerResponse) => void {
  return (req, res) => {
    res.setHeader("vary", "Origin");
    const origin = req.headers.origin;
    if (typeof origin === "string" && ALLOWED_CORS_ORIGINS.has(origin)) {
      res.setHeader("access-control-allow-origin", origin);
      res.setHeader("access-control-allow-methods", "GET, POST, PATCH, DELETE, OPTIONS");
      res.setHeader("access-control-allow-headers", "authorization, content-type");
      res.setHeader("access-control-max-age", "600");
    }
    if (req.method === "OPTIONS") {
      res.writeHead(204);
      res.end();
      return;
    }
    route(context, req, res).catch((error: unknown) => {
      if (res.writableEnded) return;
      if (error instanceof ValidationError) {
        sendError(res, 400, "bad_request", error.message);
        return;
      }
      if (error instanceof AppError) {
        const extra: Record<string, string> =
          error.code === "rate_limited" &&
          typeof (error as AppError & { retryAfterSeconds?: number }).retryAfterSeconds ===
            "number"
            ? {
                "retry-after": String(
                  (error as AppError & { retryAfterSeconds?: number }).retryAfterSeconds,
                ),
              }
            : {};
        sendError(res, error.status, error.code, error.message, extra);
        return;
      }
      console.error(
        `backend: request failed: ${error instanceof Error ? error.name : "error"}`,
      );
      sendError(res, 500, "internal_error", "internal server error");
    });
  };
}
