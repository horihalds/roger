import { execFile as execFileCallback, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { generateKeyPairSync, sign, type KeyObject } from "node:crypto";
import { promises as fs } from "node:fs";
import https from "node:https";
import { createServer as createNetServer, type Server, type Socket } from "node:net";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";
import { Client } from "pg";
import { WebSocket } from "ws";

import {
  API_VERSION,
  VOICE_PROTOCOL_VERSION,
  type ServerMessage,
} from "../../../packages/protocol/src/index.ts";
import {
  loginSigningPayload,
  registerSigningPayload,
} from "../src/auth.ts";
import { parseControlToken } from "../src/control-client.ts";
import { loadConfig, type ServerConfig } from "../src/config.ts";
import { ControlCipher, buildHello, parseHello, deriveConnectionPrefix } from "../src/control-client.ts";

const execFile = promisify(execFileCallback);

export const TEST_CONTROL_TOKEN = "11".repeat(64);

export function generateIdentity(): {
  publicKeyHex: string;
  privateKey: KeyObject;
  signLogin(challengeHex: string): string;
  signRegister(challengeHex: string): string;
} {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const der = publicKey.export({ format: "der", type: "spki" }) as Buffer;
  const raw = der.subarray(der.length - 32);
  const signPayload = (payload: Buffer): string =>
    sign(null, payload, privateKey).toString("hex");
  return {
    publicKeyHex: raw.toString("hex"),
    privateKey,
    signLogin(challengeHex: string): string {
      return signPayload(loginSigningPayload(Buffer.from(challengeHex, "hex")));
    },
    signRegister(challengeHex: string): string {
      return signPayload(registerSigningPayload(Buffer.from(challengeHex, "hex")));
    },
  };
}

export type PostgresCluster = {
  adminUrl: string;
  createDatabase(): Promise<{ url: string; name: string }>;
  dropDatabase(name: string): Promise<void>;
  stop(): Promise<void>;
};

export async function findPostgresBinDir(): Promise<string> {
  const envBin = process.env.PG_BIN_DIR;
  if (envBin !== undefined) return envBin;
  const candidates: string[] = [];
  const pathDirs = (process.env.PATH ?? "").split(path.delimiter);
  for (const dir of pathDirs) {
    if (dir.length === 0) continue;
    try {
      await fs.access(path.join(dir, "initdb"));
      await fs.access(path.join(dir, "pg_ctl"));
      return dir;
    } catch {
      // keep looking
    }
  }
  const base = "/usr/lib/postgresql";
  try {
    const versions = await fs.readdir(base);
    versions.sort((a, b) => Number(b) - Number(a));
    for (const version of versions) {
      candidates.push(path.join(base, version, "bin"));
    }
  } catch {
    // not present
  }
  for (const dir of candidates) {
    try {
      await fs.access(path.join(dir, "initdb"));
      await fs.access(path.join(dir, "pg_ctl"));
      return dir;
    } catch {
      // continue
    }
  }
  throw new Error(
    "PostgreSQL server binaries (initdb/pg_ctl) not found; install postgresql or set PG_BIN_DIR",
  );
}

export async function getFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createNetServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (address === null || typeof address === "string") {
        server.close();
        reject(new Error("failed to allocate port"));
        return;
      }
      const { port } = address;
      server.close((error) => (error ? reject(error) : resolve(port)));
    });
  });
}

export async function startTempPostgres(): Promise<PostgresCluster> {
  const binDir = await findPostgresBinDir();
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "roger-pg-"));
  const dataDir = path.join(dir, "data");
  const logPath = path.join(dir, "postgres.log");
  const port = await getFreePort();
  await execFile(path.join(binDir, "initdb"), [
    "-D",
    dataDir,
    "-A",
    "trust",
    "-U",
    "roger",
    "--no-locale",
    "--encoding=UTF8",
  ]);
  await execFile(path.join(binDir, "pg_ctl"), [
    "-D",
    dataDir,
    "-l",
    logPath,
    "-o",
    `-F -p ${port} -h 127.0.0.1 -k ${dir}`,
    "-w",
    "start",
  ]);
  const adminUrl = `postgresql://roger@127.0.0.1:${port}/postgres`;
  return {
    adminUrl,
    async createDatabase(): Promise<{ url: string; name: string }> {
      const name = `roger_${randomBytes(8).toString("hex")}`;
      const client = new Client({ connectionString: adminUrl });
      await client.connect();
      try {
        await client.query(`CREATE DATABASE ${name}`);
      } finally {
        await client.end();
      }
      return { url: `postgresql://roger@127.0.0.1:${port}/${name}`, name };
    },
    async dropDatabase(name: string): Promise<void> {
      if (!/^roger_[0-9a-f]{16}$/.test(name)) throw new Error("bad test db name");
      const client = new Client({ connectionString: adminUrl });
      await client.connect();
      try {
        await client.query(`DROP DATABASE ${name} WITH (FORCE)`);
      } finally {
        await client.end();
      }
    },
    async stop(): Promise<void> {
      await execFile(path.join(binDir, "pg_ctl"), [
        "-D",
        dataDir,
        "-m",
        "fast",
        "-w",
        "stop",
      ]).catch(() => undefined);
      await fs.rm(dir, { recursive: true, force: true });
    },
  };
}

export type TestTls = {
  certPath: string;
  keyPath: string;
  dir: string;
  cleanup(): Promise<void>;
};

export async function createTestTls(): Promise<TestTls> {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "roger-tls-"));
  const keyPath = path.join(dir, "server.key");
  const certPath = path.join(dir, "server.crt");
  await execFile("openssl", [
    "req",
    "-x509",
    "-newkey",
    "rsa:2048",
    "-sha256",
    "-nodes",
    "-days",
    "1",
    "-subj",
    "/CN=localhost",
    "-addext",
    "subjectAltName=IP:127.0.0.1,DNS:localhost",
    "-keyout",
    keyPath,
    "-out",
    certPath,
  ]);
  return {
    certPath,
    keyPath,
    dir,
    async cleanup(): Promise<void> {
      await fs.rm(dir, { recursive: true, force: true });
    },
  };
}

export function buildTestConfig(
  databaseUrl: string,
  tls: TestTls,
  envOverrides: Record<string, string | undefined> = {},
): ServerConfig {
  const baseEnv: Record<string, string | undefined> = {
    DATABASE_URL: databaseUrl,
    DATA_DIR: path.join(tls.dir, "data"),
    TLS_CERT_PATH: tls.certPath,
    TLS_KEY_PATH: tls.keyPath,
    VOICE_CONTROL_TOKEN: TEST_CONTROL_TOKEN,
    TRUSTED_PROXIES: "127.0.0.1,::1",
    VOICE_PUBLIC_HOST: "127.0.0.1",
    VOICE_WSS_GRACE_MS: "200",
    ...envOverrides,
  };
  const config = loadConfig(baseEnv);
  config.httpsPort = 0;
  return config;
}

export type JsonResponse = {
  status: number;
  headers: Record<string, string | string[] | undefined>;
  body: unknown;
  text: string;
};

export function httpsRequest(
  port: number,
  method: string,
  requestPath: string,
  options: {
    token?: string;
    body?: unknown;
    rawBody?: string;
    headers?: Record<string, string>;
  } = {},
): Promise<JsonResponse> {
  return new Promise((resolve, reject) => {
    const headerList: Record<string, string> = { ...options.headers };
    let payload: Buffer | undefined;
    if (options.rawBody !== undefined) {
      payload = Buffer.from(options.rawBody, "utf8");
      if (headerList["content-type"] === undefined) {
        headerList["content-type"] = "application/json";
      }
    } else if (options.body !== undefined) {
      payload = Buffer.from(JSON.stringify(options.body), "utf8");
      headerList["content-type"] = "application/json";
    }
    if (options.token !== undefined) {
      headerList.authorization = `Bearer ${options.token}`;
    }
    if (payload !== undefined) {
      headerList["content-length"] = String(payload.length);
    }
    const req = https.request(
      {
        host: "127.0.0.1",
        port,
        method,
        path: requestPath,
        rejectUnauthorized: false,
        headers: headerList,
      },
      (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (chunk: Buffer) => chunks.push(chunk));
        res.on("end", () => {
          const text = Buffer.concat(chunks).toString("utf8");
          let body: unknown = undefined;
          if (text.length > 0) {
            try {
              body = JSON.parse(text);
            } catch {
              body = undefined;
            }
          }
          resolve({
            status: res.statusCode ?? 0,
            headers: res.headers,
            body,
            text,
          });
        });
      },
    );
    req.on("error", reject);
    if (payload !== undefined) req.write(payload);
    req.end();
  });
}

export async function waitFor(
  predicate: () => boolean,
  timeoutMs = 5_000,
  label = "condition",
): Promise<void> {
  const start = Date.now();
  while (!predicate()) {
    if (Date.now() - start > timeoutMs) {
      throw new Error(`timed out waiting for ${label}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

export async function seedAdmin(
  databaseUrl: string,
  name = "admin",
): Promise<{
  identity: ReturnType<typeof generateIdentity>;
  userId: string;
}> {
  const { createPool, runMigrations } = await import("../src/db.ts");
  const { createAdminUser } = await import("../src/store.ts");
  const identity = generateIdentity();
  const pool = createPool(databaseUrl);
  try {
    await runMigrations(pool);
    const user = await createAdminUser(pool, name, Buffer.from(identity.publicKeyHex, "hex"));
    return { identity, userId: user.id };
  } finally {
    await pool.end();
  }
}

export async function registerThroughApi(
  port: number,
  name: string,
  identity: ReturnType<typeof generateIdentity>,
  invite: string,
  options: {
    serverPassword?: string;
    headers?: Record<string, string>;
  } = {},
): Promise<JsonResponse> {
  const challengeResponse = await httpsRequest(port, "POST", "/api/v1/auth/register/challenge", {
    body: { publicKey: identity.publicKeyHex, name },
    ...(options.headers !== undefined ? { headers: options.headers } : {}),
  });
  if (challengeResponse.status !== 200) return challengeResponse;
  const challengeBody = challengeResponse.body as { challengeId: string; challenge: string };
  return httpsRequest(port, "POST", "/api/v1/auth/register", {
    body: {
      challengeId: challengeBody.challengeId,
      invite,
      signature: identity.signRegister(challengeBody.challenge),
      ...(options.serverPassword !== undefined
        ? { serverPassword: options.serverPassword }
        : {}),
    },
    ...(options.headers !== undefined ? { headers: options.headers } : {}),
  });
}

export async function loginThroughApi(
  port: number,
  identity: ReturnType<typeof generateIdentity>,
  options: {
    serverPassword?: string;
    headers?: Record<string, string>;
  } = {},
): Promise<JsonResponse> {
  const challengeResponse = await httpsRequest(port, "POST", "/api/v1/auth/login/challenge", {
    body: { publicKey: identity.publicKeyHex },
    ...(options.headers !== undefined ? { headers: options.headers } : {}),
  });
  if (challengeResponse.status !== 200) return challengeResponse;
  const challengeBody = challengeResponse.body as { challengeId: string; challenge: string };
  return httpsRequest(port, "POST", "/api/v1/auth/login", {
    body: {
      challengeId: challengeBody.challengeId,
      signature: identity.signLogin(challengeBody.challenge),
      ...(options.serverPassword !== undefined
        ? { serverPassword: options.serverPassword }
        : {}),
    },
    ...(options.headers !== undefined ? { headers: options.headers } : {}),
  });
}

export class WsTestClient {
  readonly ws: WebSocket;
  readonly messages: ServerMessage[] = [];
  private waiters: Array<{
    predicate: (message: ServerMessage) => boolean;
    resolve: (message: ServerMessage) => void;
    reject: (error: Error) => void;
    timer: NodeJS.Timeout;
  }> = [];
  closed = false;

  private constructor(ws: WebSocket) {
    this.ws = ws;
    ws.on("message", (data) => {
      const text = Buffer.isBuffer(data) ? data.toString("utf8") : String(data);
      const message = JSON.parse(text) as ServerMessage;
      this.messages.push(message);
      const index = this.waiters.findIndex((waiter) => waiter.predicate(message));
      if (index !== -1) {
        const waiter = this.waiters.splice(index, 1)[0];
        if (waiter !== undefined) {
          clearTimeout(waiter.timer);
          waiter.resolve(message);
        }
      }
    });
    ws.on("close", () => {
      this.closed = true;
    });
  }

  static async connect(port: number, query = ""): Promise<WsTestClient> {
    const ws = new WebSocket(`wss://127.0.0.1:${port}/ws${query}`, {
      rejectUnauthorized: false,
    });
    await new Promise<void>((resolve, reject) => {
      ws.once("open", () => resolve());
      ws.once("error", (error) => reject(error));
    });
    return new WsTestClient(ws);
  }

  send(message: unknown): void {
    this.ws.send(JSON.stringify(message));
  }

  waitFor(
    predicate: (message: ServerMessage) => boolean,
    timeoutMs = 5_000,
  ): Promise<ServerMessage> {
    const existing = this.messages.find(predicate);
    if (existing !== undefined) return Promise.resolve(existing);
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        const index = this.waiters.findIndex((waiter) => waiter.timer === timer);
        if (index !== -1) this.waiters.splice(index, 1);
        reject(new Error("timed out waiting for websocket message"));
      }, timeoutMs);
      this.waiters.push({ predicate, resolve, reject, timer });
    });
  }

  waitForType<T extends ServerMessage["type"]>(
    type: T,
    timeoutMs = 5_000,
  ): Promise<Extract<ServerMessage, { type: T }>> {
    return this.waitFor((message) => message.type === type, timeoutMs) as Promise<
      Extract<ServerMessage, { type: T }>
    >;
  }

  waitForEvent<T extends ServerMessage["type"]>(
    type: T,
    predicate?: (message: Extract<ServerMessage, { type: T }>) => boolean,
    timeoutMs = 5_000,
  ): Promise<Extract<ServerMessage, { type: T }>> {
    return this.waitFor(
      (message) =>
        message.type === type &&
        (predicate === undefined ||
          predicate(message as Extract<ServerMessage, { type: T }>)),
      timeoutMs,
    ) as Promise<Extract<ServerMessage, { type: T }>>;
  }

  async authenticate(token: string): Promise<Extract<ServerMessage, { type: "ready" }>> {
    this.send({
      type: "auth",
      apiVersion: API_VERSION,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
      token,
    });
    return this.waitForType("ready");
  }

  close(): void {
    this.ws.close();
  }
}

type MockControlConnection = {
  socket: Socket;
  cipher: ControlCipher | null;
  buffer: Buffer;
  isActive: boolean;
  helloDone: boolean;
  clientHandshake: Buffer | null;
};

export type MockControlServer = {
  port: number;
  sessions: Map<string, { streamId: bigint; userId: bigint }>;
  registers: Array<{
    sessionId: string;
    streamId: bigint;
    userId: bigint;
    c2sKey: string;
    s2cKey: string;
    accepted: boolean;
    reason: number;
  }>;
  revokes: Array<{ sessionId: string; removed: boolean }>;
  generation: number;
  activeConnections(): number;
  waitForActive(timeoutMs?: number): Promise<void>;
  dropActive(): void;
  close(): Promise<void>;
};

export async function startMockControlServer(
  token = TEST_CONTROL_TOKEN,
  options: { rejectNextRegister?: number } = {},
): Promise<MockControlServer> {
  const keys = parseControlToken(token);
  const sockets = new Set<MockControlConnection>();
  const sessions = new Map<string, { streamId: bigint; userId: bigint }>();
  const registers: MockControlServer["registers"] = [];
  const revokes: MockControlServer["revokes"] = [];
  let generation = 0;
  let active: MockControlConnection | null = null;
  let rejectNext = options.rejectNextRegister ?? 0;
  let closed = false;

  const server: Server = createNetServer((socket) => {
    const conn: MockControlConnection = {
      socket,
      cipher: null,
      buffer: Buffer.alloc(0),
      isActive: false,
      helloDone: false,
      clientHandshake: null,
    };
    sockets.add(conn);
    socket.on("error", () => closeConn(conn));
    socket.on("close", () => {
      sockets.delete(conn);
      if (active === conn) active = null;
    });
    socket.on("data", (chunk: Buffer) => {
      conn.buffer = Buffer.concat([conn.buffer, chunk]);
      if (!conn.helloDone) {
        if (conn.buffer.length < 24) return;
        const clientHello = conn.buffer.subarray(0, 24);
        conn.buffer = conn.buffer.subarray(24);
        try {
          const clientRandom = parseHello(clientHello);
          const serverHello = buildHello();
          const prefix = deriveConnectionPrefix(clientRandom, serverHello.random);
          conn.cipher = new ControlCipher("server", prefix, keys);
          conn.helloDone = true;
          socket.write(serverHello.hello);
        } catch {
          closeConn(conn);
          return;
        }
      }
      while (conn.buffer.length >= 2) {
        const bodyLength = conn.buffer.readUInt16BE(0);
        if (bodyLength < 26 || bodyLength > 1050) {
          closeConn(conn);
          return;
        }
        const total = 2 + bodyLength;
        if (conn.buffer.length < total) return;
        const frame = conn.buffer.subarray(0, total);
        conn.buffer = conn.buffer.subarray(total);
        if (conn.cipher === null) {
          closeConn(conn);
          return;
        }
        let message;
        try {
          message = conn.cipher.decodeFrame(frame);
        } catch {
          closeConn(conn);
          return;
        }
        if (!conn.isActive) {
          generation += 1;
          sessions.clear();
          const previous = active;
          active = conn;
          conn.isActive = true;
          if (previous !== null && previous !== conn) closeConn(previous);
        }
        let response = null;
        if (message.type === "ping") {
          response = { type: "pong" as const, nonce: message.nonce };
        } else if (message.type === "register") {
          let accepted = true;
          let reason = 0;
          if (message.sessionId.length !== 16 || message.c2sKey.length !== 32 || message.s2cKey.length !== 32) {
            accepted = false;
            reason = 2;
          } else if (sessions.has(message.sessionId.toString("hex"))) {
            accepted = false;
            reason = 1;
          } else if (
            message.streamId === 0n ||
            message.c2sKey.every((byte) => byte === 0) ||
            message.s2cKey.every((byte) => byte === 0) ||
            message.sessionId.every((byte) => byte === 0)
          ) {
            accepted = false;
            reason = 2;
          } else if ([...sessions.values()].some((session) => session.streamId === message.streamId)) {
            accepted = false;
            reason = 3;
          } else if (rejectNext > 0) {
            rejectNext -= 1;
            accepted = false;
            reason = 4;
          }
          registers.push({
            sessionId: message.sessionId.toString("hex"),
            streamId: message.streamId,
            userId: message.userId,
            c2sKey: message.c2sKey.toString("hex"),
            s2cKey: message.s2cKey.toString("hex"),
            accepted,
            reason,
          });
          if (accepted) {
            sessions.set(message.sessionId.toString("hex"), {
              streamId: message.streamId,
              userId: message.userId,
            });
          }
          response = {
            type: "register_result" as const,
            requestId: message.requestId,
            accepted,
            reason,
          };
        } else if (message.type === "revoke") {
          const sessionId = message.sessionId.toString("hex");
          const removed = sessions.delete(sessionId);
          revokes.push({ sessionId, removed });
          response = {
            type: "revoke_result" as const,
            requestId: message.requestId,
            removed,
          };
        }
        if (response !== null && conn.cipher !== null) {
          try {
            socket.write(conn.cipher.encodeFrame(response));
          } catch {
            closeConn(conn);
          }
        }
      }
    });
  });

  function closeConn(conn: MockControlConnection): void {
    sockets.delete(conn);
    if (active === conn) active = null;
    conn.socket.removeAllListeners();
    conn.socket.destroy();
  }

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => resolve());
  });
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("mock control server did not bind");
  }
  const port = address.port;
  return {
    port,
    sessions,
    registers,
    revokes,
    get generation() {
      return generation;
    },
    activeConnections(): number {
      return active === null ? 0 : 1;
    },
    async waitForActive(timeoutMs = 5_000): Promise<void> {
      await waitFor(() => active !== null, timeoutMs, "mock control active");
    },
    dropActive(): void {
      if (active !== null) closeConn(active);
    },
    async close(): Promise<void> {
      if (closed) return;
      closed = true;
      for (const conn of [...sockets]) closeConn(conn);
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}

export function runAdminCli(
  databaseUrl: string,
  args: string[],
): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, ["apps/server/src/admin-cli.ts", ...args], {
      cwd: path.resolve(import.meta.dirname, "../../.."),
      env: { ...process.env, DATABASE_URL: databaseUrl },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (chunk: Buffer) => {
      stdout += chunk.toString("utf8");
    });
    child.stderr.on("data", (chunk: Buffer) => {
      stderr += chunk.toString("utf8");
    });
    child.on("error", reject);
    child.on("close", (code) => resolve({ code: code ?? 1, stdout, stderr }));
  });
}
