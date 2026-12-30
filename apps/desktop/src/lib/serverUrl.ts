export function normalizeServerUrl(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.length === 0) throw new Error("Server URL is required");
  if (trimmed.length > 512) throw new Error("Server URL is too long");
  if (/[\s\u0000-\u001f\u007f]/.test(trimmed)) {
    throw new Error("Server URL must not contain whitespace or control characters");
  }
  if (!trimmed.startsWith("https://")) {
    throw new Error("Server URL must start with https://");
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("Server URL is not valid");
  }
  if (parsed.protocol !== "https:") throw new Error("Server URL must use https://");
  if (parsed.username !== "" || parsed.password !== "") {
    throw new Error("Server URL must not contain credentials");
  }
  if (parsed.pathname !== "/" || parsed.search !== "" || parsed.hash !== "") {
    throw new Error("Server URL must be https://<host>[:port] without a path");
  }
  if (parsed.hostname.length === 0) throw new Error("Server URL has no host");
  return `${parsed.protocol}//${parsed.host}`;
}

export function apiUrl(serverUrl: string, path: string): string {
  return `${serverUrl}${path}`;
}

export function wsUrl(serverUrl: string): string {
  if (!serverUrl.startsWith("https://")) {
    throw new Error("Server URL must use https://");
  }
  const url = new URL(serverUrl);
  return `wss://${url.host}/ws`;
}
