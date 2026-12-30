import assert from "node:assert/strict";
import test from "node:test";

import {
  normalizeIp,
  parseTrustedProxies,
  resolveRequestOrigin,
} from "../src/trusted-proxy.ts";

test("normalizes IPv4-mapped IPv6 addresses and rejects invalid values", () => {
  assert.equal(normalizeIp("::ffff:127.0.0.1"), "127.0.0.1");
  assert.equal(normalizeIp("2001:DB8::1"), "2001:db8::1");
  assert.equal(normalizeIp("fe80::1%eth0"), null);
  assert.equal(normalizeIp("bad"), null);
});

test("untrusted peers cannot spoof forwarded headers", () => {
  const proxies = parseTrustedProxies(["10.0.0.0/8"]);
  const origin = resolveRequestOrigin(
    "::ffff:198.51.100.20",
    {
      "x-forwarded-for": "203.0.113.9",
      "x-forwarded-proto": "http",
      "x-forwarded-host": "evil.example",
      host: "evil.example",
    },
    proxies,
  );
  assert.equal(origin.clientAddress, "198.51.100.20");
  assert.equal(origin.viaTrustedProxy, false);
  assert.equal(origin.forwardedProto, null);
  assert.equal(origin.forwardedHost, null);
});

test("trusted proxy chain takes the rightmost untrusted address", () => {
  const proxies = parseTrustedProxies(["10.0.0.0/8", "192.168.0.0/16", "127.0.0.1"]);
  const origin = resolveRequestOrigin(
    "::ffff:10.0.0.5",
    {
      "x-forwarded-for": "198.51.100.99, 203.0.113.7, 192.168.1.10",
      "x-forwarded-proto": "https",
      "x-forwarded-host": "chat.example.com",
    },
    proxies,
  );
  assert.equal(origin.clientAddress, "203.0.113.7");
  assert.equal(origin.viaTrustedProxy, true);
  assert.equal(origin.forwardedProto, "https");
  assert.equal(origin.forwardedHost, "chat.example.com");
});

test("all-trusted chains resolve to the leftmost address", () => {
  const proxies = parseTrustedProxies(["10.0.0.0/8"]);
  const origin = resolveRequestOrigin(
    "10.0.0.5",
    { "x-forwarded-for": "10.0.0.9, 10.0.0.6" },
    proxies,
  );
  assert.equal(origin.clientAddress, "10.0.0.9");
});

test("malformed forwarded chains fall back to the connecting proxy", () => {
  const proxies = parseTrustedProxies(["10.0.0.0/8"]);
  const origin = resolveRequestOrigin(
    "10.0.0.5",
    { "x-forwarded-for": "203.0.113.7, not-an-ip" },
    proxies,
  );
  assert.equal(origin.clientAddress, "10.0.0.5");
  assert.equal(origin.viaTrustedProxy, true);
});

test("IPv6 proxy CIDRs are matched", () => {
  const proxies = parseTrustedProxies(["2001:db8::/32"]);
  const origin = resolveRequestOrigin(
    "2001:db8::5",
    { "x-forwarded-for": "2001:db8::9, 2001:db9::7" },
    proxies,
  );
  assert.equal(origin.clientAddress, "2001:db9::7");
});
