import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { promises as fs } from "node:fs";
import { after, before, test } from "node:test";
import { Client } from "pg";

import {
  API_VERSION,
  VOICE_PROTOCOL_VERSION,
  type AuthResponse,
  type Message,
  type ServerMessage,
} from "../../../packages/protocol/src/index.ts";
import type { ServerConfig } from "../src/config.ts";
import { startBackend, type RunningBackend } from "../src/server.ts";
import type { TlsMaterial } from "../src/tls.ts";
import {
  TEST_CONTROL_TOKEN,
  WsTestClient,
  buildTestConfig,
  createTestTls,
  generateIdentity,
  httpsRequest,
  loginThroughApi,
  registerThroughApi,
  runAdminCli,
  seedAdmin,
  startMockControlServer,
  startTempPostgres,
  waitFor,
  type MockControlServer,
  type PostgresCluster,
  type TestTls,
} from "./helpers.ts";

let cluster: PostgresCluster;
let testTls: TestTls;
let tlsMaterial: TlsMaterial;

before(async () => {
  cluster = await startTempPostgres();
  testTls = await createTestTls();
  tlsMaterial = {
    key: await fs.readFile(testTls.keyPath),
    cert: await fs.readFile(testTls.certPath),
  };
});

after(async () => {
  await testTls.cleanup();
  await cluster.stop();
});

type AppEnv = {
  port: number;
  backend: RunningBackend;
  mock: MockControlServer;
  dbUrl: string;
  admin: { identity: ReturnType<typeof generateIdentity>; userId: string } | null;
  config: ServerConfig;
  track(client: WsTestClient): WsTestClient;
};

type AppOptions = {
  noSeed?: boolean;
  env?: Record<string, string | undefined>;
  rejectNextRegister?: number;
  graceMs?: string;
  controlOverrides?: { reconnectDelayMs?: number; requestTimeoutMs?: number };
};

async function withApp(options: AppOptions, fn: (env: AppEnv) => Promise<void>): Promise<void> {
  const db = await cluster.createDatabase();
  const mock = await startMockControlServer(TEST_CONTROL_TOKEN, {
    ...(options.rejectNextRegister !== undefined
      ? { rejectNextRegister: options.rejectNextRegister }
      : {}),
  });
  let backend: RunningBackend | null = null;
  const clients: WsTestClient[] = [];
  try {
    const config = buildTestConfig(db.url, testTls, {
      VOICE_CONTROL_HOST: "127.0.0.1",
      VOICE_CONTROL_PORT: String(mock.port),
      VOICE_WSS_GRACE_MS: options.graceMs ?? "200",
      ...(options.env ?? {}),
    });
    const admin = options.noSeed ? null : await seedAdmin(db.url);
    backend = await startBackend(config, {
      tls: tlsMaterial,
      controlOverrides: {
        reconnectDelayMs: 40,
        ...(options.controlOverrides ?? {}),
      },
      onWarning: () => undefined,
    });
    await mock.waitForActive();
    await fn({
      port: backend.httpsPort,
      backend,
      mock,
      dbUrl: db.url,
      admin,
      config,
      track(client: WsTestClient): WsTestClient {
        clients.push(client);
        return client;
      },
    });
  } finally {
    for (const client of clients) client.close();
    if (backend !== null) await backend.close();
    await mock.close();
    await cluster.dropDatabase(db.name);
  }
}

async function login(port: number, identity: ReturnType<typeof generateIdentity>, serverPassword?: string): Promise<AuthResponse> {
  const response = await loginThroughApi(port, identity, {
    ...(serverPassword !== undefined ? { serverPassword } : {}),
  });
  assert.equal(response.status, 200, response.text);
  return response.body as AuthResponse;
}

async function createInviteToken(port: number, adminToken: string): Promise<string> {
  const response = await httpsRequest(port, "POST", "/api/v1/invites", {
    token: adminToken,
    body: {},
  });
  assert.equal(response.status, 201, response.text);
  return (response.body as { token: string }).token;
}

async function createMember(
  port: number,
  adminToken: string,
  name: string,
  serverPassword?: string,
): Promise<{ auth: AuthResponse; identity: ReturnType<typeof generateIdentity> }> {
  const identity = generateIdentity();
  const invite = await createInviteToken(port, adminToken);
  const response = await registerThroughApi(
    port,
    name,
    identity,
    invite,
    serverPassword !== undefined ? { serverPassword } : {},
  );
  assert.equal(response.status, 201, response.text);
  return { auth: response.body as AuthResponse, identity };
}

test("admin CLI creates first admin; Ed25519 login, challenge replay, and logout work", async () => {
  await withApp({ noSeed: true }, async (env) => {
    const adminIdentity = generateIdentity();
    const created = await runAdminCli(env.dbUrl, [
      "create-admin",
      "--name",
      "admin",
      "--public-key",
      adminIdentity.publicKeyHex,
    ]);
    assert.equal(created.code, 0, created.stderr);
    assert.match(created.stdout, /created admin user/);

    const duplicate = await runAdminCli(env.dbUrl, [
      "create-admin",
      "--name",
      "other",
      "--public-key",
      adminIdentity.publicKeyHex,
    ]);
    assert.equal(duplicate.code, 1);
    assert.match(duplicate.stderr, /already registered/);

    const health = await httpsRequest(env.port, "GET", "/healthz");
    assert.equal(health.status, 200);
    assert.deepEqual(health.body, {
      ok: true,
      apiVersion: API_VERSION,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
    });

    const challengeResponse = await httpsRequest(
      env.port,
      "POST",
      "/api/v1/auth/login/challenge",
      { body: { publicKey: adminIdentity.publicKeyHex } },
    );
    assert.equal(challengeResponse.status, 200);
    const challenge = challengeResponse.body as {
      challengeId: string;
      challenge: string;
    };
    const other = generateIdentity();
    const badSignature = await httpsRequest(env.port, "POST", "/api/v1/auth/login", {
      body: {
        challengeId: challenge.challengeId,
        signature: other.signLogin(challenge.challenge),
      },
    });
    assert.equal(badSignature.status, 401);
    assert.equal((badSignature.body as { error: { code: string } }).error.code, "unauthorized");
    const replayed = await httpsRequest(env.port, "POST", "/api/v1/auth/login", {
      body: {
        challengeId: challenge.challengeId,
        signature: adminIdentity.signLogin(challenge.challenge),
      },
    });
    assert.equal(replayed.status, 401);
    assert.equal(
      (replayed.body as { error: { code: string } }).error.code,
      "invalid_challenge",
    );

    const auth = await login(env.port, adminIdentity);
    assert.equal(auth.user.name, "admin");
    assert.equal(auth.user.role, "admin");
    const me = await httpsRequest(env.port, "GET", "/api/v1/me", {
      token: auth.token,
    });
    assert.equal(me.status, 200);
    assert.equal((me.body as { user: { id: string } }).user.id, auth.user.id);

    const logout = await httpsRequest(env.port, "POST", "/api/v1/auth/logout", {
      token: auth.token,
    });
    assert.equal(logout.status, 200);
    const afterLogout = await httpsRequest(env.port, "GET", "/api/v1/me", {
      token: auth.token,
    });
    assert.equal(afterLogout.status, 401);
  });
});

test("optional server password is enforced for login and registration", async () => {
  await withApp({ env: { SERVER_PASSWORD: "shared-secret" } }, async (env) => {
    assert.ok(env.admin);
    const adminIdentity = env.admin.identity;
    const noPassword = await loginThroughApi(env.port, adminIdentity);
    assert.equal(noPassword.status, 401);
    const wrongPassword = await loginThroughApi(env.port, adminIdentity, {
      serverPassword: "wrong",
    });
    assert.equal(wrongPassword.status, 401);
    const auth = await login(env.port, adminIdentity, "shared-secret");

    const invite = await createInviteToken(env.port, auth.token);
    const registrationIdentity = generateIdentity();
    const registerNoPassword = await registerThroughApi(
      env.port,
      "alice",
      registrationIdentity,
      invite,
    );
    assert.equal(registerNoPassword.status, 401);
    const registerWrong = await registerThroughApi(
      env.port,
      "alice",
      registrationIdentity,
      invite,
      { serverPassword: "wrong" },
    );
    assert.equal(registerWrong.status, 401);
    const registered = await registerThroughApi(
      env.port,
      "alice",
      registrationIdentity,
      invite,
      { serverPassword: "shared-secret" },
    );
    assert.equal(registered.status, 201, registered.text);
    const registeredBody = registered.body as AuthResponse;
    assert.equal(registeredBody.user.role, "member");
  });
});

test("invite registration is one-name-per-identity and stores hashed secrets", async () => {
  await withApp({}, async (env) => {
    assert.ok(env.admin);
    const adminAuth = await login(env.port, env.admin.identity);
    const aliceIdentity = generateIdentity();
    const inviteResponse = await httpsRequest(env.port, "POST", "/api/v1/invites", {
      token: adminAuth.token,
      body: { expiresInSeconds: 3600 },
    });
    assert.equal(inviteResponse.status, 201);
    const invite = inviteResponse.body as { id: string; token: string; expiresAt: string };
    assert.match(invite.token, /^[A-Za-z0-9_-]{43}$/);
    assert.ok(!Number.isNaN(Date.parse(invite.expiresAt)));

    const badChallengeResponse = await httpsRequest(
      env.port,
      "POST",
      "/api/v1/auth/register/challenge",
      { body: { publicKey: aliceIdentity.publicKeyHex, name: "Alice" } },
    );
    assert.equal(badChallengeResponse.status, 200);
    const badChallenge = badChallengeResponse.body as {
      challengeId: string;
      challenge: string;
    };
    const otherSigner = generateIdentity();
    const badSignatureResponse = await httpsRequest(
      env.port,
      "POST",
      "/api/v1/auth/register",
      {
        body: {
          challengeId: badChallenge.challengeId,
          invite: invite.token,
          signature: otherSigner.signRegister(badChallenge.challenge),
        },
      },
    );
    assert.equal(badSignatureResponse.status, 401);
    const consumedChallenge = await httpsRequest(
      env.port,
      "POST",
      "/api/v1/auth/register",
      {
        body: {
          challengeId: badChallenge.challengeId,
          invite: invite.token,
          signature: aliceIdentity.signRegister(badChallenge.challenge),
        },
      },
    );
    assert.equal(consumedChallenge.status, 401);
    assert.equal(
      (consumedChallenge.body as { error: { code: string } }).error.code,
      "invalid_challenge",
    );

    const registered = await registerThroughApi(
      env.port,
      "Alice",
      aliceIdentity,
      invite.token,
    );
    assert.equal(registered.status, 201, registered.text);
    const aliceAuth = registered.body as AuthResponse;
    assert.equal(aliceAuth.user.name, "Alice");
    assert.equal(aliceAuth.user.role, "member");

    const reused = await registerThroughApi(
      env.port,
      "bob",
      generateIdentity(),
      invite.token,
    );
    assert.equal(reused.status, 401);
    assert.equal((reused.body as { error: { code: string } }).error.code, "invalid_invite");

    const invite2 = await createInviteToken(env.port, adminAuth.token);
    const duplicateIdentity = await registerThroughApi(
      env.port,
      "other",
      aliceIdentity,
      invite2,
    );
    assert.equal(duplicateIdentity.status, 409);
    assert.equal(
      (duplicateIdentity.body as { error: { code: string } }).error.code,
      "identity_registered",
    );

    const invite3 = await createInviteToken(env.port, adminAuth.token);
    const duplicateName = await registerThroughApi(
      env.port,
      "alice",
      generateIdentity(),
      invite3,
    );
    assert.equal(duplicateName.status, 409);
    assert.equal(
      (duplicateName.body as { error: { code: string } }).error.code,
      "name_taken",
    );

    const invite4 = await createInviteToken(env.port, adminAuth.token);
    const pgClient = new Client({ connectionString: env.dbUrl });
    await pgClient.connect();
    try {
      const latestInvite = await pgClient.query<{ id: string }>(
        "SELECT max(id)::text AS id FROM invites",
      );
      await pgClient.query(
        "UPDATE invites SET expires_at = now() - interval '1 second' WHERE id = $1",
        [latestInvite.rows[0]?.id],
      );
      const expired = await registerThroughApi(
        env.port,
        "carol",
        generateIdentity(),
        invite4,
      );
      assert.equal(expired.status, 401);
      assert.equal((expired.body as { error: { code: string } }).error.code, "invalid_invite");

      const tokenHashResult = await pgClient.query<{ token_hash: Buffer }>(
        "SELECT token_hash FROM sessions WHERE user_id = $1",
        [aliceAuth.user.id],
      );
      const storedHash = tokenHashResult.rows[0]?.token_hash;
      assert.ok(storedHash);
      const expectedHash = createHash("sha256").update(aliceAuth.token, "utf8").digest();
      assert.deepEqual(storedHash, expectedHash);
      assert.notEqual(storedHash.toString("utf8"), aliceAuth.token);

      const keyResult = await pgClient.query<{ public_key: Buffer; octet_length: number }>(
        "SELECT public_key, octet_length(public_key) AS octet_length FROM users WHERE id = $1",
        [aliceAuth.user.id],
      );
      assert.equal(keyResult.rows[0]?.octet_length, 32);
      assert.deepEqual(
        keyResult.rows[0]?.public_key,
        Buffer.from(aliceIdentity.publicKeyHex, "hex"),
      );

      const memberInvite = await httpsRequest(env.port, "POST", "/api/v1/invites", {
        token: aliceAuth.token,
        body: {},
      });
      assert.equal(memberInvite.status, 403);

      await pgClient.query(
        "UPDATE sessions SET expires_at = now() - interval '1 second' WHERE user_id = $1",
        [aliceAuth.user.id],
      );
      const expiredMe = await httpsRequest(env.port, "GET", "/api/v1/me", {
        token: aliceAuth.token,
      });
      assert.equal(expiredMe.status, 401);
    } finally {
      await pgClient.end();
    }
  });
});

test("CORS allows only exact Tauri and dev origins without wildcard or credentials", async () => {
  await withApp({}, async (env) => {
    const allowed = await httpsRequest(env.port, "GET", "/healthz", {
      headers: { origin: "tauri://localhost" },
    });
    assert.equal(allowed.status, 200);
    assert.equal(allowed.headers["access-control-allow-origin"], "tauri://localhost");
    assert.match(String(allowed.headers.vary), /Origin/);
    assert.equal(allowed.headers["access-control-allow-credentials"], undefined);

    const preflight = await httpsRequest(env.port, "OPTIONS", "/api/v1/channels", {
      headers: {
        origin: "http://tauri.localhost",
        "access-control-request-method": "POST",
        "access-control-request-headers": "authorization, content-type",
      },
    });
    assert.equal(preflight.status, 204);
    assert.equal(
      preflight.headers["access-control-allow-origin"],
      "http://tauri.localhost",
    );
    assert.match(
      String(preflight.headers["access-control-allow-methods"]),
      /POST/,
    );
    assert.match(
      String(preflight.headers["access-control-allow-headers"]),
      /authorization/,
    );

    const dev = await httpsRequest(env.port, "GET", "/healthz", {
      headers: { origin: "http://localhost:5173" },
    });
    assert.equal(dev.headers["access-control-allow-origin"], "http://localhost:5173");

    const denied = await httpsRequest(env.port, "GET", "/healthz", {
      headers: { origin: "https://evil.example" },
    });
    assert.equal(denied.headers["access-control-allow-origin"], undefined);
    const deniedPreflight = await httpsRequest(env.port, "OPTIONS", "/api/v1/channels", {
      headers: {
        origin: "https://evil.example",
        "access-control-request-method": "POST",
      },
    });
    assert.equal(deniedPreflight.status, 204);
    assert.equal(deniedPreflight.headers["access-control-allow-origin"], undefined);
  });
});

test("trusted proxy resolution and rate limits reject spoofed forwarding headers", async () => {
  await withApp({}, async (env) => {
    const identity = generateIdentity();
    const ip = "203.0.113.50";
    for (let i = 0; i < 20; i += 1) {
      const response = await httpsRequest(env.port, "POST", "/api/v1/auth/login/challenge", {
        body: { publicKey: identity.publicKeyHex },
        headers: { "x-forwarded-for": ip },
      });
      assert.equal(response.status, 200);
    }
    const limited = await httpsRequest(env.port, "POST", "/api/v1/auth/login/challenge", {
      body: { publicKey: identity.publicKeyHex },
      headers: { "x-forwarded-for": ip },
    });
    assert.equal(limited.status, 429);
    assert.equal((limited.body as { error: { code: string } }).error.code, "rate_limited");
    assert.ok(limited.headers["retry-after"]);

    const spoofedLeft = await httpsRequest(env.port, "POST", "/api/v1/auth/login/challenge", {
      body: { publicKey: identity.publicKeyHex },
      headers: { "x-forwarded-for": `198.51.100.9, ${ip}, 127.0.0.1` },
    });
    assert.equal(spoofedLeft.status, 429);

    const otherClient = await httpsRequest(env.port, "POST", "/api/v1/auth/login/challenge", {
      body: { publicKey: identity.publicKeyHex },
      headers: { "x-forwarded-for": "198.51.100.9, 203.0.113.51, 127.0.0.1" },
    });
    assert.equal(otherClient.status, 200);

    const registerBody = {
      challengeId: "A".repeat(22),
      invite: "A".repeat(43),
      signature: "0".repeat(128),
    };
    for (let i = 0; i < 30; i += 1) {
      const response = await httpsRequest(env.port, "POST", "/api/v1/auth/register", {
        body: registerBody,
        headers: { "x-forwarded-for": "203.0.113.60" },
      });
      assert.equal(response.status, 401);
    }
    const registerLimited = await httpsRequest(env.port, "POST", "/api/v1/auth/register", {
      body: registerBody,
      headers: { "x-forwarded-for": "203.0.113.60" },
    });
    assert.equal(registerLimited.status, 429);
  });

  await withApp({ env: { TRUSTED_PROXIES: "" } }, async (env) => {
    const identity = generateIdentity();
    for (let i = 0; i < 20; i += 1) {
      const response = await httpsRequest(env.port, "POST", "/api/v1/auth/login/challenge", {
        body: { publicKey: identity.publicKeyHex },
        headers: { "x-forwarded-for": `198.51.100.${i + 1}` },
      });
      assert.equal(response.status, 200);
    }
    const limited = await httpsRequest(env.port, "POST", "/api/v1/auth/login/challenge", {
      body: { publicKey: identity.publicKeyHex },
      headers: { "x-forwarded-for": "203.0.113.200" },
    });
    assert.equal(limited.status, 429);
  });
});

test("channels and messages enforce permissions, idempotency, history pagination, and realtime events", async () => {
  await withApp({}, async (env) => {
    assert.ok(env.admin);
    const adminAuth = await login(env.port, env.admin.identity);
    const member = await createMember(env.port, adminAuth.token, "member1");
    const memberAuth = member.auth;

    const memberCreate = await httpsRequest(env.port, "POST", "/api/v1/channels", {
      token: memberAuth.token,
      body: { name: "nope" },
    });
    assert.equal(memberCreate.status, 403);

    const createResponse = await httpsRequest(env.port, "POST", "/api/v1/channels", {
      token: adminAuth.token,
      body: { name: "general" },
    });
    assert.equal(createResponse.status, 201, createResponse.text);
    const general = (createResponse.body as { channel: { id: string; name: string } }).channel;
    assert.equal(general.name, "general");

    const duplicateChannel = await httpsRequest(env.port, "POST", "/api/v1/channels", {
      token: adminAuth.token,
      body: { name: "GENERAL" },
    });
    assert.equal(duplicateChannel.status, 409);

    const memberWs = env.track(await WsTestClient.connect(env.port));
    const adminWs = env.track(await WsTestClient.connect(env.port));
    const memberReady = await memberWs.authenticate(memberAuth.token);
    const adminReady = await adminWs.authenticate(adminAuth.token);
    assert.equal(memberReady.user.id, memberAuth.user.id);
    assert.equal(memberReady.channels.length, 1);
    assert.deepEqual(memberReady.voice, { streams: [], self: null });
    assert.equal(adminReady.user.role, "admin");

    memberWs.send({
      type: "send_message",
      requestId: "r1",
      channelId: general.id,
      clientId: "cid1",
      content: "hello <script>alert(1)</script>",
    });
    const ack1 = await memberWs.waitForEvent("message_ack", (m) => m.requestId === "r1",
    );
    assert.equal(ack1.type, "message_ack");
    assert.equal(ack1.duplicate, false);
    assert.equal(ack1.message.content, "hello <script>alert(1)</script>");
    assert.equal(ack1.message.author.name, "member1");
    const created1 = await adminWs.waitForEvent("message_created", (m) => m.message.id === ack1.message.id,
    );
    assert.equal(created1.type, "message_created");
    await memberWs.waitForEvent("message_created", (m) => m.message.id === ack1.message.id,
    );

    memberWs.send({
      type: "send_message",
      requestId: "r2",
      channelId: general.id,
      clientId: "cid1",
      content: "different retry content",
    });
    const ack2 = await memberWs.waitForEvent("message_ack", (m) => m.requestId === "r2",
    );
    assert.equal(ack2.type, "message_ack");
    assert.equal(ack2.duplicate, true);
    assert.equal(ack2.message.id, ack1.message.id);
    assert.equal(ack2.message.content, ack1.message.content);

    const httpDuplicate = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      {
        token: memberAuth.token,
        body: { clientId: "cid1", content: "another retry" },
      },
    );
    assert.equal(httpDuplicate.status, 200);
    assert.equal((httpDuplicate.body as { duplicate: boolean }).duplicate, true);
    assert.equal((httpDuplicate.body as { message: Message }).message.id, ack1.message.id);

    const adminMessage = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      {
        token: adminAuth.token,
        body: { clientId: "admin-cid-1", content: "admin message" },
      },
    );
    assert.equal(adminMessage.status, 201);
    const adminMessageId = (adminMessage.body as { message: Message }).message.id;
    await memberWs.waitForEvent("message_created", (m) => m.message.id === adminMessageId,
    );

    const pagingResponse = await httpsRequest(env.port, "POST", "/api/v1/channels", {
      token: adminAuth.token,
      body: { name: "paging" },
    });
    assert.equal(pagingResponse.status, 201);
    const paging = (pagingResponse.body as { channel: { id: string } }).channel;
    const ids: string[] = [];
    for (let i = 1; i <= 5; i += 1) {
      const response = await httpsRequest(
        env.port,
        "POST",
        `/api/v1/channels/${paging.id}/messages`,
        {
          token: memberAuth.token,
          body: { clientId: `p${i}`, content: `message ${i}` },
        },
      );
      assert.equal(response.status, 201);
      ids.push((response.body as { message: Message }).message.id);
    }
    const latest = await httpsRequest(
      env.port,
      "GET",
      `/api/v1/channels/${paging.id}/messages?limit=2`,
      { token: memberAuth.token },
    );
    assert.equal(latest.status, 200);
    assert.deepEqual(
      (latest.body as { messages: Message[] }).messages.map((m) => m.content),
      ["message 4", "message 5"],
    );
    const before = await httpsRequest(
      env.port,
      "GET",
      `/api/v1/channels/${paging.id}/messages?before=${ids[3]}&limit=2`,
      { token: memberAuth.token },
    );
    assert.deepEqual(
      (before.body as { messages: Message[] }).messages.map((m) => m.content),
      ["message 2", "message 3"],
    );
    const after = await httpsRequest(
      env.port,
      "GET",
      `/api/v1/channels/${paging.id}/messages?after=${ids[2]}&limit=10`,
      { token: memberAuth.token },
    );
    assert.deepEqual(
      (after.body as { messages: Message[] }).messages.map((m) => m.content),
      ["message 4", "message 5"],
    );
    const badQuery = await httpsRequest(
      env.port,
      "GET",
      `/api/v1/channels/${paging.id}/messages?before=${ids[1]}&after=${ids[2]}`,
      { token: memberAuth.token },
    );
    assert.equal(badQuery.status, 400);
    const badLimit = await httpsRequest(
      env.port,
      "GET",
      `/api/v1/channels/${paging.id}/messages?limit=0`,
      { token: memberAuth.token },
    );
    assert.equal(badLimit.status, 400);
    const missingChannel = await httpsRequest(
      env.port,
      "GET",
      "/api/v1/channels/999999/messages",
      { token: memberAuth.token },
    );
    assert.equal(missingChannel.status, 404);

    const forbiddenDelete = await httpsRequest(
      env.port,
      "DELETE",
      `/api/v1/messages/${adminMessageId}`,
      { token: memberAuth.token },
    );
    assert.equal(forbiddenDelete.status, 403);
    const ownDelete = await httpsRequest(
      env.port,
      "DELETE",
      `/api/v1/messages/${ack1.message.id}`,
      { token: memberAuth.token },
    );
    assert.equal(ownDelete.status, 200);
    await adminWs.waitForEvent("message_deleted", (m) => m.messageId === ack1.message.id,
    );
    const adminDelete = await httpsRequest(
      env.port,
      "DELETE",
      `/api/v1/messages/${ids[0]}`,
      { token: adminAuth.token },
    );
    assert.equal(adminDelete.status, 200);
    const missingDelete = await httpsRequest(
      env.port,
      "DELETE",
      "/api/v1/messages/999999",
      { token: adminAuth.token },
    );
    assert.equal(missingDelete.status, 404);

    const rename = await httpsRequest(env.port, "PATCH", `/api/v1/channels/${general.id}`, {
      token: adminAuth.token,
      body: { name: "renamed" },
    });
    assert.equal(rename.status, 200);
    await memberWs.waitForEvent("channel_renamed", (m) => m.channel.id === general.id,
    );
    const memberRename = await httpsRequest(env.port, "PATCH", `/api/v1/channels/${general.id}`, {
      token: memberAuth.token,
      body: { name: "hacked" },
    });
    assert.equal(memberRename.status, 403);

    const channelDelete = await httpsRequest(env.port, "DELETE", `/api/v1/channels/${paging.id}`, {
      token: adminAuth.token,
    });
    assert.equal(channelDelete.status, 200);
    await memberWs.waitForEvent("channel_deleted", (m) => m.channelId === paging.id,
    );
    const deletedMessages = await httpsRequest(
      env.port,
      "GET",
      `/api/v1/channels/${paging.id}/messages`,
      { token: memberAuth.token },
    );
    assert.equal(deletedMessages.status, 404);

    const invalidJson = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      { token: memberAuth.token, rawBody: "{not json" },
    );
    assert.equal(invalidJson.status, 400);
    const wrongContentType = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      {
        token: memberAuth.token,
        rawBody: JSON.stringify({ clientId: "x", content: "y" }),
        headers: { "content-type": "text/plain" },
      },
    );
    assert.equal(wrongContentType.status, 400);
    const tooLong = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      {
        token: memberAuth.token,
        body: { clientId: "long", content: "x".repeat(4001) },
      },
    );
    assert.equal(tooLong.status, 400);
    const tooBig = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      {
        token: memberAuth.token,
        rawBody: JSON.stringify({ clientId: "big", content: "x".repeat(70_000) }),
      },
    );
    assert.equal(tooBig.status, 413);
    const emptyContent = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      { token: memberAuth.token, body: { clientId: "empty", content: "   " } },
    );
    assert.equal(emptyContent.status, 400);
    const invalidClient = await httpsRequest(
      env.port,
      "POST",
      `/api/v1/channels/${general.id}/messages`,
      { token: memberAuth.token, body: { clientId: "bad id!", content: "hi" } },
    );
    assert.equal(invalidClient.status, 400);

    const logout = await httpsRequest(env.port, "POST", "/api/v1/auth/logout", {
      token: memberAuth.token,
    });
    assert.equal(logout.status, 200);
    await waitFor(() => memberWs.closed, 2_000, "revoked websocket close");
    const revokedMe = await httpsRequest(env.port, "GET", "/api/v1/me", {
      token: memberAuth.token,
    });
    assert.equal(revokedMe.status, 401);
  });
});

test("WebSocket requires first-message auth and rejects URL tokens and version mismatches", async () => {
  await withApp({}, async (env) => {
    assert.ok(env.admin);
    const adminAuth = await login(env.port, env.admin.identity);

    const urlTokenClient = env.track(
      await WsTestClient.connect(env.port, `?token=${adminAuth.token}`),
    );
    urlTokenClient.send({ type: "ping" });
    const error1 = await urlTokenClient.waitForType("error");
    assert.equal(error1.code, "unauthorized");
    await waitFor(() => urlTokenClient.closed, 2_000, "unauthorized close");

    const versionClient = env.track(await WsTestClient.connect(env.port));
    versionClient.send({
      type: "auth",
      apiVersion: API_VERSION + 1,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
      token: adminAuth.token,
    });
    const versionError = await versionClient.waitForType("error");
    assert.equal(versionError.code, "version_mismatch");
    assert.match(versionError.message, /version mismatch/i);
    await waitFor(() => versionClient.closed, 2_000, "version mismatch close");

    const voiceVersionClient = env.track(await WsTestClient.connect(env.port));
    voiceVersionClient.send({
      type: "auth",
      apiVersion: API_VERSION,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION + 1,
      token: adminAuth.token,
    });
    const voiceError = await voiceVersionClient.waitForType("error");
    assert.equal(voiceError.code, "version_mismatch");
    await waitFor(() => voiceVersionClient.closed, 2_000, "voice version close");

    const badTokenClient = env.track(await WsTestClient.connect(env.port));
    badTokenClient.send({
      type: "auth",
      apiVersion: API_VERSION,
      voiceProtocolVersion: VOICE_PROTOCOL_VERSION,
      token: "A".repeat(43),
    });
    const badTokenError = await badTokenClient.waitForType("error");
    assert.equal(badTokenError.code, "unauthorized");
    await waitFor(() => badTokenClient.closed, 2_000, "bad token close");

    const goodClient = env.track(await WsTestClient.connect(env.port));
    const ready = await goodClient.authenticate(adminAuth.token);
    assert.equal(ready.user.id, adminAuth.user.id);
    goodClient.send({ type: "ping", requestId: "p1" });
    const pong = await goodClient.waitForEvent("pong", (m) => m.requestId === "p1",
    );
    assert.equal(pong.type, "pong");
  });
});

test("voice sessions join, rejoin with fresh material, leave, and map streams", async () => {
  await withApp({ graceMs: "200" }, async (env) => {
    assert.ok(env.admin);
    const adminAuth = await login(env.port, env.admin.identity);
    const member = await createMember(env.port, adminAuth.token, "voiceuser");
    const adminWs = env.track(await WsTestClient.connect(env.port));
    const memberWs = env.track(await WsTestClient.connect(env.port));
    await adminWs.authenticate(adminAuth.token);
    await memberWs.authenticate(member.auth.token);

    memberWs.send({ type: "join_voice", requestId: "j1" });
    const joined1 = await memberWs.waitForEvent("voice_joined", (m) => m.requestId === "j1",
    );
    assert.equal(joined1.voice.host, "127.0.0.1");
    assert.equal(joined1.voice.port, 40000);
    assert.equal(joined1.voice.protocolVersion, VOICE_PROTOCOL_VERSION);
    assert.match(joined1.voice.sessionId, /^[0-9a-f]{32}$/);
    assert.match(joined1.voice.streamId, /^[1-9][0-9]*$/);
    assert.match(joined1.voice.c2sKey, /^[0-9a-f]{64}$/);
    assert.match(joined1.voice.s2cKey, /^[0-9a-f]{64}$/);
    assert.equal(joined1.voice.keepaliveRetryMs, 250);
    assert.equal(joined1.voice.keepaliveIntervalMs, 5000);
    assert.ok(joined1.streams.some((s) => s.streamId === joined1.voice.streamId));

    const added1 = await adminWs.waitForEvent("voice_stream_added", (m) => m.stream.streamId === joined1.voice.streamId,
    );
    assert.equal(added1.stream.userId, member.auth.user.id);
    assert.equal(added1.stream.name, "voiceuser");

    assert.equal(env.mock.registers.length, 1);
    const reg1 = env.mock.registers[0];
    assert.ok(reg1);
    assert.equal(reg1.accepted, true);
    assert.equal(reg1.sessionId, joined1.voice.sessionId);
    assert.equal(reg1.streamId.toString(), joined1.voice.streamId);
    assert.equal(reg1.userId.toString(), member.auth.user.id);
    assert.equal(reg1.c2sKey, joined1.voice.c2sKey);
    assert.equal(reg1.s2cKey, joined1.voice.s2cKey);
    assert.equal(env.mock.sessions.size, 1);

    const lateAdminWs = env.track(await WsTestClient.connect(env.port));
    const lateReady = await lateAdminWs.authenticate(adminAuth.token);
    assert.ok(
      lateReady.voice.streams.some(
        (stream) => stream.streamId === joined1.voice.streamId,
      ),
    );
    assert.equal(lateReady.voice.self, null);

    memberWs.send({ type: "join_voice", requestId: "j2" });
    const joined2 = await memberWs.waitForEvent("voice_joined", (m) => m.requestId === "j2",
    );
    assert.notEqual(joined2.voice.sessionId, joined1.voice.sessionId);
    assert.notEqual(joined2.voice.streamId, joined1.voice.streamId);
    assert.notEqual(joined2.voice.c2sKey, joined1.voice.c2sKey);
    assert.notEqual(joined2.voice.s2cKey, joined1.voice.s2cKey);
    assert.ok(env.mock.revokes.some((r) => r.sessionId === joined1.voice.sessionId && r.removed));
    await adminWs.waitForEvent("voice_stream_removed", (m) => m.streamId === joined1.voice.streamId,
    );
    await adminWs.waitForEvent("voice_stream_added", (m) => m.stream.streamId === joined2.voice.streamId,
    );
    assert.equal(env.mock.registers.length, 2);
    assert.equal(env.mock.sessions.size, 1);

    adminWs.send({ type: "join_voice", requestId: "j3" });
    const adminJoin = await adminWs.waitForEvent("voice_joined", (m) => m.requestId === "j3",
    );
    await memberWs.waitForEvent("voice_stream_added", (m) => m.stream.streamId === adminJoin.voice.streamId,
    );
    assert.notEqual(adminJoin.voice.streamId, joined2.voice.streamId);
    assert.equal(env.mock.sessions.size, 2);
    assert.equal(env.mock.registers.length, 3);

    memberWs.send({ type: "leave_voice", requestId: "l1" });
    await memberWs.waitForEvent("voice_left", (m) => m.requestId === "l1");
    await adminWs.waitForEvent("voice_stream_removed", (m) => m.streamId === joined2.voice.streamId,
    );
    assert.ok(env.mock.revokes.some((r) => r.sessionId === joined2.voice.sessionId && r.removed));
    assert.equal(env.mock.sessions.size, 1);

    const revokesBefore = env.mock.revokes.length;
    memberWs.send({ type: "leave_voice", requestId: "l2" });
    await memberWs.waitForEvent("voice_left", (m) => m.requestId === "l2");
    assert.equal(env.mock.revokes.length, revokesBefore);
  });
});

test("WSS drop keeps voice for grace, resumes on reconnect, and revokes after expiry", async () => {
  await withApp({ graceMs: "300" }, async (env) => {
    assert.ok(env.admin);
    const adminAuth = await login(env.port, env.admin.identity);
    const member = await createMember(env.port, adminAuth.token, "graceuser");
    const adminWs = env.track(await WsTestClient.connect(env.port));
    await adminWs.authenticate(adminAuth.token);
    let memberWs = env.track(await WsTestClient.connect(env.port));
    await memberWs.authenticate(member.auth.token);
    memberWs.send({ type: "join_voice", requestId: "join" });
    const joined = await memberWs.waitForEvent("voice_joined", (m) => m.requestId === "join",
    );

    memberWs.close();
    await waitFor(() => memberWs.closed, 1_000, "member ws close");
    await new Promise((resolve) => setTimeout(resolve, 80));
    assert.ok(env.mock.sessions.has(joined.voice.sessionId));

    memberWs = env.track(await WsTestClient.connect(env.port));
    const resumed = await memberWs.authenticate(member.auth.token);
    assert.ok(resumed.voice.self);
    assert.equal(resumed.voice.self.sessionId, joined.voice.sessionId);
    assert.equal(resumed.voice.self.streamId, joined.voice.streamId);
    assert.equal(resumed.voice.self.c2sKey, joined.voice.c2sKey);
    assert.equal(resumed.voice.self.s2cKey, joined.voice.s2cKey);
    assert.ok(
      resumed.voice.streams.some((s) => s.streamId === joined.voice.streamId),
    );

    await new Promise((resolve) => setTimeout(resolve, 400));
    assert.ok(env.mock.sessions.has(joined.voice.sessionId));
    assert.equal(
      env.mock.revokes.filter((r) => r.sessionId === joined.voice.sessionId).length,
      0,
    );

    memberWs.close();
    await waitFor(
      () => env.mock.revokes.some((r) => r.sessionId === joined.voice.sessionId),
      2_000,
      "grace expiry revoke",
    );
    assert.ok(!env.mock.sessions.has(joined.voice.sessionId));
    await adminWs.waitForEvent("voice_stream_removed", (m) => m.streamId === joined.voice.streamId,
    );
  });
});

test("control rejection fails closed, control reconnect clears sessions, and unavailable control rejects joins", async () => {
  await withApp({ rejectNextRegister: 1 }, async (env) => {
    assert.ok(env.admin);
    const adminAuth = await login(env.port, env.admin.identity);
    const member = await createMember(env.port, adminAuth.token, "controluser");
    const memberWs = env.track(await WsTestClient.connect(env.port));
    const adminWs = env.track(await WsTestClient.connect(env.port));
    await memberWs.authenticate(member.auth.token);
    await adminWs.authenticate(adminAuth.token);

    memberWs.send({ type: "join_voice", requestId: "reject1" });
    const rejectError = await memberWs.waitForEvent("error", (m) => m.requestId === "reject1",
    );
    assert.equal(rejectError.code, "voice_join_failed");
    assert.equal(env.mock.registers.length, 1);
    assert.equal(env.mock.registers[0]?.accepted, false);
    assert.equal(env.mock.sessions.size, 0);

    memberWs.send({ type: "join_voice", requestId: "accept1" });
    const joined = await memberWs.waitForEvent("voice_joined", (m) => m.requestId === "accept1",
    );
    assert.equal(env.mock.registers.length, 2);
    assert.equal(env.mock.registers[1]?.accepted, true);
    assert.notEqual(env.mock.registers[0]?.sessionId, env.mock.registers[1]?.sessionId);
    assert.equal(env.mock.sessions.size, 1);

    const generationBefore = env.mock.generation;
    env.mock.dropActive();
    await adminWs.waitForEvent("voice_reset");
    await waitFor(
      () => env.mock.generation > generationBefore && env.mock.activeConnections() === 1,
      3_000,
      "control reconnect",
    );
    assert.equal(env.mock.sessions.size, 0);
    assert.equal(env.mock.registers.length, 2);

    memberWs.send({ type: "join_voice", requestId: "after-reconnect" });
    const rejoined = await memberWs.waitForEvent("voice_joined", (m) => m.requestId === "after-reconnect",
    );
    assert.notEqual(rejoined.voice.sessionId, joined.voice.sessionId);
    assert.equal(env.mock.sessions.size, 1);

    await env.mock.close();
    await waitFor(() => !env.backend.voice.isControlReady(), 2_000, "control unavailable");
    memberWs.send({ type: "join_voice", requestId: "unavailable" });
    const unavailable = await memberWs.waitForEvent("error", (m) => m.requestId === "unavailable",
    );
    assert.equal(unavailable.code, "voice_unavailable");
    const freshWs = env.track(await WsTestClient.connect(env.port));
    const freshReady = await freshWs.authenticate(adminAuth.token);
    assert.deepEqual(freshReady.voice, { streams: [], self: null });
  });
});
