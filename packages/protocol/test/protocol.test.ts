import assert from "node:assert/strict";
import test from "node:test";

import { API_VERSION, VOICE_PROTOCOL_VERSION } from "../src/index.ts";

test("protocol versions are defined", () => {
  assert.equal(API_VERSION, 1);
  assert.equal(VOICE_PROTOCOL_VERSION, 1);
});
