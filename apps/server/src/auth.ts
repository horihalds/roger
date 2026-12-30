import {
  createHash,
  createPublicKey,
  randomBytes,
  timingSafeEqual,
  verify,
} from "node:crypto";

export type ChallengePurpose = "login" | "register";

export type ChallengeRecord = {
  id: string;
  purpose: ChallengePurpose;
  challenge: Buffer;
  publicKey: Buffer;
  name?: string;
  expiresAt: number;
};

const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");
const CHALLENGE_TTL_MS = 60_000;
const MAX_CHALLENGES = 1_000;

const LOGIN_CONTEXT = Buffer.from("roger-auth-v1\0login\0", "utf8");
const REGISTER_CONTEXT = Buffer.from("roger-auth-v1\0register\0", "utf8");

export function loginSigningPayload(challenge: Buffer): Buffer {
  return Buffer.concat([LOGIN_CONTEXT, challenge]);
}

export function registerSigningPayload(challenge: Buffer): Buffer {
  return Buffer.concat([REGISTER_CONTEXT, challenge]);
}

export function verifyEd25519(
  publicKeyRaw: Buffer,
  payload: Buffer,
  signature: Buffer,
): boolean {
  if (publicKeyRaw.length !== 32 || signature.length !== 64) return false;
  try {
    const key = createPublicKey({
      key: Buffer.concat([ED25519_SPKI_PREFIX, publicKeyRaw]),
      format: "der",
      type: "spki",
    });
    return verify(null, payload, key, signature);
  } catch {
    return false;
  }
}

export function generateSessionToken(): string {
  return randomBytes(32).toString("base64url");
}

export function generateInviteToken(): string {
  return randomBytes(32).toString("base64url");
}

export function hashToken(token: string): Buffer {
  return createHash("sha256").update(token, "utf8").digest();
}

export function verifyServerPassword(
  configured: string | null,
  provided: string | undefined,
): boolean {
  if (configured === null) return true;
  if (provided === undefined) return false;
  const expected = createHash("sha256").update(configured, "utf8").digest();
  const actual = createHash("sha256").update(provided, "utf8").digest();
  return timingSafeEqual(expected, actual);
}

export class ChallengeStore {
  private readonly records = new Map<string, ChallengeRecord>();
  private readonly now: () => number;

  constructor(now: () => number = Date.now) {
    this.now = now;
  }

  private prune(): void {
    const current = this.now();
    for (const [id, record] of this.records) {
      if (record.expiresAt <= current) this.records.delete(id);
    }
    while (this.records.size >= MAX_CHALLENGES) {
      const oldest = this.records.keys().next();
      if (oldest.done) break;
      this.records.delete(oldest.value);
    }
  }

  issue(input: {
    purpose: ChallengePurpose;
    publicKey: Buffer;
    name?: string;
  }): { id: string; challengeHex: string; expiresAt: string } {
    this.prune();
    const id = randomBytes(16).toString("base64url");
    const challenge = randomBytes(32);
    const expiresAt = this.now() + CHALLENGE_TTL_MS;
    this.records.set(id, {
      id,
      purpose: input.purpose,
      challenge,
      publicKey: Buffer.from(input.publicKey),
      ...(input.name !== undefined ? { name: input.name } : {}),
      expiresAt,
    });
    return {
      id,
      challengeHex: challenge.toString("hex"),
      expiresAt: new Date(expiresAt).toISOString(),
    };
  }

  consume(id: string): ChallengeRecord | null {
    const record = this.records.get(id);
    if (record === undefined) return null;
    this.records.delete(id);
    if (record.expiresAt <= this.now()) return null;
    return record;
  }

  clear(): void {
    this.records.clear();
  }
}
