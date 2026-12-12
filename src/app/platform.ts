/** Tune runs on macOS. The webview's user agent says so; no Rust call is needed. */
export const isMac = /Macintosh|Mac OS X/.test(navigator.userAgent);

/** The name of the autostart switch. */
export const AUTOSTART = isMac ? "Start at login" : "Start with Windows";
/** The computer, as the user calls it. */
export const COMPUTER = isMac ? "Mac" : "PC";
