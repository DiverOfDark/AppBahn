// How long ago something happened, as kubectl prints an object's age:
// 45s, 12m, 3h, 5d.

/** The age of `since`, an RFC 3339 time, at `now`, in milliseconds. */
export function age(since: string, now: number): string {
  const start = Date.parse(since);
  if (Number.isNaN(start)) return "–";
  const seconds = Math.max(0, Math.floor((now - start) / 1000));
  if (seconds < 120) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 120) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

/** How long ago `since` was, at `now`, as people say it: just now, 12m,
 * 1h 42m, 5h, 3d, 2mo. */
export function ago(since: string, now: number): string {
  const start = Date.parse(since);
  if (Number.isNaN(start)) return "–";
  const minutes = Math.max(0, Math.floor((now - start) / 60_000));
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 6) {
    const rest = minutes % 60;
    return rest > 0 ? `${hours}h ${rest}m ago` : `${hours}h ago`;
  }
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 60) return `${days}d ago`;
  return `${Math.floor(days / 30)}mo ago`;
}
