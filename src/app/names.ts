import { BANDS } from "../pixels";

/** Names for the apps Tune knows: Windows executable names, then macOS bundle ids. Each
 * name is part of the app's id, so a search for the name on the screen finds the row. */
const NAMES: Record<string, string> = {
  "brave.exe": "Brave",
  "chrome.exe": "Chrome",
  "discord.exe": "Discord",
  "firefox.exe": "Firefox",
  "ms-teams.exe": "Teams",
  "msedge.exe": "Edge",
  "opera.exe": "Opera",
  "skype.exe": "Skype",
  "slack.exe": "Slack",
  "spotify.exe": "Spotify",
  "teams.exe": "Teams",
  "vivaldi.exe": "Vivaldi",
  "vlc.exe": "VLC",
  "zoom.exe": "Zoom",

  "com.apple.facetime": "FaceTime",
  "com.apple.music": "Music",
  "com.apple.safari": "Safari",
  "com.brave.browser": "Brave",
  "com.google.chrome": "Chrome",
  "com.hnc.discord": "Discord",
  "com.microsoft.edgemac": "Edge",
  "com.microsoft.teams": "Teams",
  "com.microsoft.teams2": "Teams",
  "com.operasoftware.opera": "Opera",
  "com.skype.skype": "Skype",
  "com.spotify.client": "Spotify",
  "com.tinyspeck.slackmacgap": "Slack",
  "com.vivaldi.vivaldi": "Vivaldi",
  "org.mozilla.firefox": "Firefox",
  "org.videolan.vlc": "VLC",
  "us.zoom.xos": "Zoom",
};

/** The name to show for an app. `name` is the running app's own name, which Rust gives on
 * macOS. Without it: the table, else the file name with no ".exe" (Windows), or the last
 * part of the bundle id (macOS: "com.example.player" is "Player").
 * ponytail: no name or icon from the executable file on Windows. */
export function appName(exe: string, name?: string | null) {
  if (name) return name;
  // A bundle id has three parts or more. A tool's file name can have a dot ("python3.12").
  const parts = exe.split(".");
  const stem = exe.endsWith(".exe") ? exe.slice(0, -4) : parts.length >= 3 ? parts[parts.length - 1] : exe;
  return NAMES[exe] ?? stem.charAt(0).toUpperCase() + stem.slice(1);
}

/** A colour from a text: the same text always gets the same colour. Not the darkest band,
 * because dark text is hard to read on it. */
export function band(text: string) {
  let h = 0;
  for (const c of text) h = (h * 31 + c.charCodeAt(0)) % 360;
  return BANDS[h % 4];
}
