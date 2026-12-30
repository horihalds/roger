function isLoopbackHost(hostname: string): boolean {
  const lower = hostname.toLowerCase();
  return lower === "localhost" || lower === "127.0.0.1";
}

export function normalizeServerUrl(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.length === 0) throw new Error("Server URL is required");
  if (trimmed.length > 512) throw new Error("Server URL is too long");
  if (/[\s\u0000-\u001f\u007f]/.test(trimmed)) {
    throw new Error("Server URL must not contain whitespace or control characters");
  }
  const scheme = trimmed.startsWith("https://")
    ? "https"
    : trimmed.startsWith("http://")
      ? "http"
      : null;
  if (scheme === null) {
    throw new Error("Server URL must start with https:// (or http:// for localhost)");
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("Server URL is not valid");
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    throw new Error("Server URL must use http:// or https://");
  }
  if (parsed.protocol === "http:" && !isLoopbackHost(parsed.hostname)) {
    throw new Error("http:// is only allowed for localhost or 127.0.0.1; use https:// for remote servers");
  }
  if (parsed.username !== "" || parsed.password !== "") {
    throw new Error("Server URL must not contain credentials");
  }
  if (parsed.pathname !== "/" || parsed.search !== "" || parsed.hash !== "") {
    throw new Error("Server URL must be <scheme>://<host>[:port] without a path");
  }
  if (parsed.hostname.length === 0) throw new Error("Server URL has no host");
  return `${parsed.protocol}//${parsed.host}`;
}

export function apiUrl(serverUrl: string, path: string): string {
  return `${serverUrl}${path}`;
}

export function wsUrl(serverUrl: string): string {
  const url = new URL(serverUrl);
  if (url.protocol !== "https:" && url.protocol !== "http:") {
    throw new Error("Server URL must use http:// or https://");
  }
  const scheme = url.protocol === "https:" ? "wss" : "ws";
  return `${scheme}://${url.host}/ws`;
}
