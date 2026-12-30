export type LinkSegment =
  | { type: "text"; text: string }
  | { type: "link"; text: string; href: string };

const URL_PATTERN = /https?:\/\/[^\s<>"']+/g;
const TRAILING = new Set([".", ",", ";", ":", "!", "?", ")", "]", "}"]);

function validHttpUrl(candidate: string): boolean {
  if (candidate.length === 0) return false;
  try {
    const parsed = new URL(candidate);
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

function trimTrailing(candidate: string): string {
  let end = candidate.length;
  while (end > 0) {
    const ch = candidate[end - 1];
    if (ch !== undefined && TRAILING.has(ch)) {
      if (ch === ")" && (candidate.slice(0, end).match(/\(/g)?.length ?? 0) >= (candidate.slice(0, end).match(/\)/g)?.length ?? 0)) {
        break;
      }
      end -= 1;
    } else {
      break;
    }
  }
  return candidate.slice(0, end);
}

export function linkifyText(text: string): LinkSegment[] {
  const segments: LinkSegment[] = [];
  let cursor = 0;
  URL_PATTERN.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = URL_PATTERN.exec(text)) !== null) {
    const raw = match[0];
    const href = trimTrailing(raw);
    if (!validHttpUrl(href)) continue;
    const start = match.index;
    if (start > cursor) {
      segments.push({ type: "text", text: text.slice(cursor, start) });
    }
    segments.push({ type: "link", text: href, href });
    cursor = start + href.length;
    URL_PATTERN.lastIndex = cursor;
  }
  if (cursor < text.length) {
    segments.push({ type: "text", text: text.slice(cursor) });
  }
  if (segments.length === 0) return [{ type: "text", text }];
  return segments;
}
