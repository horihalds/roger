import type {
  AuthResponse,
  ChallengeResponse,
  Channel,
  InviteCreated,
  Message,
  MessageCreateResponse,
  MessageListResponse,
  PublicKeyRequest,
  User,
} from "../protocol.ts";
import { apiUrl } from "./serverUrl.ts";

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
}

type ErrorBody = { error?: { code?: string; message?: string } };

async function request<T>(
  serverUrl: string,
  method: string,
  path: string,
  options: { token?: string; body?: unknown } = {},
): Promise<T> {
  const headers: Record<string, string> = {};
  if (options.body !== undefined) headers["content-type"] = "application/json";
  if (options.token !== undefined) headers.authorization = `Bearer ${options.token}`;
  let response: Response;
  try {
    response = await fetch(apiUrl(serverUrl, path), {
      method,
      headers,
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
    });
  } catch {
    throw new ApiError(0, "network_error", "Could not reach the server");
  }
  const text = await response.text();
  let parsed: unknown;
  if (text.length > 0) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = undefined;
    }
  }
  if (!response.ok) {
    const errorBody = parsed as ErrorBody | undefined;
    throw new ApiError(
      response.status,
      errorBody?.error?.code ?? "request_failed",
      errorBody?.error?.message ?? `Request failed (${response.status})`,
    );
  }
  return parsed as T;
}

export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) return error.message;
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return "Unexpected error";
}

export const api = {
  loginChallenge(serverUrl: string, publicKey: string): Promise<ChallengeResponse> {
    const body: PublicKeyRequest = { publicKey };
    return request(serverUrl, "POST", "/api/v1/auth/login/challenge", { body });
  },
  login(
    serverUrl: string,
    challengeId: string,
    signature: string,
    serverPassword?: string,
  ): Promise<AuthResponse> {
    return request(serverUrl, "POST", "/api/v1/auth/login", {
      body: {
        challengeId,
        signature,
        ...(serverPassword !== undefined && serverPassword.length > 0
          ? { serverPassword }
          : {}),
      },
    });
  },
  registerChallenge(
    serverUrl: string,
    publicKey: string,
    name: string,
  ): Promise<ChallengeResponse> {
    return request(serverUrl, "POST", "/api/v1/auth/register/challenge", {
      body: { publicKey, name },
    });
  },
  register(
    serverUrl: string,
    challengeId: string,
    invite: string,
    signature: string,
    serverPassword?: string,
  ): Promise<AuthResponse> {
    return request(serverUrl, "POST", "/api/v1/auth/register", {
      body: {
        challengeId,
        invite,
        signature,
        ...(serverPassword !== undefined && serverPassword.length > 0
          ? { serverPassword }
          : {}),
      },
    });
  },
  logout(serverUrl: string, token: string): Promise<{ ok: boolean }> {
    return request(serverUrl, "POST", "/api/v1/auth/logout", { token });
  },
  me(serverUrl: string, token: string): Promise<{ user: User }> {
    return request(serverUrl, "GET", "/api/v1/me", { token });
  },
  createInvite(serverUrl: string, token: string): Promise<InviteCreated> {
    return request(serverUrl, "POST", "/api/v1/invites", { token, body: {} });
  },
  listChannels(serverUrl: string, token: string): Promise<{ channels: Channel[] }> {
    return request(serverUrl, "GET", "/api/v1/channels", { token });
  },
  createChannel(serverUrl: string, token: string, name: string): Promise<{ channel: Channel }> {
    return request(serverUrl, "POST", "/api/v1/channels", { token, body: { name } });
  },
  renameChannel(
    serverUrl: string,
    token: string,
    channelId: string,
    name: string,
  ): Promise<{ channel: Channel }> {
    return request(serverUrl, "PATCH", `/api/v1/channels/${encodeURIComponent(channelId)}`, {
      token,
      body: { name },
    });
  },
  deleteChannel(serverUrl: string, token: string, channelId: string): Promise<{ channelId: string }> {
    return request(serverUrl, "DELETE", `/api/v1/channels/${encodeURIComponent(channelId)}`, {
      token,
    });
  },
  listMessages(
    serverUrl: string,
    token: string,
    channelId: string,
    options: { before?: string; after?: string; limit?: number } = {},
  ): Promise<MessageListResponse> {
    const params = new URLSearchParams();
    if (options.before !== undefined) params.set("before", options.before);
    if (options.after !== undefined) params.set("after", options.after);
    if (options.limit !== undefined) params.set("limit", String(options.limit));
    const query = params.toString();
    return request(
      serverUrl,
      "GET",
      `/api/v1/channels/${encodeURIComponent(channelId)}/messages${query.length > 0 ? `?${query}` : ""}`,
      { token },
    );
  },
  sendMessage(
    serverUrl: string,
    token: string,
    channelId: string,
    clientId: string,
    content: string,
  ): Promise<MessageCreateResponse> {
    return request(serverUrl, "POST", `/api/v1/channels/${encodeURIComponent(channelId)}/messages`, {
      token,
      body: { clientId, content },
    });
  },
  deleteMessage(
    serverUrl: string,
    token: string,
    messageId: string,
  ): Promise<{ messageId: string; channelId: string }> {
    return request(serverUrl, "DELETE", `/api/v1/messages/${encodeURIComponent(messageId)}`, {
      token,
    });
  },
};

export function isMessage(value: unknown): value is Message {
  return typeof value === "object" && value !== null;
}
