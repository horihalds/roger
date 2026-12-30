import type { Message } from "../protocol.ts";

function compareIds(a: string, b: string): number {
  try {
    const left = BigInt(a);
    const right = BigInt(b);
    return left < right ? -1 : left > right ? 1 : 0;
  } catch {
    return a.localeCompare(b);
  }
}

export function sortMessages(messages: Message[]): Message[] {
  return [...messages].sort((a, b) => compareIds(a.id, b.id));
}

export function mergeMessages(existing: Message[], incoming: Message[]): Message[] {
  const byId = new Map<string, Message>();
  for (const message of existing) byId.set(message.id, message);
  for (const message of incoming) byId.set(message.id, message);
  return sortMessages([...byId.values()]);
}

export function newestMessageId(messages: Message[]): string | null {
  if (messages.length === 0) return null;
  let newest = messages[0]!.id;
  for (const message of messages) {
    if (compareIds(message.id, newest) > 0) newest = message.id;
  }
  return newest;
}

export function oldestMessageId(messages: Message[]): string | null {
  if (messages.length === 0) return null;
  let oldest = messages[0]!.id;
  for (const message of messages) {
    if (compareIds(message.id, oldest) < 0) oldest = message.id;
  }
  return oldest;
}

export function compareMessageIds(a: string, b: string): number {
  return compareIds(a, b);
}

export function generateClientId(): string {
  const cryptoObj = globalThis.crypto;
  if (cryptoObj && typeof cryptoObj.randomUUID === "function") {
    return cryptoObj.randomUUID();
  }
  const bytes = new Uint8Array(16);
  if (cryptoObj && typeof cryptoObj.getRandomValues === "function") {
    cryptoObj.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i += 1) bytes[i] = Math.floor(Math.random() * 256);
  }
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
