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
