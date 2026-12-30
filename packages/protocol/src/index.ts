// Shared HTTP/WS protocol types, limits and version constants.
// Wire messages are JSON over HTTPS/WSS; authentication is Ed25519
// challenge-response plus an optional server-wide password.

export const API_VERSION = 1;
export const VOICE_PROTOCOL_VERSION = 1;

export const WS_PATH = "/ws";

export const VOICE_KEEPALIVE_RETRY_MS = 250;
export const VOICE_KEEPALIVE_INTERVAL_MS = 5_000;
export const VOICE_FIRST_REPLY_TIMEOUT_MS = 5_000;
export const VOICE_ESTABLISHED_TIMEOUT_MS = 15_000;

export const MAX_USER_NAME_LENGTH = 32;
export const MAX_CHANNEL_NAME_LENGTH = 64;
export const MAX_MESSAGE_CODE_POINTS = 4_000;
export const MAX_CLIENT_ID_LENGTH = 64;
export const MAX_REQUEST_ID_LENGTH = 64;
export const MAX_JSON_BODY_BYTES = 64 * 1024;
export const MAX_WS_MESSAGE_BYTES = 64 * 1024;

export const CLOSE_CODES = {
  unauthorized: 4001,
  versionMismatch: 4002,
  authTimeout: 4003,
  rateLimited: 4008,
} as const;

export type Role = "admin" | "member";

export type User = {
  id: string;
  name: string;
  role: Role;
  createdAt: string;
};

export type Channel = {
  id: string;
  name: string;
  createdAt: string;
};

export type MessageAuthor = {
  id: string;
  name: string;
};

export type Message = {
  id: string;
  channelId: string;
  author: MessageAuthor;
  clientId: string;
  content: string;
  createdAt: string;
};

export type InviteCreated = {
  id: string;
  token: string;
  expiresAt: string;
};

export type VoiceCredentials = {
  host: string;
  port: number;
  protocolVersion: number;
  sessionId: string;
  streamId: string;
  c2sKey: string;
  s2cKey: string;
  keepaliveRetryMs: number;
  keepaliveIntervalMs: number;
  firstReplyTimeoutMs: number;
  establishedTimeoutMs: number;
};

export type VoiceStream = {
  streamId: string;
  userId: string;
  name: string;
};

export type VoiceState = {
  streams: VoiceStream[];
  self: VoiceCredentials | null;
};

export type ErrorCode =
  | "bad_request"
  | "unauthorized"
  | "forbidden"
  | "not_found"
  | "conflict"
  | "name_taken"
  | "identity_registered"
  | "invalid_invite"
  | "invalid_challenge"
  | "rate_limited"
  | "payload_too_large"
  | "version_mismatch"
  | "internal_error"
  | "unknown_message"
  | "voice_unavailable"
  | "voice_join_failed"
  | "not_in_voice";

// --- HTTP request/response bodies (version 1) ---

export type PublicKeyRequest = {
  publicKey: string;
};

export type ChallengeResponse = {
  challengeId: string;
  challenge: string;
  expiresAt: string;
};

export type RegisterChallengeRequest = {
  publicKey: string;
  name: string;
};

export type RegisterRequest = {
  challengeId: string;
  invite: string;
  signature: string;
  serverPassword?: string;
};

export type LoginRequest = {
  challengeId: string;
  signature: string;
  serverPassword?: string;
};

export type AuthResponse = {
  token: string;
  expiresAt: string;
  user: User;
};

export type CreateInviteRequest = {
  expiresInSeconds?: number;
};

export type CreateChannelRequest = {
  name: string;
};

export type RenameChannelRequest = {
  name: string;
};

export type SendMessageRequest = {
  clientId: string;
  content: string;
};

export type MessageListResponse = {
  messages: Message[];
};

export type MessageCreateResponse = {
  message: Message;
  duplicate: boolean;
};

export type ApiErrorBody = {
  error: {
    code: ErrorCode;
    message: string;
  };
};

// --- WebSocket client -> server messages ---

export type AuthMessage = {
  type: "auth";
  apiVersion: number;
  voiceProtocolVersion: number;
  token: string;
};

export type ParsePingMessage = {
  type: "ping";
  requestId?: string;
};

export type SendMessageMessage = {
  type: "send_message";
  requestId: string;
  channelId: string;
  clientId: string;
  content: string;
};

export type DeleteMessageMessage = {
  type: "delete_message";
  requestId: string;
  messageId: string;
};

export type JoinVoiceMessage = {
  type: "join_voice";
  requestId: string;
};

export type LeaveVoiceMessage = {
  type: "leave_voice";
  requestId: string;
};

export type ClientMessage =
  | AuthMessage
  | ParsePingMessage
  | SendMessageMessage
  | DeleteMessageMessage
  | JoinVoiceMessage
  | LeaveVoiceMessage;

// --- WebSocket server -> client messages ---

export type ReadyEvent = {
  type: "ready";
  user: User;
  channels: Channel[];
  voice: VoiceState;
  apiVersion: number;
  voiceProtocolVersion: number;
};

export type ErrorEvent = {
  type: "error";
  requestId?: string;
  code: ErrorCode;
  message: string;
};

export type PongEvent = {
  type: "pong";
  requestId?: string;
};

export type MessageAckEvent = {
  type: "message_ack";
  requestId: string;
  message: Message;
  duplicate: boolean;
};

export type DeleteAckEvent = {
  type: "delete_ack";
  requestId: string;
  messageId: string;
};

export type MessageCreatedEvent = {
  type: "message_created";
  message: Message;
};

export type MessageDeletedEvent = {
  type: "message_deleted";
  channelId: string;
  messageId: string;
};

export type ChannelCreatedEvent = {
  type: "channel_created";
  channel: Channel;
};

export type ChannelRenamedEvent = {
  type: "channel_renamed";
  channel: Channel;
};

export type ChannelDeletedEvent = {
  type: "channel_deleted";
  channelId: string;
};

export type VoiceJoinedEvent = {
  type: "voice_joined";
  requestId: string;
  voice: VoiceCredentials;
  streams: VoiceStream[];
};

export type VoiceLeftEvent = {
  type: "voice_left";
  requestId: string;
};

export type VoiceStreamAddedEvent = {
  type: "voice_stream_added";
  stream: VoiceStream;
};

export type VoiceStreamRemovedEvent = {
  type: "voice_stream_removed";
  streamId: string;
};

export type VoiceResetEvent = {
  type: "voice_reset";
};

export type ServerMessage =
  | ReadyEvent
  | ErrorEvent
  | PongEvent
  | MessageAckEvent
  | DeleteAckEvent
  | MessageCreatedEvent
  | MessageDeletedEvent
  | ChannelCreatedEvent
  | ChannelRenamedEvent
  | ChannelDeletedEvent
  | VoiceJoinedEvent
  | VoiceLeftEvent
  | VoiceStreamAddedEvent
  | VoiceStreamRemovedEvent
  | VoiceResetEvent;
