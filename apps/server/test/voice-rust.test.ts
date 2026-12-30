import assert from "node:assert/strict";
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, promises as fs } from "node:fs";
import path from "node:path";
import test from "node:test";

import {
  API_VERSION,
  VOICE_PROTOCOL_VERSION,
  type AuthResponse,
} from "../../../packages/protocol/src/index.ts";
import { startBackend } from "../src/server.ts";
import {
  TEST_CONTROL_TOKEN,
  WsTestClient,
  buildTestConfig,
  createTestTls,
  getFreePort,
  httpsRequest,
  loginThroughApi,
  seedAdmin,
  startTempPostgres,
  waitFor,
} from "./helpers.ts";

function findVoiceServerBinary(): string | null {
  const candidates = [
    process.env.VOICE_SERVER_BIN,
    path.resolve("target/debug/voice-server"),
    path.resolve("target/release/voice-server"),
  ];
  for (const candidate of candidates) {
    if (candidate !== undefined && existsSync(candidate)) return candidate;
  }
  return null;
}

const binary = findVoiceServerBinary();

test(
  "Node backend interoperates with the Rust voice-server control channel",
  { skip: binary === null ? "voice-server binary not built" : false },
  async () => {
    assert.ok(binary);
    const cluster = await startTempPostgres();
    const tls = await createTestTls();
    const db = await cluster.createDatabase();
    const udpPort = await getFreePort();
    const controlPort = await getFreePort();
    let voiceProcess: ChildProcess | null = null;
    let backend: Awaited<ReturnType<typeof startBackend>> | null = null;
    const clients: WsTestClient[] = [];
    try {
      voiceProcess = spawn(binary, [], {
        env: {
          ...process.env,
          VOICE_PORT: String(udpPort),
          VOICE_CONTROL_PORT: String(controlPort),
          VOICE_CONTROL_TOKEN: TEST_CONTROL_TOKEN,
          VOICE_CONTROL_TIMEOUT_MS: "4000",
        },
        stdio: ["ignore", "pipe", "pipe"],
      });
      let voiceStderr = "";
      voiceProcess.stderr?.on("data", (chunk: Buffer) => {
        voiceStderr += chunk.toString("utf8");
      });
      await waitFor(
        () => voiceStderr.includes("listening on udp"),
        5_000,
        "rust voice-server listening",
      );
      const config = buildTestConfig(db.url, tls, {
        VOICE_CONTROL_HOST: "127.0.0.1",
        VOICE_CONTROL_PORT: String(controlPort),
        VOICE_PUBLIC_HOST: "127.0.0.1",
        VOICE_PORT: String(udpPort),
        VOICE_WSS_GRACE_MS: "200",
      });
      const admin = await seedAdmin(db.url);
      backend = await startBackend(config, {
        tls: {
          key: await fs.readFile(tls.keyPath),
          cert: await fs.readFile(tls.certPath),
        },
        controlOverrides: { reconnectDelayMs: 40 },
        onWarning: () => undefined,
      });
      await waitFor(
        () => backend?.voice.isControlReady() === true,
        5_000,
        "backend control ready",
      );
      const login = await loginThroughApi(backend.httpsPort, admin.identity);
      assert.equal(login.status, 200, login.text);
      const auth = login.body as AuthResponse;
      const client = await WsTestClient.connect(backend.httpsPort);
      clients.push(client);
      await client.authenticate(auth.token);

      client.send({ type: "join_voice", requestId: "rust-join" });
      const joined = await client.waitForEvent(
        "voice_joined",
        (message) => message.requestId === "rust-join",
      );
      assert.equal(joined.voice.port, udpPort);
      assert.match(joined.voice.sessionId, /^[0-9a-f]{32}$/);
      client.send({ type: "leave_voice", requestId: "rust-leave" });
      await client.waitForEvent(
        "voice_left",
        (message) => message.requestId === "rust-leave",
      );

      client.send({ type: "join_voice", requestId: "rust-join-2" });
      const joinedAgain = await client.waitForEvent(
        "voice_joined",
        (message) => message.requestId === "rust-join-2",
      );
      assert.notEqual(joinedAgain.voice.sessionId, joined.voice.sessionId);
      client.send({ type: "leave_voice", requestId: "rust-leave-2" });
      await client.waitForEvent(
        "voice_left",
        (message) => message.requestId === "rust-leave-2",
      );

      const health = await httpsRequest(backend.httpsPort, "GET", "/healthz");
      assert.equal(health.status, 200);
      assert.deepEqual(health.body, {
        ok: true,
        apiVersion: API_VERSION,
        voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
      });
    } finally {
      for (const client of clients) client.close();
      if (backend !== null) await backend.close();
      if (voiceProcess !== null) {
        voiceProcess.kill("SIGTERM");
        await new Promise<void>((resolve) => {
          voiceProcess?.once("exit", () => resolve());
          setTimeout(() => {
            voiceProcess?.kill("SIGKILL");
            resolve();
          }, 1_000).unref();
        });
      }
      await tls.cleanup();
      await cluster.stop();
    }
  },
);

