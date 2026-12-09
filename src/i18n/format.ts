/**
 * Number and date formats of the interface's language. Every number, date
 * and time the interface shows is formatted here, in one locale, so the
 * interface never mixes the language of its text with the system's formats.
 */
export const LOCALE = "en-US";

/** `1,234`; `maximumFractionDigits` for values that are not whole. */
export function formatNumber(value: number, maximumFractionDigits = 0): string {
  return value.toLocaleString(LOCALE, { maximumFractionDigits });
}

/** `Dec 9, 2026, 2:03 PM`, in the system's timezone. */
export function formatDateTime(ms: number): string {
  return new Date(ms).toLocaleString(LOCALE, { dateStyle: "medium", timeStyle: "short" });
}

/** `Dec 9, 2026`, in the system's timezone. */
export function formatDate(ms: number): string {
  return new Date(ms).toLocaleDateString(LOCALE, { dateStyle: "medium" });
}

/** `02:03:04 PM`, in the system's timezone. */
export function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString(LOCALE, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

/** `Dec 9, 02:03:04 PM`, in the system's timezone. */
export function formatDayTime(ms: number): string {
  return new Date(ms).toLocaleString(LOCALE, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

/**
 * A Git author or committer time as recorded, in the timezone of the
 * commit, not the system's: `Dec 9, 2026, 2:03 PM UTC+02:00`.
 */
export function formatGitTime(seconds: number, offsetMinutes: number): string {
  const local = new Date((seconds + offsetMinutes * 60) * 1000);
  const shown = local.toLocaleString(LOCALE, { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" });
  const sign = offsetMinutes < 0 ? "−" : "+";
  const minutes = Math.abs(offsetMinutes);
  const hours = String(Math.floor(minutes / 60)).padStart(2, "0");
  return `${shown} UTC${sign}${hours}:${String(minutes % 60).padStart(2, "0")}`;
}
