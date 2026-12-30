// The version of AppBahn the UI runs, as the page's footer writes it: a
// commit as its first 12 characters, a release's version with a `v`.

/** Whether `version` is a commit: 7 to 40 hexadecimal digits, not all of
 * them decimal. */
function isCommit(version: string): boolean {
  return /^[0-9a-f]{7,40}$/.test(version) && /[a-f]/.test(version);
}

/** How the footer writes `version`. */
export function shownVersion(version: string): string {
  if (isCommit(version)) return version.slice(0, 12);
  return /^\d/.test(version) ? `v${version}` : version;
}
