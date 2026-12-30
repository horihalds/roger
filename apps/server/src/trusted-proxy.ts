import { BlockList, isIP } from "node:net";

export type TrustedProxySet = {
  readonly entries: readonly string[];
  readonly isEmpty: boolean;
  isTrusted(address: string): boolean;
};

export type RequestOrigin = {
  /** Resolved client address used for rate limits and logs. */
  clientAddress: string;
  /** Only set when the connecting peer is a trusted proxy. */
  forwardedProto: "http" | "https" | null;
  /** Only set when the connecting peer is a trusted proxy. */
  forwardedHost: string | null;
  viaTrustedProxy: boolean;
};

type HeadersLike = Record<string, string | string[] | undefined>;

export function normalizeIp(raw: string): string | null {
  const value = raw.trim();
  if (value.length === 0 || value.includes("%")) return null;
  const family = isIP(value);
  if (family === 4) return value;
  if (family !== 6) return null;
  const lowered = value.toLowerCase();
  const mapped = /^::ffff:(\d{1,3}(?:\.\d{1,3}){3})$/.exec(lowered);
  if (mapped?.[1] && isIP(mapped[1]) === 4) return mapped[1];
  return lowered;
}

function splitHostPort(entry: string): { ip: string; prefix: number | null } {
  const slash = entry.indexOf("/");
  if (slash === -1) return { ip: entry, prefix: null };
  if (entry.indexOf("/", slash + 1) !== -1) {
    throw new Error(`TRUSTED_PROXIES entry has multiple prefixes: ${entry}`);
  }
  const ip = entry.slice(0, slash);
  const prefixText = entry.slice(slash + 1);
  if (!/^[0-9]{1,3}$/.test(prefixText)) {
    throw new Error(`TRUSTED_PROXIES entry has an invalid CIDR prefix: ${entry}`);
  }
  return { ip, prefix: Number(prefixText) };
}

export function parseTrustedProxies(entries: readonly string[]): TrustedProxySet {
  const blockList = new BlockList();
  const normalizedEntries: string[] = [];
  for (const rawEntry of entries) {
    const entry = rawEntry.trim();
    if (entry.length === 0) continue;
    const { ip: rawIp, prefix } = splitHostPort(entry);
    const ip = normalizeIp(rawIp);
    if (ip === null) {
      throw new Error(`TRUSTED_PROXIES contains an invalid IP or CIDR: ${entry}`);
    }
    const family = isIP(ip);
    if (family !== 4 && family !== 6) {
      throw new Error(`TRUSTED_PROXIES contains an invalid IP or CIDR: ${entry}`);
    }
    const maxPrefix = family === 4 ? 32 : 128;
    const type = family === 4 ? "ipv4" : "ipv6";
    if (prefix === null) {
      blockList.addAddress(ip, type);
      normalizedEntries.push(ip);
    } else {
      if (prefix < 0 || prefix > maxPrefix) {
        throw new Error(`TRUSTED_PROXIES CIDR prefix out of range: ${entry}`);
      }
      blockList.addSubnet(ip, prefix, type);
      normalizedEntries.push(`${ip}/${prefix}`);
    }
  }
  const list = blockList;
  const isEmpty = normalizedEntries.length === 0;
  return {
    entries: normalizedEntries,
    isEmpty,
    isTrusted(address: string): boolean {
      if (isEmpty) return false;
      const normalized = normalizeIp(address);
      if (normalized === null) return false;
      const family = isIP(normalized);
      const type = family === 4 ? "ipv4" : "ipv6";
      if (family !== 4 && family !== 6) return false;
      return list.check(normalized, type);
    },
  };
}

function headerValue(headers: HeadersLike, name: string): string | undefined {
  const value = headers[name];
  if (value === undefined) return undefined;
  return Array.isArray(value) ? value.join(",") : value;
}

function trustedForwardedHost(value: string | undefined): string | null {
  if (value === undefined) return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 255) return null;
  if (/[\s\u0000-\u001f\u007f]/.test(trimmed)) return null;
  return trimmed;
}

function resolveForwardedClient(
  peer: string,
  xff: string | undefined,
  proxies: TrustedProxySet,
): string {
  if (xff === undefined) return peer;
  const parts = xff.split(",").map((part) => part.trim());
  if (parts.length === 0) return peer;
  const parsed: string[] = [];
  for (const part of parts) {
    const ip = normalizeIp(part);
    if (ip === null) {
      // A malformed chain from a trusted peer is not trusted; fall back to the
      // connecting proxy address rather than guessing a client IP.
      return peer;
    }
    parsed.push(ip);
  }
  let current = peer;
  for (let i = parsed.length - 1; i >= 0; i -= 1) {
    const candidate = parsed[i];
    if (candidate === undefined) break;
    current = candidate;
    if (!proxies.isTrusted(candidate)) return candidate;
  }
  return current;
}

export function resolveRequestOrigin(
  remoteAddress: string | undefined,
  headers: HeadersLike,
  proxies: TrustedProxySet,
): RequestOrigin {
  const peer = remoteAddress === undefined ? null : normalizeIp(remoteAddress);
  if (peer === null) {
    return {
      clientAddress: "unknown",
      forwardedProto: null,
      forwardedHost: null,
      viaTrustedProxy: false,
    };
  }
  if (!proxies.isTrusted(peer)) {
    return {
      clientAddress: peer,
      forwardedProto: null,
      forwardedHost: null,
      viaTrustedProxy: false,
    };
  }
  const xff = headerValue(headers, "x-forwarded-for");
  const protoRaw = headerValue(headers, "x-forwarded-proto")?.trim().toLowerCase();
  const forwardedProto = protoRaw === "https" || protoRaw === "http" ? protoRaw : null;
  const forwardedHost = trustedForwardedHost(headerValue(headers, "x-forwarded-host"));
  return {
    clientAddress: resolveForwardedClient(peer, xff, proxies),
    forwardedProto,
    forwardedHost,
    viaTrustedProxy: true,
  };
}
