import assert from "node:assert/strict";
import test from "node:test";

import {
  loadConfig,
  parseCertNames,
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
  assert.equal(config.httpsPort, 8443);
  assert.deepEqual(config.certNames, ["localhost", "127.0.0.1"]);
  assert.equal(config.dataDir, "/data");
  assert.equal(config.certPath, "/data/cert/server.crt");
  assert.equal(config.keyPath, "/data/cert/server.key");
  assert.equal(config.customTls, false);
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
  assert.equal(parsePort(undefined, "HTTPS_PORT", 8443), 8443);
  assert.equal(parsePort("9443", "HTTPS_PORT", 8443), 9443);
  assert.throws(() => parsePort("0", "HTTPS_PORT", 8443));
  assert.throws(() => parsePort("70000", "HTTPS_PORT", 8443));
  assert.throws(() => parsePort("443x", "HTTPS_PORT", 8443));
});

test("parseCertNames accepts hostnames and IPs and rejects injection", () => {
  assert.deepEqual(parseCertNames("chat.example.com, 10.0.0.5, ::1"), [
    "chat.example.com",
    "10.0.0.5",
    "::1",
  ]);
  assert.throws(() => parseCertNames("localhost/evil"));
  assert.throws(() => parseCertNames(" "));
  assert.throws(() => parseCertNames("bad_host"));
});

test("custom TLS paths must be paired", () => {
  assert.throws(() =>
    loadConfig({ ...BASE_ENV, TLS_CERT_PATH: "/etc/cert.pem" }),
  );
  const config = loadConfig({
    ...BASE_ENV,
    TLS_CERT_PATH: "/etc/cert.pem",
    TLS_KEY_PATH: "/etc/key.pem",
  });
  assert.equal(config.customTls, true);
  assert.equal(config.certPath, "/etc/cert.pem");
  assert.equal(config.keyPath, "/etc/key.pem");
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
