import assert from "node:assert/strict";
import test from "node:test";

import {
  ControlCipher,
  REGISTER_REJECT_REASON,
  buildHello,
  deriveConnectionPrefix,
  parseControlToken,
  parseHello,
  type ControlMessage,
} from "../src/control-client.ts";

const TOKEN = "0123456789abcdef".repeat(8);

test("control token parsing splits independent keys and rejects invalid tokens", () => {
  const keys = parseControlToken(TOKEN);
  assert.equal(keys.c2sKey.toString("hex"), TOKEN.slice(0, 64));
  assert.equal(keys.s2cKey.toString("hex"), TOKEN.slice(64, 128));
  assert.throws(() => parseControlToken("11".repeat(63)));
  assert.throws(() => parseControlToken(`${"00".repeat(32)}${"11".repeat(32)}`));
  assert.throws(() => parseControlToken(`${"11".repeat(32)}${"00".repeat(32)}`));
});

test("handshake hello validation and prefix derivation", () => {
  const client = buildHello();
  const server = buildHello();
  const prefix = deriveConnectionPrefix(client.random, server.random);
  for (let i = 0; i < 8; i += 1) {
    assert.equal(prefix[i], (client.random[i] ?? 0) ^ (server.random[i] ?? 0));
  }
  assert.deepEqual(parseHello(client.hello), client.random);
  const badMagic = Buffer.from(client.hello);
  badMagic[0] = 0;
  assert.throws(() => parseHello(badMagic));
  const badVersion = Buffer.from(client.hello);
  badVersion[4] = 2;
  assert.throws(() => parseHello(badVersion));
  const badReserved = Buffer.from(client.hello);
  badReserved[5] = 1;
  assert.throws(() => parseHello(badReserved));
  assert.throws(() => parseHello(client.hello.subarray(0, 23)));
});

test("control frames roundtrip and enforce strict counters and authentication", () => {
  const keys = parseControlToken(TOKEN);
  const clientHello = buildHello();
  const serverHello = buildHello();
  const prefix = deriveConnectionPrefix(clientHello.random, serverHello.random);
  const client = new ControlCipher("client", prefix, keys);
  const server = new ControlCipher("server", prefix, keys);
  const register: ControlMessage = {
    type: "register",
    requestId: 42,
    sessionId: Buffer.alloc(16, 7),
    streamId: 0x1122334455667788n,
    userId: 99n,
    c2sKey: Buffer.alloc(32, 1),
    s2cKey: Buffer.alloc(32, 2),
  };
  const frame = client.encodeFrame(register);
  assert.equal(frame[0], 0);
  assert.equal(frame.readUInt16BE(0), 10 + 101 + 16);
  assert.deepEqual(server.decodeFrame(frame), register);
  assert.throws(() => server.decodeFrame(frame), /sequence/);

  const pong: ControlMessage = { type: "pong", nonce: 123n };
  const response = server.encodeFrame(pong);
  assert.equal(response.readUInt32BE(2 + 4), 1);
  assert.deepEqual(client.decodeFrame(response), pong);

  const ping = client.encodeFrame({ type: "ping", nonce: 5n });
  assert.equal(ping.readUInt32BE(2 + 4), 2);
  const tampered = Buffer.from(ping);
  tampered[tampered.length - 1] = (tampered[tampered.length - 1] ?? 0) ^ 1;
  assert.throws(() => server.decodeFrame(tampered), /authentication/);
  assert.deepEqual(server.decodeFrame(ping), { type: "ping", nonce: 5n });
  assert.throws(() => server.decodeFrame(ping.subarray(0, ping.length - 1)));
});

test("control result messages roundtrip with strict validation", () => {
  const keys = parseControlToken(TOKEN);
  const stop = buildHello();
  const prefix = deriveConnectionPrefix(stop.random, stop.random);
  const server = new ControlCipher("server", prefix, keys);
  const result = server.encodeFrame({
    type: "register_result",
    requestId: 7,
    accepted: true,
    reason: REGISTER_REJECT_REASON.none,
  });
  assert.equal(result.length, 2 + 10 + 7 + 16);
  const client = new ControlCipher("client", prefix, keys);
  assert.deepEqual(client.decodeFrame(result), {
    type: "register_result",
    requestId: 7,
    accepted: true,
    reason: 0,
  });
});
