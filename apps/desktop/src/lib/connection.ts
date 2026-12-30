import {
  API_VERSION,
  CLOSE_CODES,
  VOICE_PROTOCOL_VERSION,
  type ClientMessage,
  type ServerMessage,
} from "../protocol.ts";
import { wsUrl } from "./serverUrl.ts";

export type ConnectionStatus = "connecting" | "connected" | "reconnecting" | "disconnected";

export type ConnectionOptions = {
  serverUrl: string;
  token: string;
  onEvent: (message: ServerMessage) => void;
  onStatus: (status: ConnectionStatus) => void;
  onFatal: (reason: string) => void;
};

export class RogerConnection {
  private readonly options: ConnectionOptions;
  private socket: WebSocket | null = null;
  private stopped = false;
  private authenticated = false;
  private attempts = 0;
  private reconnectTimer: number | null = null;
  private authTimer: number | null = null;
  private lastAuthError: string | null = null;

  constructor(options: ConnectionOptions) {
    this.options = options;
  }

  start(): void {
    if (!this.stopped && this.socket !== null) return;
    this.stopped = false;
    this.open();
  }

  private clearTimers(): void {
    if (this.reconnectTimer !== null) {
      window.clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.authTimer !== null) {
      window.clearTimeout(this.authTimer);
      this.authTimer = null;
    }
  }

  private open(): void {
    if (this.stopped) return;
    this.options.onStatus(this.attempts === 0 ? "connecting" : "reconnecting");
    let socket: WebSocket;
    try {
      socket = new WebSocket(wsUrl(this.options.serverUrl));
    } catch {
      this.options.onFatal("Invalid server URL");
      return;
    }
    this.socket = socket;
    socket.onopen = () => {
      if (this.socket !== socket || this.stopped) return;
      this.authenticated = false;
      this.lastAuthError = null;
      this.sendRaw({
        type: "auth",
        apiVersion: API_VERSION,
        voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
        token: this.options.token,
      });
      this.authTimer = window.setTimeout(() => {
        this.authTimer = null;
        if (!this.authenticated && this.socket === socket) {
          this.lastAuthError = "Authentication timed out";
          socket.close(CLOSE_CODES.authTimeout, "authentication timeout");
        }
      }, 8_000);
    };
    socket.onmessage = (event) => {
      if (this.socket !== socket) return;
      if (typeof event.data !== "string") return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(event.data);
      } catch {
        return;
      }
      if (
        typeof parsed !== "object" ||
        parsed === null ||
        typeof (parsed as { type?: unknown }).type !== "string"
      ) {
        return;
      }
      const message = parsed as ServerMessage;
      if (!this.authenticated) {
        if (message.type === "ready") {
          this.authenticated = true;
          this.attempts = 0;
          if (this.authTimer !== null) {
            window.clearTimeout(this.authTimer);
            this.authTimer = null;
          }
          this.options.onStatus("connected");
          this.options.onEvent(message);
        } else if (message.type === "error") {
          this.lastAuthError = message.message;
          this.options.onEvent(message);
        }
        return;
      }
      this.options.onEvent(message);
    };
    socket.onerror = () => {
      // The close event drives reconnect/fatal handling.
    };
    socket.onclose = (event) => {
      if (this.socket !== socket) return;
      this.socket = null;
      if (this.authTimer !== null) {
        window.clearTimeout(this.authTimer);
        this.authTimer = null;
      }
      const wasAuthenticated = this.authenticated;
      this.authenticated = false;
      if (this.stopped) return;
      if (
        event.code === CLOSE_CODES.unauthorized ||
        event.code === CLOSE_CODES.versionMismatch ||
        event.code === CLOSE_CODES.authTimeout ||
        event.code === CLOSE_CODES.rateLimited
      ) {
        this.stopped = true;
        this.options.onStatus("disconnected");
        this.options.onFatal(
          this.lastAuthError ??
            (event.reason.length > 0 ? event.reason : "Connection was rejected"),
        );
        return;
      }
      if (wasAuthenticated) {
        this.options.onStatus("reconnecting");
      } else {
        this.options.onStatus("reconnecting");
      }
      this.scheduleReconnect();
    };
  }

  private scheduleReconnect(): void {
    if (this.stopped || this.reconnectTimer !== null) return;
    const delay = Math.min(5_000, 500 * 2 ** Math.min(this.attempts, 3));
    this.attempts += 1;
    this.reconnectTimer = window.setTimeout(() => {
      this.reconnectTimer = null;
      this.open();
    }, delay);
  }

  private sendRaw(message: ClientMessage): void {
    if (this.socket !== null && this.socket.readyState === WebSocket.OPEN) {
      this.socket.send(JSON.stringify(message));
    }
  }

  send(message: ClientMessage): boolean {
    if (
      !this.authenticated ||
      this.socket === null ||
      this.socket.readyState !== WebSocket.OPEN
    ) {
      return false;
    }
    this.socket.send(JSON.stringify(message));
    return true;
  }

  isConnected(): boolean {
    return this.authenticated;
  }

  close(): void {
    this.stopped = true;
    this.clearTimers();
    const socket = this.socket;
    this.socket = null;
    this.authenticated = false;
    if (socket !== null) socket.close(1000, "client closed");
    this.options.onStatus("disconnected");
  }
}
