import {
  MAX_CHANNEL_NAME_LENGTH,
  MAX_CLIENT_ID_LENGTH,
  MAX_MESSAGE_CODE_POINTS,
  MAX_REQUEST_ID_LENGTH,
  MAX_USER_NAME_LENGTH,
} from "../../../packages/protocol/src/index.ts";

const MAX_I64 = 9_223_372_036_854_775_807n;

export function isPlainObject(value: unknown): value is Record<string, unknown> {
  return (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    Object.getPrototypeOf(value) === Object.prototype
  );
}

export function parseId(raw: unknown, field = "id"): string {
  if (typeof raw !== "string" || !/^[1-9][0-9]{0,18}$/.test(raw)) {
    throw new ValidationError(`${field} is invalid`);
  }
  let value: bigint;
  try {
    value = BigInt(raw);
  } catch {
    throw new ValidationError(`${field} is invalid`);
  }
  if (value < 1n || value > MAX_I64) {
    throw new ValidationError(`${field} is invalid`);
  }
  return value.toString();
}

export class ValidationError extends Error {
  readonly code: string;

  constructor(message: string, code = "bad_request") {
    super(message);
    this.name = "ValidationError";
    this.code = code;
  }
}

function hasControlChars(value: string): boolean {
  return /[\u0000-\u001f\u007f]/.test(value);
}

export function validateUserName(raw: unknown): string {
  if (typeof raw !== "string") {
    throw new ValidationError("name must be a string");
  }
  if (
    raw.length < 1 ||
    raw.length > MAX_USER_NAME_LENGTH ||
    !/^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(raw)
  ) {
    throw new ValidationError(
      `name must be 1-${MAX_USER_NAME_LENGTH} characters: letters, digits, underscore, dot or dash`,
    );
  }
  return raw;
}

export function validateChannelName(raw: unknown): string {
  if (typeof raw !== "string") {
    throw new ValidationError("name must be a string");
  }
  const value = raw;
  if (
    value.length < 1 ||
    value.length > MAX_CHANNEL_NAME_LENGTH ||
    value !== value.trim() ||
    hasControlChars(value) ||
    !/^[A-Za-z0-9][A-Za-z0-9 _.-]*$/.test(value)
  ) {
    throw new ValidationError(
      `name must be 1-${MAX_CHANNEL_NAME_LENGTH} characters without leading/trailing spaces or control characters`,
    );
  }
  return value;
}

export function validateMessageContent(raw: unknown): string {
  if (typeof raw !== "string") {
    throw new ValidationError("content must be a string");
  }
  if (raw.includes("\u0000")) {
    throw new ValidationError("content must not contain NUL");
  }
  if (raw.trim().length === 0) {
    throw new ValidationError("content must not be empty");
  }
  if (raw.length > MAX_MESSAGE_CODE_POINTS * 4) {
    throw new ValidationError(
      `content must be at most ${MAX_MESSAGE_CODE_POINTS} code points`,
    );
  }
  let count = 0;
  for (const _char of raw) {
    count += 1;
    if (count > MAX_MESSAGE_CODE_POINTS) {
      throw new ValidationError(
        `content must be at most ${MAX_MESSAGE_CODE_POINTS} code points`,
      );
    }
  }
  return raw;
}

export function validateClientId(raw: unknown): string {
  if (
    typeof raw !== "string" ||
    raw.length < 1 ||
    raw.length > MAX_CLIENT_ID_LENGTH ||
    !/^[A-Za-z0-9._:-]+$/.test(raw)
  ) {
    throw new ValidationError(
      `clientId must be 1-${MAX_CLIENT_ID_LENGTH} characters: letters, digits, dot, colon, underscore or dash`,
    );
  }
  return raw;
}

export function validateRequestId(raw: unknown): string {
  if (
    typeof raw !== "string" ||
    raw.length < 1 ||
    raw.length > MAX_REQUEST_ID_LENGTH ||
    hasControlChars(raw)
  ) {
    throw new ValidationError(
      `requestId must be 1-${MAX_REQUEST_ID_LENGTH} characters without control characters`,
    );
  }
  return raw;
}

export function validateToken(raw: unknown, field: string): string {
  if (typeof raw !== "string" || !/^[A-Za-z0-9_-]{43}$/.test(raw)) {
    throw new ValidationError(`${field} is invalid`);
  }
  return raw;
}

export function validateChallengeId(raw: unknown): string {
  if (typeof raw !== "string" || !/^[A-Za-z0-9_-]{22}$/.test(raw)) {
    throw new ValidationError("challengeId is invalid");
  }
  return raw;
}

export function validateHex(raw: unknown, bytes: number, field: string): Buffer {
  if (
    typeof raw !== "string" ||
    raw.length !== bytes * 2 ||
    !/^[0-9a-fA-F]+$/.test(raw)
  ) {
    throw new ValidationError(`${field} is invalid`);
  }
  return Buffer.from(raw, "hex");
}

export function parsePublicKey(raw: unknown): Buffer {
  return validateHex(raw, 32, "publicKey");
}

export function parseSignature(raw: unknown): Buffer {
  return validateHex(raw, 64, "signature");
}

export function parseChallengeHex(raw: unknown): Buffer {
  return validateHex(raw, 32, "challenge");
}

export function validateExpiresInSeconds(raw: unknown): number {
  if (raw === undefined) return 7 * 24 * 60 * 60;
  if (
    typeof raw !== "number" ||
    !Number.isSafeInteger(raw) ||
    raw < 60 ||
    raw > 2_592_000
  ) {
    throw new ValidationError(
      "expiresInSeconds must be an integer between 60 and 2592000",
    );
  }
  return raw;
}

export function validateServerPasswordField(raw: unknown): string | undefined {
  if (raw === undefined) return undefined;
  if (typeof raw !== "string" || raw.length > 4096) {
    throw new ValidationError("serverPassword is invalid");
  }
  return raw;
}
