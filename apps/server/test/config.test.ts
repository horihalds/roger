import assert from "node:assert/strict";
import test from "node:test";

import {
  loadConfig,
  parsePort,
  parseTrustedProxyList,
  validateControlToken,
} from "../src/config.ts";

const BASE_ENV = {
  DATABASE_URL: "postgresql://roger:secret@127.0.0.1:5432/roger",
  VOICE_CONTROL_TOKEN: "ab".repeat(64),
};

test("loadConfig provides safe defaults", () => {
  const config = loadConfig(BASE_ENV);
  assert.equal(config.httpPort, 8443);
  assert.equal(config.dataDir, "/data");
  assert.equal(config.serverPassword, null);
  assert.deepEqual(config.trustedProxies, []);
  assert.equal(config.voicePublicHost, "localhost");
  assert.equal(config.voicePort, 40000);
  assert.equal(config.voiceControlHost, "voice");
  assert.equal(config.voiceControlPort, 40001);
  assert.equal(config.voiceWssGraceMs, 30000);
});

test("loadConfig requires DATABASE_URL and a valid control token", () => {
  assert.throws(() => loadConfig({ VOICE_CONTROL_TOKEN: BASE_ENV.VOICE_CONTROL_TOKEN }));
  assert.throws(() => loadConfig({ DATABASE_URL: BASE_ENV.DATABASE_URL }));
  assert.throws(() =>
    loadConfig({ ...BASE_ENV, VOICE_CONTROL_TOKEN: "11".repeat(63) }),
  );
  assert.throws(() =>
    loadConfig({ ...BASE_ENV, VOICE_CONTROL_TOKEN: `${"00".repeat(32)}${"11".repeat(32)}` }),
  );
  assert.throws(() =>
    loadConfig({ ...BASE_ENV, DATABASE_URL: "https://example.com/db" }),
  );
});

test("parsePort accepts valid ports and rejects invalid values", () => {
  assert.equal(parsePort(undefined, "HTTP_PORT", 8443), 8443);
  assert.equal(parsePort("9443", "HTTP_PORT", 8443), 9443);
  assert.throws(() => parsePort("0", "HTTP_PORT", 8443));
  assert.throws(() => parsePort("70000", "HTTP_PORT", 8443));
  assert.throws(() => parsePort("443x", "HTTP_PORT", 8443));
});

test("trusted proxy list and server password configuration validate", () => {
  assert.deepEqual(parseTrustedProxyList("127.0.0.1, 10.0.0.0/8, ::1"), [
    "127.0.0.1",
    "10.0.0.0/8",
    "::1",
  ]);
  assert.throws(() => parseTrustedProxyList("not-an-ip"));
  assert.throws(() => parseTrustedProxyList("10.0.0.0/99"));
  assert.equal(validateControlToken("AB".repeat(64)), "ab".repeat(64));
  const config = loadConfig({ ...BASE_ENV, SERVER_PASSWORD: " shared pass " });
  assert.equal(config.serverPassword, " shared pass ");
});
