import { isIP } from "node:net";
import path from "node:path";

import { parseTrustedProxies } from "./trusted-proxy.ts";

export type ServerConfig = {
  httpsPort: number;
  dataDir: string;
  certNames: string[];
  certPath: string;
  keyPath: string;
  customTls: boolean;
  databaseUrl: string;
  serverPassword: string | null;
  trustedProxies: string[];
  voicePublicHost: string;
  voicePort: number;
  voiceControlHost: string;
  voiceControlPort: number;
  voiceControlToken: string;
  voiceWssGraceMs: number;
};

type Env = Record<string, string | undefined>;

function envValue(env: Env, name: string): string | undefined {
  const value = env[name];
  if (value === undefined) return undefined;
  const trimmed = value.trim();
  return trimmed.length === 0 ? undefined : trimmed;
}

export function parsePort(
  raw: string | undefined,
  name: string,
  defaultValue: number,
): number {
  if (raw === undefined) return defaultValue;
  if (!/^[0-9]+$/.test(raw)) {
    throw new Error(`${name} must be an integer between 1 and 65535`);
  }
  const port = Number(raw);
  if (!Number.isSafeInteger(port) || port < 1 || port > 65535) {
    throw new Error(`${name} must be an integer between 1 and 65535`);
  }
  return port;
}

export function parseNonNegativeInt(
  raw: string | undefined,
  name: string,
  defaultValue: number,
  max: number,
): number {
  if (raw === undefined) return defaultValue;
  if (!/^[0-9]+$/.test(raw)) {
    throw new Error(`${name} must be an integer between 0 and ${max}`);
  }
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 0 || value > max) {
    throw new Error(`${name} must be an integer between 0 and ${max}`);
  }
  return value;
}

function validHostname(name: string): boolean {
  if (name.length === 0 || name.length > 253) return false;
  const labels = name.split(".");
  return labels.every(
    (label) =>
      label.length >= 1 &&
      label.length <= 63 &&
      /^[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?$/.test(label),
  );
}

export function parseCertNames(raw: string | undefined): string[] {
  const source = raw ?? "localhost,127.0.0.1";
  const names = source
    .split(",")
    .map((name) => name.trim())
    .filter((name) => name.length > 0);
  if (names.length === 0) {
    throw new Error("CERT_NAMES must contain at least one hostname or IP");
  }
  for (const name of names) {
    if (isIP(name) === 0 && !validHostname(name)) {
      throw new Error(`CERT_NAMES contains an invalid hostname or IP: ${name}`);
    }
  }
  return [...new Set(names)];
}

export function parseTrustedProxyList(raw: string | undefined): string[] {
  if (raw === undefined) return [];
  const entries = raw
    .split(",")
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0);
  return [...parseTrustedProxies(entries).entries];
}

export function parseHostSetting(
  raw: string | undefined,
  name: string,
  defaultValue: string,
): string {
  const value = raw ?? defaultValue;
  if (value.length > 255 || /\s/.test(value) || /[\u0000-\u001f\u007f]/.test(value)) {
    throw new Error(`${name} must be a hostname or IP address`);
  }
  if (isIP(value) === 0 && !validHostname(value)) {
    throw new Error(`${name} must be a hostname or IP address`);
  }
  return value;
}

export function validateControlToken(raw: string | undefined): string {
  if (raw === undefined || !/^[0-9a-fA-F]{128}$/.test(raw)) {
    throw new Error(
      "VOICE_CONTROL_TOKEN must be 128 hex characters (64 random bytes)",
    );
  }
  const token = raw.toLowerCase();
  if (
    /^0{64}$/.test(token.slice(0, 64)) ||
    /^0{64}$/.test(token.slice(64))
  ) {
    throw new Error("VOICE_CONTROL_TOKEN halves must not be all zero");
  }
  return token;
}

function parseDatabaseUrl(raw: string | undefined): string {
  if (raw === undefined) {
    throw new Error("DATABASE_URL is required");
  }
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error("DATABASE_URL must be a postgres:// or postgresql:// URL");
  }
  if (parsed.protocol !== "postgres:" && parsed.protocol !== "postgresql:") {
    throw new Error("DATABASE_URL must be a postgres:// or postgresql:// URL");
  }
  return raw;
}

export function loadDatabaseUrl(env: Env): string {
  return parseDatabaseUrl(envValue(env, "DATABASE_URL"));
}

export function loadConfig(env: Env): ServerConfig {
  const httpsPort = parsePort(
    envValue(env, "HTTPS_PORT"),
    "HTTPS_PORT",
    8443,
  );
  const dataDir = path.resolve(envValue(env, "DATA_DIR") ?? "/data");
  const certNames = parseCertNames(envValue(env, "CERT_NAMES"));
  const defaultCertDir = path.join(dataDir, "cert");
  const configuredCertPath = envValue(env, "TLS_CERT_PATH");
  const configuredKeyPath = envValue(env, "TLS_KEY_PATH");

  if ((configuredCertPath === undefined) !== (configuredKeyPath === undefined)) {
    throw new Error(
      "TLS_CERT_PATH and TLS_KEY_PATH must both be set, or both be unset",
    );
  }

  const serverPasswordRaw = env.SERVER_PASSWORD;
  let serverPassword: string | null = null;
  if (serverPasswordRaw !== undefined && serverPasswordRaw.length > 0) {
    if (serverPasswordRaw.length > 4096) {
      throw new Error("SERVER_PASSWORD is too long");
    }
    serverPassword = serverPasswordRaw;
  }

  const customTls = configuredCertPath !== undefined;
  return {
    httpsPort,
    dataDir,
    certNames,
    certPath: configuredCertPath ?? path.join(defaultCertDir, "server.crt"),
    keyPath: configuredKeyPath ?? path.join(defaultCertDir, "server.key"),
    customTls,
    databaseUrl: parseDatabaseUrl(envValue(env, "DATABASE_URL")),
    serverPassword,
    trustedProxies: parseTrustedProxyList(envValue(env, "TRUSTED_PROXIES")),
    voicePublicHost: parseHostSetting(
      envValue(env, "VOICE_PUBLIC_HOST"),
      "VOICE_PUBLIC_HOST",
      "localhost",
    ),
    voicePort: parsePort(
      envValue(env, "VOICE_PORT"),
      "VOICE_PORT",
      40000,
    ),
    voiceControlHost: parseHostSetting(
      envValue(env, "VOICE_CONTROL_HOST"),
      "VOICE_CONTROL_HOST",
      "voice",
    ),
    voiceControlPort: parsePort(
      envValue(env, "VOICE_CONTROL_PORT"),
      "VOICE_CONTROL_PORT",
      40001,
    ),
    voiceControlToken: validateControlToken(
      envValue(env, "VOICE_CONTROL_TOKEN"),
    ),
    voiceWssGraceMs: parseNonNegativeInt(
      envValue(env, "VOICE_WSS_GRACE_MS"),
      "VOICE_WSS_GRACE_MS",
      30_000,
      600_000,
    ),
  };
}
