import assert from "node:assert/strict";
import test from "node:test";

import type { Message } from "../src/protocol.ts";
import { linkifyText } from "../src/lib/linkify.ts";
import {
  compareMessageIds,
  mergeMessages,
  newestMessageId,
  oldestMessageId,
} from "../src/lib/messages.ts";
import { apiUrl, normalizeServerUrl, wsUrl } from "../src/lib/serverUrl.ts";

test("server URLs require https except local loopback HTTP", () => {
  assert.equal(
    normalizeServerUrl("https://chat.example.com"),
    "https://chat.example.com",
  );
  assert.equal(
    normalizeServerUrl("https://10.0.0.5:8443/"),
    "https://10.0.0.5:8443",
  );
  assert.equal(
    normalizeServerUrl("http://localhost:8443/"),
    "http://localhost:8443",
  );
  assert.equal(
    normalizeServerUrl("http://127.0.0.1:8443"),
    "http://127.0.0.1:8443",
  );
  assert.throws(() => normalizeServerUrl("http://chat.example.com"));
  assert.throws(() => normalizeServerUrl("http://10.0.0.5:8443"));
  assert.throws(() => normalizeServerUrl("https://chat.example.com/api"));
  assert.throws(() => normalizeServerUrl("https://user:pass@chat.example.com"));
  assert.throws(() => normalizeServerUrl("https://chat.example.com?x=1"));
  assert.throws(() => normalizeServerUrl(""));
  assert.equal(apiUrl("https://chat.example.com", "/api/v1/me"), "https://chat.example.com/api/v1/me");
  assert.equal(wsUrl("https://chat.example.com:8443"), "wss://chat.example.com:8443/ws");
  assert.equal(wsUrl("http://localhost:8443"), "ws://localhost:8443/ws");
});

test("linkification only links http/https URLs and keeps other text literal", () => {
  const segments = linkifyText("see https://example.com/a?b=1. bad javascript:alert(1)");
  assert.deepEqual(segments, [
    { type: "text", text: "see " },
    { type: "link", text: "https://example.com/a?b=1", href: "https://example.com/a?b=1" },
    { type: "text", text: ". bad javascript:alert(1)" },
  ]);
  const unsafe = linkifyText("<script>alert(1)</script> http://example.com/x");
  assert.ok(unsafe.some((segment) => segment.type === "text" && segment.text.includes("<script>")));
  assert.ok(unsafe.some((segment) => segment.type === "link" && segment.href === "http://example.com/x"));
  const noLinks = linkifyText("plain text");
  assert.deepEqual(noLinks, [{ type: "text", text: "plain text" }]);
  const parentheses = linkifyText("(see https://example.com/a_(b))");
  assert.ok(
    parentheses.some(
      (segment) => segment.type === "link" && segment.href === "https://example.com/a_(b)",
    ),
  );
});

function message(id: string, content: string): Message {
  return {
    id,
    channelId: "1",
    author: { id: "1", name: "alice" },
    clientId: `c-${id}`,
    content,
    createdAt: "2026-01-01T00:00:00.000Z",
  };
}

test("message merging sorts by numeric id and deduplicates", () => {
  const merged = mergeMessages(
    [message("10", "ten"), message("2", "two")],
    [message("10", "ten updated"), message("3", "three")],
  );
  assert.deepEqual(
    merged.map((item) => [item.id, item.content]),
    [
      ["2", "two"],
      ["3", "three"],
      ["10", "ten updated"],
    ],
  );
  assert.equal(oldestMessageId(merged), "2");
  assert.equal(newestMessageId(merged), "10");
  assert.ok(compareMessageIds("9", "10") < 0);
  assert.equal(newestMessageId([]), null);
});
