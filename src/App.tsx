import {
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import "./App.css";

type ClipSummary = {
  id: number;
  contentType: "text" | "url" | "image";
  textPreview: string;
  isFavorite: boolean;
  isLocked: boolean;
  createdAt: string;
};

type ClipFilter =
  | "all"
  | "favorites"
  | "notFavorites"
  | ClipSummary["contentType"];

type ClipDetail = {
  id: number;
  sourceId: string | null;
  contentType: "text" | "url" | "image";
  textPreview: string;
  fullText: string | null;
  richTextHtml: string | null;
  imageDataUrl: string | null;
  imageWidth: number | null;
  imageHeight: number | null;
  isFavorite: boolean;
  isLocked: boolean;
  createdAt: string;
  byteSize: number;
};

type BackendStatus = {
  databasePath: string;
  totalClips: number;
  listenerMode: string;
  pollIntervalMs: number;
  historyStatus: string;
  importedHistoryItems: number;
};

type HistoryRefreshResult = {
  importedCount: number;
  historyStatus: string;
  totalClips: number;
};

type HistoryArchiveExportResult = {
  destinationPath: string;
  exportedCount: number;
  message: string;
};

type HistoryArchiveImportResult = {
  importedCount: number;
  totalClips: number;
  message: string;
};

type DesktopSettings = {
  backgroundModeEnabled: boolean;
  shortcut: string;
  darkModeEnabled: boolean;
  themePreset: ThemePresetId;
  launchOnStartupEnabled: boolean;
  sensitiveClipsEnabled: boolean;
  autoLockSensitiveClips: boolean;
  hasMasterPassword: boolean;
  clipExpiryEnabled: boolean;
  clipExpiryDays: number;
};

type ThemePresetId =
  | "win-slate"
  | "nordic-ink"
  | "aurora"
  | "ember"
  | "cedar"
  | "solar-sand";

const THEME_PRESET_IDS: ThemePresetId[] = [
  "win-slate",
  "nordic-ink",
  "aurora",
  "ember",
  "cedar",
  "solar-sand",
];

type ThemePreviewTone = {
  shell: string;
  panel: string;
  border: string;
  accent: string;
  text: string;
  muted: string;
};

type ThemePreset = {
  id: ThemePresetId;
  label: string;
  blurb: string;
  preview: {
    dark: ThemePreviewTone;
    light: ThemePreviewTone;
  };
};

type SocialLink = {
  label: string;
  url: string;
  icon: "github" | "linkedin" | "telegram";
};

type DeveloperApp = {
  name: string;
  url: string;
  blurb: string;
};

type AppTab = "history" | "settings" | "about";

const DEFAULT_SETTINGS: DesktopSettings = {
  backgroundModeEnabled: true,
  shortcut: "Alt+Shift+V",
  darkModeEnabled: false,
  themePreset: "win-slate",
  launchOnStartupEnabled: true,
  sensitiveClipsEnabled: false,
  autoLockSensitiveClips: true,
  hasMasterPassword: false,
  clipExpiryEnabled: false,
  clipExpiryDays: 7,
};

const CLIP_EXPIRY_OPTIONS = [
  { value: 1, label: "1 day" },
  { value: 2, label: "2 days" },
  { value: 3, label: "3 days" },
  { value: 4, label: "4 days" },
  { value: 7, label: "1 week" },
  { value: 14, label: "2 weeks" },
  { value: 30, label: "30 days" },
];

const CLIP_FILTER_OPTIONS: Array<{ value: ClipFilter; label: string }> = [
  { value: "all", label: "All" },
  { value: "notFavorites", label: "Non-fav" },
  { value: "favorites", label: "Fav" },
  { value: "url", label: "URL" },
  { value: "text", label: "TXT" },
  { value: "image", label: "IMG" },
];

const INITIAL_CLIP_LOAD_LIMIT = 200;
const CLIP_LOAD_STEP = 200;
const SNAPSHOT_FALLBACK_INTERVAL_MS = 15_000;
const CLIP_EVENT_REFRESH_DEBOUNCE_MS = 120;

const THEME_PRESETS: ThemePreset[] = [
  {
    id: "win-slate",
    label: "Win Slate",
    blurb: "Windows 11-style glass surfaces with softer blue focus accents.",
    preview: {
      dark: {
        shell: "#1d252d",
        panel: "#313b46",
        border: "#617486",
        accent: "#87bdfd",
        text: "#f2f6fc",
        muted: "#a6b4c6",
      },
      light: {
        shell: "#eef4fb",
        panel: "#fbfdff",
        border: "#ced8e7",
        accent: "#5c91eb",
        text: "#1c2736",
        muted: "#7b889b",
      },
    },
  },
  {
    id: "nordic-ink",
    label: "Nordic Ink",
    blurb: "Cool navy panels with aqua highlights and softer spacing.",
    preview: {
      dark: {
        shell: "#152430",
        panel: "#1d3343",
        border: "#366176",
        accent: "#5ec2cb",
        text: "#edf8fb",
        muted: "#97b4c0",
      },
      light: {
        shell: "#edf6f8",
        panel: "#fdfefe",
        border: "#b7d7de",
        accent: "#4aa7b2",
        text: "#1d3940",
        muted: "#6c8b92",
      },
    },
  },
  {
    id: "aurora",
    label: "Aurora",
    blurb: "A deeper blue-green blend with brighter accent contrast.",
    preview: {
      dark: {
        shell: "#121a31",
        panel: "#1a2746",
        border: "#375987",
        accent: "#61d4a0",
        text: "#eef5ff",
        muted: "#94a4c4",
      },
      light: {
        shell: "#eef4fb",
        panel: "#fefefe",
        border: "#bfd0e7",
        accent: "#4eab85",
        text: "#1f2f4c",
        muted: "#7587a4",
      },
    },
  },
  {
    id: "ember",
    label: "Ember",
    blurb: "Warm copper accents over charcoal surfaces with softer card corners.",
    preview: {
      dark: {
        shell: "#271d1b",
        panel: "#332522",
        border: "#6d4a40",
        accent: "#ffad7a",
        text: "#fff1ec",
        muted: "#c2a299",
      },
      light: {
        shell: "#fbf2ec",
        panel: "#fffdfb",
        border: "#e3c4b4",
        accent: "#df8554",
        text: "#432720",
        muted: "#96796f",
      },
    },
  },
  {
    id: "cedar",
    label: "Cedar",
    blurb: "Green workstation tones with a calmer, more matte panel feel.",
    preview: {
      dark: {
        shell: "#17221c",
        panel: "#203228",
        border: "#446454",
        accent: "#71d39b",
        text: "#edf8f1",
        muted: "#97b5a3",
      },
      light: {
        shell: "#eef7f1",
        panel: "#fdfefd",
        border: "#c0d7ca",
        accent: "#4ba972",
        text: "#21392a",
        muted: "#738c7b",
      },
    },
  },
  {
    id: "solar-sand",
    label: "Solar Sand",
    blurb: "Warmer sandstone surfaces with gold accents and softer contrast.",
    preview: {
      dark: {
        shell: "#2b2417",
        panel: "#3a3020",
        border: "#7c6640",
        accent: "#f1cc6a",
        text: "#fff7e8",
        muted: "#cfbb93",
      },
      light: {
        shell: "#faf5e7",
        panel: "#fffdfa",
        border: "#e1d3aa",
        accent: "#cda942",
        text: "#43361a",
        muted: "#91815a",
      },
    },
  },
];

const SOCIAL_LINKS: SocialLink[] = [
  { label: "GitHub", url: "https://github.com/Eul45", icon: "github" },
  {
    label: "LinkedIn",
    url: "https://www.linkedin.com/in/eyuel-engida-77155a317",
    icon: "linkedin",
  },
  { label: "Telegram", url: "https://t.me/Eul_zzz", icon: "telegram" },
];

const MORE_APPS: DeveloperApp[] = [
  {
    name: "Omni-search",
    url: "https://apps.microsoft.com/detail/9N7FQ8KPLRJ2?hl=en-us&gl=US&ocid=pdpshare",
    blurb: "Fast Windows search built for a compact desktop workflow.",
  },
  {
    name: "EyuX AI - workspace",
    url: "https://apps.microsoft.com/detail/9NX5DBW6NHW1?hl=en-us&gl=US&ocid=pdpshare",
    blurb: "An AI workspace focused on practical desktop productivity.",
  },
  {
    name: "ZenCapture",
    url: "https://apps.microsoft.com/detail/9NVW8TKD5R33?hl=en-us&gl=US&ocid=pdpshare",
    blurb: "A lightweight capture tool for daily ideas with screenshots.",
  },
];

const DONATE_URL = "https://github.com/sponsors/Eul45";
const IS_DEV_RUNTIME = window.location.hostname === "localhost";

function buildThemePreviewStyle(preview: ThemePreviewTone): CSSProperties {
  return {
    "--preview-shell": preview.shell,
    "--preview-panel": preview.panel,
    "--preview-border": preview.border,
    "--preview-accent": preview.accent,
    "--preview-text": preview.text,
    "--preview-muted": preview.muted,
  } as CSSProperties;
}

function themePresetLabel(presetId: ThemePresetId) {
  return (
    THEME_PRESETS.find((preset) => preset.id === presetId)?.label ??
    THEME_PRESETS[0]?.label ??
    "Win Slate"
  );
}

function formatTimestamp(timestamp: string) {
  const normalized = new Date(timestamp.replace(" ", "T") + "Z");
  if (Number.isNaN(normalized.getTime())) {
    return timestamp;
  }

  return normalized.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

function typeLabel(contentType: ClipSummary["contentType"]) {
  switch (contentType) {
    case "image":
      return "IMG";
    case "url":
      return "URL";
    default:
      return "TXT";
  }
}

function formatBytes(byteSize: number) {
  if (byteSize < 1024) {
    return `${byteSize} B`;
  }

  if (byteSize < 1024 * 1024) {
    return `${(byteSize / 1024).toFixed(1)} KB`;
  }

  return `${(byteSize / (1024 * 1024)).toFixed(1)} MB`;
}

function buildExportFileName(detail: ClipDetail) {
  const stamp = detail.createdAt.replace(/[: ]/g, "-");
  const baseName =
    detail.contentType === "image"
      ? "omniclip-image"
      : detail.contentType === "url"
        ? "omniclip-link"
        : "omniclip-text";
  const extension = detail.contentType === "image" ? "png" : "txt";

  return `${baseName}-${stamp}.${extension}`;
}

function buildHistoryArchiveFileName() {
  const now = new Date();
  const stamp = [
    now.getFullYear(),
    `${now.getMonth() + 1}`.padStart(2, "0"),
    `${now.getDate()}`.padStart(2, "0"),
    `${now.getHours()}`.padStart(2, "0"),
    `${now.getMinutes()}`.padStart(2, "0"),
    `${now.getSeconds()}`.padStart(2, "0"),
  ].join("-");

  return `omniclip-history-backup-${stamp}.json`;
}

const PREVIEW_META_VISIBILITY_KEY = "omniclip.previewMetaVisible";
const CLIP_FILTER_KEY = "omniclip.clipFilter";
const THEME_MODE_KEY = "omniclip.themeMode";
const THEME_PRESET_KEY = "omniclip.themePreset";
const RICH_TEXT_PREVIEW_ALLOWED_TAGS = new Set([
  "a",
  "b",
  "blockquote",
  "br",
  "code",
  "div",
  "em",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "hr",
  "i",
  "li",
  "mark",
  "ol",
  "p",
  "pre",
  "s",
  "span",
  "strong",
  "sub",
  "sup",
  "table",
  "tbody",
  "td",
  "th",
  "thead",
  "tr",
  "u",
  "ul",
]);

function isClipFilter(value: string): value is ClipFilter {
  return CLIP_FILTER_OPTIONS.some((option) => option.value === value);
}

function readClipFilterPreference() {
  try {
    const savedFilter = window.localStorage.getItem(CLIP_FILTER_KEY);
    return savedFilter && isClipFilter(savedFilter) ? savedFilter : "all";
  } catch {
    return "all";
  }
}

function saveClipFilterPreference(filter: ClipFilter) {
  try {
    window.localStorage.setItem(CLIP_FILTER_KEY, filter);
  } catch {
    // Filtering still works if localStorage is unavailable.
  }
}

function isThemePresetId(value: string): value is ThemePresetId {
  return THEME_PRESET_IDS.includes(value as ThemePresetId);
}

function readThemeModePreference() {
  try {
    return window.localStorage.getItem(THEME_MODE_KEY) === "dark";
  } catch {
    return DEFAULT_SETTINGS.darkModeEnabled;
  }
}

function readThemePresetPreference() {
  try {
    const savedPreset = window.localStorage.getItem(THEME_PRESET_KEY);
    return savedPreset && isThemePresetId(savedPreset)
      ? savedPreset
      : DEFAULT_SETTINGS.themePreset;
  } catch {
    return DEFAULT_SETTINGS.themePreset;
  }
}

function saveThemePreferences(
  darkModeEnabled: boolean,
  themePreset: ThemePresetId,
) {
  try {
    window.localStorage.setItem(
      THEME_MODE_KEY,
      darkModeEnabled ? "dark" : "light",
    );
    window.localStorage.setItem(THEME_PRESET_KEY, themePreset);
  } catch {
    // Theme still works if localStorage is unavailable.
  }
}

function readPreviewMetaPreference() {
  try {
    return window.localStorage.getItem(PREVIEW_META_VISIBILITY_KEY) === "true";
  } catch {
    return false;
  }
}

function savePreviewMetaPreference(isVisible: boolean) {
  try {
    window.localStorage.setItem(
      PREVIEW_META_VISIBILITY_KEY,
      isVisible ? "true" : "false",
    );
  } catch {
    // Clipboard preview still works if localStorage is unavailable.
  }
}

function buildRichTextPreviewHtml(html: string | null) {
  if (!html) {
    return "";
  }

  try {
    const normalizedHtml = extractClipboardHtmlFragment(html);
    if (!normalizedHtml) {
      return "";
    }

    const parser = new DOMParser();
    const documentFragment = parser.parseFromString(normalizedHtml, "text/html");
    const elements = Array.from(documentFragment.body.querySelectorAll("*"));
    if (elements.length === 0) {
      return "";
    }

    elements.forEach((element) => {
      const tagName = element.tagName.toLowerCase();
      if (!RICH_TEXT_PREVIEW_ALLOWED_TAGS.has(tagName)) {
        element.replaceWith(...Array.from(element.childNodes));
        return;
      }

      Array.from(element.attributes).forEach((attribute) => {
        const attributeName = attribute.name.toLowerCase();
        if (attributeName.startsWith("on")) {
          element.removeAttribute(attribute.name);
          return;
        }

        if (tagName === "a" && attributeName === "href") {
          const href = attribute.value.trim();
          if (!/^(https?:|mailto:|ftp:)/i.test(href)) {
            element.removeAttribute(attribute.name);
            return;
          }

          element.setAttribute("target", "_blank");
          element.setAttribute("rel", "noreferrer noopener");
          return;
        }

        if (
          (tagName === "td" || tagName === "th") &&
          (attributeName === "colspan" || attributeName === "rowspan")
        ) {
          const numericValue = Number(attribute.value);
          if (Number.isInteger(numericValue) && numericValue > 0 && numericValue <= 12) {
            return;
          }
        }

        element.removeAttribute(attribute.name);
      });
    });

    return documentFragment.body.innerHTML.trim();
  } catch {
    return "";
  }
}

function extractClipboardHtmlFragment(html: string) {
  const trimmed = html.trim();
  if (!trimmed) {
    return "";
  }

  const startFragmentOffset = extractClipboardHtmlOffset(
    trimmed,
    "StartFragment:",
  );
  const endFragmentOffset = extractClipboardHtmlOffset(trimmed, "EndFragment:");
  if (
    startFragmentOffset !== null &&
    endFragmentOffset !== null &&
    startFragmentOffset < endFragmentOffset &&
    endFragmentOffset <= trimmed.length
  ) {
    return trimmed.slice(startFragmentOffset, endFragmentOffset).trim();
  }

  const markerStart = "<!--StartFragment-->";
  const markerEnd = "<!--EndFragment-->";
  const startMarkerIndex = trimmed.indexOf(markerStart);
  if (startMarkerIndex >= 0) {
    const afterStart = startMarkerIndex + markerStart.length;
    const endMarkerIndex = trimmed.indexOf(markerEnd, afterStart);
    if (endMarkerIndex > afterStart) {
      return trimmed.slice(afterStart, endMarkerIndex).trim();
    }
  }

  return trimmed;
}

function extractClipboardHtmlOffset(html: string, key: string) {
  const keyIndex = html.indexOf(key);
  if (keyIndex < 0) {
    return null;
  }

  const digits = html
    .slice(keyIndex + key.length)
    .match(/^\d+/)?.[0];

  return digits ? Number(digits) : null;
}

function IconGlyph({
  kind,
}: {
  kind:
  | "github"
  | "linkedin"
  | "telegram"
  | "store"
  | "eye"
  | "eyeOff"
  | "save"
  | "delete"
  | "external"
  | "info"
  | "coffee";
}) {
  switch (kind) {
    case "github":
      return (
        <svg viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">
          <path d="M8 1.5a6.5 6.5 0 0 0-2.06 12.67c.33.06.45-.14.45-.32v-1.13c-1.82.39-2.2-.77-2.2-.77-.3-.74-.72-.94-.72-.94-.59-.4.05-.39.05-.39.65.05 1 .67 1 .67.58.98 1.52.7 1.89.53.06-.42.23-.7.41-.86-1.45-.17-2.98-.72-2.98-3.21 0-.71.25-1.28.67-1.73-.07-.17-.29-.82.06-1.7 0 0 .54-.17 1.77.66a6.15 6.15 0 0 1 3.22 0c1.23-.83 1.77-.66 1.77-.66.35.88.13 1.53.06 1.7.42.45.67 1.02.67 1.73 0 2.5-1.54 3.04-3 3.2.24.2.45.58.45 1.18v1.75c0 .18.12.38.46.31A6.5 6.5 0 0 0 8 1.5Z" />
        </svg>
      );
    case "linkedin":
      return (
        <svg viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">
          <path d="M3.1 5.8H1.4V14h1.7V5.8Zm.1-2.5A1 1 0 1 0 1.2 3.3a1 1 0 0 0 2 0Zm2.2 2.5H7v1.1h.03c.23-.43.8-1.32 1.97-1.32 2.1 0 2.5 1.38 2.5 3.18V14H9.8v-4.7c0-1.12-.02-2.57-1.56-2.57-1.57 0-1.82 1.23-1.82 2.49V14H5.4V5.8Z" />
        </svg>
      );
    case "telegram":
      return (
        <svg viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">
          <path d="m14.5 2.1-2.1 10.22c-.16.72-.57.9-1.16.56l-3.2-2.35-1.54 1.48c-.17.17-.31.31-.64.31l.23-3.27L11.96 3.8c.25-.22-.05-.35-.38-.13L4.32 8.25 1.2 7.28c-.68-.22-.7-.68.14-1l12.16-4.69c.56-.2 1.05.13.87.5Z" />
        </svg>
      );
    case "store":
      return (
        <svg viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">
          <path d="M5.1 4.2a2.9 2.9 0 0 1 5.8 0h1.4c.66 0 1.2.54 1.2 1.2v7.2c0 .66-.54 1.2-1.2 1.2H3.7c-.66 0-1.2-.54-1.2-1.2V5.4c0-.66.54-1.2 1.2-1.2h1.4Zm1.1 0h3.6a1.8 1.8 0 0 0-3.6 0ZM6.2 6v1.1a.8.8 0 1 0 1.1 0V6h1.4v1.1a.8.8 0 1 0 1.1 0V6h2.5v6.7H3.7V6h2.5Z" />
        </svg>
      );
    case "eye":
      return (
        <svg
          viewBox="0 0 16 16"
          aria-hidden="true"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M1.8 8s2.2-3.5 6.2-3.5 6.2 3.5 6.2 3.5-2.2 3.5-6.2 3.5S1.8 8 1.8 8Z" />
          <circle cx="8" cy="8" r="2.1" />
        </svg>
      );
    case "eyeOff":
      return (
        <svg
          viewBox="0 0 16 16"
          aria-hidden="true"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M2.3 2.3 13.7 13.7" />
          <path d="M6.3 4.8A6.96 6.96 0 0 1 8 4.5c4 0 6.2 3.5 6.2 3.5a11.86 11.86 0 0 1-2.18 2.47" />
          <path d="M9.8 10.1A2.1 2.1 0 0 1 5.9 6.2" />
          <path d="M4.2 5.3A11.73 11.73 0 0 0 1.8 8s2.2 3.5 6.2 3.5c.63 0 1.22-.09 1.76-.24" />
        </svg>
      );
    case "coffee":
      return (
        <svg viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">
          <path d="M8 13.4 3.56 8.98A2.95 2.95 0 0 1 7.73 4.8L8 5.07l.27-.27a2.95 2.95 0 1 1 4.17 4.17L8 13.4Z" />
        </svg>
      );
    case "external":
      return (
        <svg
          viewBox="0 0 16 16"
          aria-hidden="true"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M9.5 2.5h4v4" />
          <path d="m13.5 2.5-6.1 6.1" />
          <path d="M7 4.5H3.7a1.2 1.2 0 0 0-1.2 1.2v6.6a1.2 1.2 0 0 0 1.2 1.2h6.6a1.2 1.2 0 0 0 1.2-1.2V9" />
        </svg>
      );
    case "info":
      return (
        <svg
          viewBox="0 0 16 16"
          aria-hidden="true"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <circle cx="8" cy="8" r="5.7" />
          <path d="M8 7.4v3.4" />
          <path d="M8 5.2h.01" />
        </svg>
      );
    case "delete":
      return (
        <svg
          viewBox="0 0 16 16"
          aria-hidden="true"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M3.5 4.5h9" />
          <path d="M6.3 2.5h3.4" />
          <path d="M5 4.5v8.2a.8.8 0 0 0 .8.8h4.4a.8.8 0 0 0 .8-.8V4.5" />
          <path d="M6.7 6.5v4.7" />
          <path d="M9.3 6.5v4.7" />
        </svg>
      );
    default:
      return (
        <svg
          viewBox="0 0 16 16"
          aria-hidden="true"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M8 2.5v7.2" />
          <path d="m5.1 7 2.9 2.9L10.9 7" />
          <path d="M3 12.5h10" />
        </svg>
      );
  }
}

function App() {
  const listScrollRef = useRef<HTMLDivElement | null>(null);
  const detailScrollRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const unlockPasswordInputRef = useRef<HTMLInputElement | null>(null);
  const longPressTimerRef = useRef<number | null>(null);
  const scheduledReloadRef = useRef<number | null>(null);
  const suppressNextRowClickRef = useRef(false);
  const [activeTab, setActiveTab] = useState<AppTab>("history");
  const [search, setSearch] = useState("");
  const [clipFilter, setClipFilter] = useState<ClipFilter>(
    readClipFilterPreference,
  );
  const [clipLoadLimit, setClipLoadLimit] = useState(INITIAL_CLIP_LOAD_LIMIT);
  const [clips, setClips] = useState<ClipSummary[]>([]);
  const [status, setStatus] = useState<BackendStatus | null>(null);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [detail, setDetail] = useState<ClipDetail | null>(null);
  const [error, setError] = useState("");
  const [actionMessage, setActionMessage] = useState("");
  const [isLoading, setIsLoading] = useState(true);
  const [isRefreshingHistory, setIsRefreshingHistory] = useState(false);
  const [isRestoring, setIsRestoring] = useState(false);
  const [isPasting, setIsPasting] = useState(false);
  const [isExportingClip, setIsExportingClip] = useState(false);
  const [isExportingHistory, setIsExportingHistory] = useState(false);
  const [isImportingHistory, setIsImportingHistory] = useState(false);
  const [isDeletingClip, setIsDeletingClip] = useState(false);
  const [isClearingHistory, setIsClearingHistory] = useState(false);
  const [favoriteBusyId, setFavoriteBusyId] = useState<number | null>(null);
  const [lockBusyId, setLockBusyId] = useState<number | null>(null);
  const [unlockDialogClipId, setUnlockDialogClipId] = useState<number | null>(null);
  const [unlockPassword, setUnlockPassword] = useState("");
  const [isUnlockingClip, setIsUnlockingClip] = useState(false);
  const [isLoadingMore, setIsLoadingMore] = useState(false);
  const [reloadToken, setReloadToken] = useState(0);
  const [desktopSettings, setDesktopSettings] =
    useState<DesktopSettings>({
      ...DEFAULT_SETTINGS,
      darkModeEnabled: readThemeModePreference(),
      themePreset: readThemePresetPreference(),
    });
  const [settingsDraft, setSettingsDraft] =
    useState<DesktopSettings>({
      ...DEFAULT_SETTINGS,
      darkModeEnabled: readThemeModePreference(),
      themePreset: readThemePresetPreference(),
    });
  const [isSavingSettings, setIsSavingSettings] = useState(false);
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  const [newMasterPassword, setNewMasterPassword] = useState("");
  const [confirmMasterPassword, setConfirmMasterPassword] = useState("");
  const [appVersion, setAppVersion] = useState("Loading...");
  const [isPreviewMetaVisible, setIsPreviewMetaVisible] = useState(
    readPreviewMetaPreference,
  );
  const [isImagePreviewOpen, setIsImagePreviewOpen] = useState(false);
  const [isSelectionMode, setIsSelectionMode] = useState(false);
  const [selectedClipIds, setSelectedClipIds] = useState<Set<number>>(
    () => new Set(),
  );
  const [isBulkActionBusy, setIsBulkActionBusy] = useState(false);
  const [isBulkUnlockDialogOpen, setIsBulkUnlockDialogOpen] = useState(false);
  const [bulkUnlockPassword, setBulkUnlockPassword] = useState("");
  const [isWindowVisible, setIsWindowVisible] = useState(true);
  const deferredSearch = useDeferredValue(search);
  const visibleClips =
    clipFilter === "all"
      ? clips
      : clipFilter === "notFavorites"
        ? clips.filter((clip) => !clip.isFavorite)
        : clipFilter === "favorites"
          ? clips.filter((clip) => clip.isFavorite)
          : clips.filter((clip) => clip.contentType === clipFilter);
  const selectedIndex = visibleClips.findIndex((clip) => clip.id === selectedId);
  const selectedSummary = selectedIndex >= 0 ? visibleClips[selectedIndex] : null;
  const bulkSelectedClips = visibleClips.filter((clip) =>
    selectedClipIds.has(clip.id),
  );
  const bulkSelectedCount = bulkSelectedClips.length;
  const bulkSelectedLockedClips = bulkSelectedClips.filter((clip) => clip.isLocked);
  const bulkSelectedUnlockedClips = bulkSelectedClips.filter(
    (clip) => !clip.isLocked,
  );
  const areBulkSelectedAllFavorite =
    bulkSelectedCount > 0 && bulkSelectedClips.every((clip) => clip.isFavorite);
  const unlockDialogClip =
    unlockDialogClipId === null
      ? null
      : clips.find((clip) => clip.id === unlockDialogClipId) ??
      (detail?.id === unlockDialogClipId
        ? {
          id: detail.id,
          contentType: detail.contentType,
          textPreview: detail.textPreview,
          isFavorite: detail.isFavorite,
          isLocked: detail.isLocked,
          createdAt: detail.createdAt,
        }
        : null);
  const actionBusy = isRestoring || isPasting;
  const richTextPreviewHtml = detail?.isLocked
    ? ""
    : buildRichTextPreviewHtml(detail?.richTextHtml ?? null);
  const settingsDirty =
    settingsDraft.backgroundModeEnabled !== desktopSettings.backgroundModeEnabled ||
    settingsDraft.shortcut.trim() !== desktopSettings.shortcut ||
    settingsDraft.darkModeEnabled !== desktopSettings.darkModeEnabled ||
    settingsDraft.themePreset !== desktopSettings.themePreset ||
    settingsDraft.launchOnStartupEnabled !== desktopSettings.launchOnStartupEnabled ||
    settingsDraft.sensitiveClipsEnabled !== desktopSettings.sensitiveClipsEnabled ||
    settingsDraft.autoLockSensitiveClips !== desktopSettings.autoLockSensitiveClips ||
    settingsDraft.clipExpiryEnabled !== desktopSettings.clipExpiryEnabled ||
    settingsDraft.clipExpiryDays !== desktopSettings.clipExpiryDays ||
    newMasterPassword.trim().length > 0 ||
    confirmMasterPassword.trim().length > 0;
  const activeThemeMode =
    settingsLoaded ? settingsDraft.darkModeEnabled : desktopSettings.darkModeEnabled;
  const activeThemePreset =
    settingsLoaded ? settingsDraft.themePreset : desktopSettings.themePreset;
  const hasMoreClips = deferredSearch.trim()
    ? clips.length === clipLoadLimit
    : status
      ? clips.length < status.totalClips
      : clips.length === clipLoadLimit;
  const shownCountLabel =
    !deferredSearch.trim() && clipFilter === "all" && status
      ? `${visibleClips.length} of ${status.totalClips} shown`
      : `${visibleClips.length} shown`;

  const clearLongPressTimer = () => {
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current);
      longPressTimerRef.current = null;
    }
  };

  const clearScheduledReload = () => {
    if (scheduledReloadRef.current !== null) {
      window.clearTimeout(scheduledReloadRef.current);
      scheduledReloadRef.current = null;
    }
  };

  const requestReload = (delay = 0) => {
    clearScheduledReload();
    if (delay <= 0) {
      setReloadToken((value) => value + 1);
      return;
    }

    scheduledReloadRef.current = window.setTimeout(() => {
      scheduledReloadRef.current = null;
      setReloadToken((value) => value + 1);
    }, delay);
  };

  const loadMoreClips = () => {
    if (isLoadingMore) {
      return;
    }

    setIsLoadingMore(true);
    setClipLoadLimit((current) => current + CLIP_LOAD_STEP);
  };

  const togglePreviewMeta = () => {
    setIsPreviewMetaVisible((current) => {
      const next = !current;
      savePreviewMetaPreference(next);
      return next;
    });
  };

  const exitSelectionMode = () => {
    clearLongPressTimer();
    setIsSelectionMode(false);
    setSelectedClipIds(new Set());
    setIsBulkUnlockDialogOpen(false);
    setBulkUnlockPassword("");
  };

  const toggleClipSelection = (clipId: number) => {
    setSelectedClipIds((current) => {
      const next = new Set(current);
      if (next.has(clipId)) {
        next.delete(clipId);
      } else {
        next.add(clipId);
      }
      return next;
    });
  };

  const enterSelectionMode = (clipId: number) => {
    setIsSelectionMode(true);
    setSelectedId(clipId);
    setSelectedClipIds((current) => {
      const next = new Set(current);
      next.add(clipId);
      return next;
    });
  };

  const startRowLongPress = (clipId: number, event: ReactPointerEvent) => {
    if (event.pointerType === "mouse" && event.button !== 0) {
      return;
    }

    clearLongPressTimer();
    longPressTimerRef.current = window.setTimeout(() => {
      suppressNextRowClickRef.current = true;
      enterSelectionMode(clipId);
      longPressTimerRef.current = null;
    }, 520);
  };

  const handleRowClick = (clipId: number) => {
    if (suppressNextRowClickRef.current) {
      suppressNextRowClickRef.current = false;
      return;
    }

    if (isSelectionMode) {
      toggleClipSelection(clipId);
      setSelectedId(clipId);
      return;
    }

    setSelectedId(clipId);
  };

  const selectAllVisibleClips = () => {
    setIsSelectionMode(true);
    setSelectedClipIds(new Set(visibleClips.map((clip) => clip.id)));
  };

  const copyClip = async (clipId: number) => {
    if (actionBusy) {
      return;
    }

    setIsRestoring(true);
    try {
      const message = await invoke<string>("activate_clip", { id: clipId });
      setActionMessage(message);
      setError("");
      setSelectedId(clipId);
      requestReload();
    } catch (restoreError) {
      setError(
        restoreError instanceof Error ? restoreError.message : String(restoreError),
      );
    } finally {
      setIsRestoring(false);
    }
  };

  const pasteClip = async (clipId: number) => {
    if (actionBusy) {
      return;
    }

    setIsPasting(true);
    try {
      const message = await invoke<string>("paste_clip", { id: clipId });
      setActionMessage(message);
      setError("");
      setSelectedId(clipId);
      requestReload();
    } catch (pasteError) {
      setError(
        pasteError instanceof Error ? pasteError.message : String(pasteError),
      );
    } finally {
      setIsPasting(false);
    }
  };

  const toggleFavorite = async (clip: { id: number; isFavorite: boolean }) => {
    const nextFavorite = !clip.isFavorite;
    setFavoriteBusyId(clip.id);

    try {
      await invoke("set_favorite", {
        id: clip.id,
        isFavorite: nextFavorite,
      });
      setActionMessage(nextFavorite ? "Clip starred." : "Clip unstarred.");
      setError("");
      requestReload();
    } catch (favoriteError) {
      setError(
        favoriteError instanceof Error ? favoriteError.message : String(favoriteError),
      );
    } finally {
      setFavoriteBusyId(null);
    }
  };

  const openUnlockDialog = (clipId: number) => {
    setSelectedId(clipId);
    setUnlockDialogClipId(clipId);
    setUnlockPassword("");
    setError("");
  };

  const closeUnlockDialog = () => {
    if (isUnlockingClip) {
      return;
    }

    setUnlockDialogClipId(null);
    setUnlockPassword("");
  };

  const toggleClipLock = async (clip: { id: number; isLocked: boolean }) => {
    if (clip.isLocked) {
      openUnlockDialog(clip.id);
      return;
    }

    setLockBusyId(clip.id);
    try {
      const message = await invoke<string>("set_clip_lock", {
        id: clip.id,
        isLocked: true,
        password: null,
      });
      setActionMessage(message);
      setError("");
      requestReload();
    } catch (lockError) {
      setError(lockError instanceof Error ? lockError.message : String(lockError));
    } finally {
      setLockBusyId(null);
    }
  };

  const unlockClip = async () => {
    if (unlockDialogClipId === null) {
      return;
    }

    if (!unlockPassword.trim()) {
      setError("Enter the master password to unlock this clip.");
      return;
    }

    setIsUnlockingClip(true);
    try {
      const message = await invoke<string>("set_clip_lock", {
        id: unlockDialogClipId,
        isLocked: false,
        password: unlockPassword,
      });
      setActionMessage(message);
      setError("");
      setUnlockDialogClipId(null);
      setUnlockPassword("");
      requestReload();
    } catch (unlockError) {
      setError(unlockError instanceof Error ? unlockError.message : String(unlockError));
    } finally {
      setIsUnlockingClip(false);
    }
  };

  const bulkSetFavorite = async () => {
    if (bulkSelectedCount === 0 || isBulkActionBusy) {
      return;
    }

    const nextFavorite = !areBulkSelectedAllFavorite;
    const targetClips = bulkSelectedClips;
    setIsBulkActionBusy(true);

    try {
      await Promise.all(
        targetClips.map((clip) =>
          invoke("set_favorite", {
            id: clip.id,
            isFavorite: nextFavorite,
          }),
        ),
      );
      setActionMessage(
        nextFavorite
          ? `${targetClips.length} clips starred.`
          : `${targetClips.length} clips unstarred.`,
      );
      setError("");
      requestReload();
    } catch (favoriteError) {
      setError(
        favoriteError instanceof Error ? favoriteError.message : String(favoriteError),
      );
    } finally {
      setIsBulkActionBusy(false);
    }
  };

  const bulkLockUnlockedClips = async () => {
    if (bulkSelectedUnlockedClips.length === 0 || isBulkActionBusy) {
      return;
    }

    const targetClips = bulkSelectedUnlockedClips;
    setIsBulkActionBusy(true);

    try {
      await Promise.all(
        targetClips.map((clip) =>
          invoke("set_clip_lock", {
            id: clip.id,
            isLocked: true,
            password: null,
          }),
        ),
      );
      setActionMessage(`${targetClips.length} clips locked.`);
      setError("");
      requestReload();
    } catch (lockError) {
      setError(lockError instanceof Error ? lockError.message : String(lockError));
    } finally {
      setIsBulkActionBusy(false);
    }
  };

  const openBulkUnlockDialog = () => {
    if (bulkSelectedLockedClips.length === 0 || isBulkActionBusy) {
      return;
    }

    setBulkUnlockPassword("");
    setIsBulkUnlockDialogOpen(true);
    setError("");
  };

  const bulkUnlockLockedClips = async () => {
    if (bulkSelectedLockedClips.length === 0 || isBulkActionBusy) {
      return;
    }

    if (!bulkUnlockPassword.trim()) {
      setError("Enter the master password to unlock the selected clips.");
      return;
    }

    const targetClips = bulkSelectedLockedClips;
    setIsBulkActionBusy(true);

    try {
      await Promise.all(
        targetClips.map((clip) =>
          invoke("set_clip_lock", {
            id: clip.id,
            isLocked: false,
            password: bulkUnlockPassword,
          }),
        ),
      );
      setActionMessage(`${targetClips.length} clips unlocked.`);
      setError("");
      setIsBulkUnlockDialogOpen(false);
      setBulkUnlockPassword("");
      requestReload();
    } catch (unlockError) {
      setError(unlockError instanceof Error ? unlockError.message : String(unlockError));
    } finally {
      setIsBulkActionBusy(false);
    }
  };

  const bulkDeleteSelectedClips = async () => {
    if (bulkSelectedCount === 0 || isBulkActionBusy) {
      return;
    }

    const targetClips = bulkSelectedClips;
    let confirmed = false;
    try {
      confirmed = await ask(`Delete ${targetClips.length} selected clips?`, {
        title: "Delete Selected Clips",
        kind: "warning",
        okLabel: "Delete",
        cancelLabel: "Cancel",
      });
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!confirmed) {
      return;
    }

    setIsBulkActionBusy(true);

    try {
      await Promise.all(
        targetClips.map((clip) => invoke("delete_clip", { id: clip.id })),
      );
      setActionMessage(`${targetClips.length} clips deleted.`);
      setError("");
      if (selectedId !== null && targetClips.some((clip) => clip.id === selectedId)) {
        setSelectedId(null);
        setDetail(null);
      }
      exitSelectionMode();
      requestReload();
    } catch (deleteError) {
      setError(deleteError instanceof Error ? deleteError.message : String(deleteError));
    } finally {
      setIsBulkActionBusy(false);
    }
  };

  const refreshHistory = async () => {
    setIsRefreshingHistory(true);

    try {
      const result = await invoke<HistoryRefreshResult>("refresh_windows_history");
      setActionMessage(result.historyStatus);
      setError("");
      requestReload();
    } catch (refreshError) {
      setError(
        refreshError instanceof Error ? refreshError.message : String(refreshError),
      );
    } finally {
      setIsRefreshingHistory(false);
    }
  };

  const loadDesktopSettings = async () => {
    try {
      const savedSettings = await invoke<DesktopSettings>("get_desktop_settings");
      saveThemePreferences(
        savedSettings.darkModeEnabled,
        savedSettings.themePreset,
      );
      setDesktopSettings(savedSettings);
      setSettingsDraft(savedSettings);
      setNewMasterPassword("");
      setConfirmMasterPassword("");
      setError("");
    } catch (settingsError) {
      setError(
        settingsError instanceof Error
          ? settingsError.message
          : String(settingsError),
      );
    } finally {
      setSettingsLoaded(true);
    }
  };

  const saveDesktopSettings = async () => {
    const trimmedMasterPassword = newMasterPassword.trim();
    const trimmedMasterPasswordConfirm = confirmMasterPassword.trim();

    if (trimmedMasterPassword || trimmedMasterPasswordConfirm) {
      if (trimmedMasterPassword.length < 4) {
        setError("Use a master password with at least 4 characters.");
        return;
      }

      if (trimmedMasterPassword !== trimmedMasterPasswordConfirm) {
        setError("The new master password and confirmation do not match.");
        return;
      }
    }

    if (
      settingsDraft.sensitiveClipsEnabled &&
      !settingsDraft.hasMasterPassword &&
      !trimmedMasterPassword
    ) {
      setError("Set a master password before enabling sensitive clip protection.");
      return;
    }

    setIsSavingSettings(true);

    try {
      const savedSettings = await invoke<DesktopSettings>("update_desktop_settings", {
        backgroundModeEnabled: settingsDraft.backgroundModeEnabled,
        shortcut: settingsDraft.shortcut.trim(),
        darkModeEnabled: settingsDraft.darkModeEnabled,
        themePreset: settingsDraft.themePreset,
        launchOnStartupEnabled: settingsDraft.launchOnStartupEnabled,
        sensitiveClipsEnabled: settingsDraft.sensitiveClipsEnabled,
        autoLockSensitiveClips: settingsDraft.autoLockSensitiveClips,
        masterPassword: trimmedMasterPassword || null,
        clipExpiryEnabled: settingsDraft.clipExpiryEnabled,
        clipExpiryDays: settingsDraft.clipExpiryDays,
      });

      saveThemePreferences(
        savedSettings.darkModeEnabled,
        savedSettings.themePreset,
      );
      setDesktopSettings(savedSettings);
      setSettingsDraft(savedSettings);
      setNewMasterPassword("");
      setConfirmMasterPassword("");
      setActionMessage("OmniClip settings saved.");
      setError("");
      requestReload();
    } catch (settingsError) {
      setError(
        settingsError instanceof Error
          ? settingsError.message
          : String(settingsError),
      );
    } finally {
      setIsSavingSettings(false);
    }
  };

  const copyTextValue = async (text: string) => {
    try {
      const message = await invoke<string>("copy_text_value", { text });
      setActionMessage(message);
      setError("");
      requestReload();
    } catch (copyError) {
      setError(copyError instanceof Error ? copyError.message : String(copyError));
    }
  };

  const clearHistory = async () => {
    let confirmed = false;
    try {
      confirmed = await ask(
        "This clears OmniClip history and also resets the current Windows clipboard when available. Do you want to continue?",
        {
          title: "Clear Clipboard History",
          kind: "warning",
          okLabel: "Clear",
          cancelLabel: "Cancel",
        },
      );
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!confirmed) {
      return;
    }

    setIsClearingHistory(true);

    try {
      const message = await invoke<string>("clear_clip_history");
      setActionMessage(message);
      setError("");
      setSearch("");
      setSelectedId(null);
      setDetail(null);
      requestReload();
    } catch (clearError) {
      setError(clearError instanceof Error ? clearError.message : String(clearError));
    } finally {
      setIsClearingHistory(false);
    }
  };

  const saveSelectedClip = async () => {
    if (!detail) {
      return;
    }

    let destinationPath: string | null = null;
    try {
      destinationPath = await save({
        title: detail.contentType === "image" ? "Save Image Clip" : "Save Clip",
        defaultPath: buildExportFileName(detail),
        filters: [
          detail.contentType === "image"
            ? { name: "PNG Image", extensions: ["png"] }
            : { name: "Text File", extensions: ["txt"] },
        ],
      });
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!destinationPath) {
      return;
    }

    setIsExportingClip(true);

    try {
      const savedPath = await invoke<string>("export_clip", {
        id: detail.id,
        destinationPath,
      });
      await revealItemInDir(savedPath);
      setActionMessage(
        detail.contentType === "image"
          ? "Image saved and shown in Explorer."
          : "Clip saved and shown in Explorer.",
      );
      setError("");
    } catch (exportError) {
      setError(exportError instanceof Error ? exportError.message : String(exportError));
    } finally {
      setIsExportingClip(false);
    }
  };

  const exportHistoryArchive = async () => {
    let destinationPath: string | null = null;
    try {
      destinationPath = await save({
        title: "Export OmniClip History",
        defaultPath: buildHistoryArchiveFileName(),
        filters: [{ name: "OmniClip Backup", extensions: ["json"] }],
      });
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!destinationPath) {
      return;
    }

    setIsExportingHistory(true);

    try {
      const result = await invoke<HistoryArchiveExportResult>("export_history_archive", {
        destinationPath,
      });
      await revealItemInDir(result.destinationPath);
      setActionMessage(result.message);
      setError("");
    } catch (exportError) {
      setError(exportError instanceof Error ? exportError.message : String(exportError));
    } finally {
      setIsExportingHistory(false);
    }
  };

  const importHistoryArchive = async () => {
    let sourcePath: string | string[] | null = null;
    try {
      sourcePath = await open({
        title: "Import OmniClip History",
        multiple: false,
        directory: false,
        filters: [{ name: "OmniClip Backup", extensions: ["json"] }],
      });
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!sourcePath || Array.isArray(sourcePath)) {
      return;
    }

    let confirmed = false;
    try {
      confirmed = await ask(
        status && status.totalClips > 0
          ? "Importing a backup keeps your current clips and merges the backup into the top of history. Continue?"
          : "Import this OmniClip backup file into the current app?",
        {
          title: "Import Clipboard History",
          kind: "warning",
          okLabel: "Import",
          cancelLabel: "Cancel",
        },
      );
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!confirmed) {
      return;
    }

    setIsImportingHistory(true);

    try {
      const result = await invoke<HistoryArchiveImportResult>("import_history_archive", {
        sourcePath,
      });
      setActionMessage(result.message);
      setError("");
      setSearch("");
      setSelectedId(null);
      setDetail(null);
      requestReload();
    } catch (importError) {
      setError(importError instanceof Error ? importError.message : String(importError));
    } finally {
      setIsImportingHistory(false);
    }
  };

  const deleteSelectedClip = async () => {
    if (!detail) {
      return;
    }

    let confirmed = false;
    try {
      confirmed = await ask("Delete this clip from OmniClip history?", {
        title: "Delete Clip",
        kind: "warning",
        okLabel: "Delete",
        cancelLabel: "Cancel",
      });
    } catch (dialogError) {
      setError(dialogError instanceof Error ? dialogError.message : String(dialogError));
      return;
    }

    if (!confirmed) {
      return;
    }

    setIsDeletingClip(true);

    try {
      const message = await invoke<string>("delete_clip", { id: detail.id });
      setActionMessage(message);
      setError("");
      setSelectedId(null);
      setDetail(null);
      requestReload();
    } catch (deleteError) {
      setError(deleteError instanceof Error ? deleteError.message : String(deleteError));
    } finally {
      setIsDeletingClip(false);
    }
  };

  const openExternalLink = async (url: string) => {
    try {
      await openUrl(url);
      setError("");
    } catch (openError) {
      setError(openError instanceof Error ? openError.message : String(openError));
    }
  };

  useEffect(() => {
    void loadDesktopSettings();
  }, []);

  useEffect(() => {
    return () => {
      clearLongPressTimer();
      clearScheduledReload();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;

    void getVersion()
      .then((version) => {
        if (!cancelled) {
          setAppVersion(version);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setAppVersion("Unavailable");
        }
      });

    return () => {
      cancelled = true;
    };
  }, []);

  useLayoutEffect(() => {
    const theme = activeThemeMode ? "dark" : "light";
    document.documentElement.dataset.theme = theme;
    document.documentElement.dataset.preset = activeThemePreset;
  }, [activeThemeMode, activeThemePreset]);

  useEffect(() => {
    if (!settingsLoaded) {
      return;
    }

    let cancelled = false;

    void invoke("preview_desktop_theme", {
      darkModeEnabled: activeThemeMode,
    }).catch((previewError) => {
      if (!cancelled) {
        setError(
          previewError instanceof Error ? previewError.message : String(previewError),
        );
      }
    });

    return () => {
      cancelled = true;
    };
  }, [settingsLoaded, activeThemeMode]);

  useEffect(() => {
    const currentWindow = getCurrentWindow();
    let isDisposed = false;
    let unlistenClipAdded: (() => void) | undefined;
    let unlistenVisibility: (() => void) | undefined;
    let unlistenFocus: (() => void) | undefined;

    const syncVisibleState = async () => {
      try {
        const visible = await currentWindow.isVisible();
        if (!isDisposed) {
          setIsWindowVisible(visible);
        }
      } catch {
        if (!isDisposed) {
          setIsWindowVisible(true);
        }
      }
    };

    const handleDocumentVisibilityChange = () => {
      if (document.visibilityState === "visible") {
        requestReload();
      }
    };

    document.addEventListener("visibilitychange", handleDocumentVisibilityChange);
    void syncVisibleState();

    void currentWindow
      .listen<boolean>("window-visibility-changed", ({ payload }) => {
        setIsWindowVisible(payload);
        if (payload) {
          requestReload();
        }
      })
      .then((unlisten) => {
        unlistenVisibility = unlisten;
      });

    void currentWindow
      .listen<ClipSummary>("clip-added", () => {
        if (document.visibilityState === "visible") {
          requestReload(CLIP_EVENT_REFRESH_DEBOUNCE_MS);
        }
      })
      .then((unlisten) => {
        unlistenClipAdded = unlisten;
      });

    void currentWindow
      .onFocusChanged(({ payload: focused }) => {
        if (focused) {
          requestReload();
        }
      })
      .then((unlisten) => {
        unlistenFocus = unlisten;
      });

    return () => {
      isDisposed = true;
      document.removeEventListener(
        "visibilitychange",
        handleDocumentVisibilityChange,
      );
      unlistenClipAdded?.();
      unlistenVisibility?.();
      unlistenFocus?.();
    };
  }, []);

  useEffect(() => {
    if (isWindowVisible) {
      return;
    }

    setIsImagePreviewOpen(false);
    setDetail(null);
  }, [isWindowVisible]);

  useEffect(() => {
    let cancelled = false;

    const loadSnapshot = async () => {
      if (!isWindowVisible || document.visibilityState !== "visible") {
        return;
      }

      try {
        const [nextStatus, nextClips] = await Promise.all([
          invoke<BackendStatus>("get_backend_status"),
          invoke<ClipSummary[]>("list_clips", {
            search: deferredSearch.trim() || null,
            limit: clipLoadLimit,
          }),
        ]);

        if (cancelled) {
          return;
        }

        setStatus(nextStatus);
        setClips(nextClips);
        setSelectedId((currentId) => {
          if (nextClips.length === 0) {
            return null;
          }

          return nextClips.some((clip) => clip.id === currentId)
            ? currentId
            : nextClips[0].id;
        });
        setError("");
      } catch (loadError) {
        if (!cancelled) {
          setError(loadError instanceof Error ? loadError.message : String(loadError));
        }
      } finally {
        if (!cancelled) {
          setIsLoading(false);
          setIsLoadingMore(false);
        }
      }
    };

    void loadSnapshot();
    const intervalId = window.setInterval(() => {
      void loadSnapshot();
    }, SNAPSHOT_FALLBACK_INTERVAL_MS);

    return () => {
      cancelled = true;
      window.clearInterval(intervalId);
    };
  }, [clipLoadLimit, deferredSearch, isWindowVisible, reloadToken]);

  useEffect(() => {
    setSelectedId((currentId) => {
      if (visibleClips.length === 0) {
        return null;
      }

      return visibleClips.some((clip) => clip.id === currentId)
        ? currentId
        : visibleClips[0].id;
    });
  }, [visibleClips]);

  useEffect(() => {
    if (!isSelectionMode) {
      return;
    }

    const visibleIds = new Set(visibleClips.map((clip) => clip.id));
    setSelectedClipIds((current) => {
      const next = new Set<number>();
      current.forEach((clipId) => {
        if (visibleIds.has(clipId)) {
          next.add(clipId);
        }
      });

      if (next.size === current.size) {
        return current;
      }

      return next;
    });
  }, [isSelectionMode, visibleClips]);

  useEffect(() => {
    let cancelled = false;

    if (
      selectedId === null ||
      activeTab !== "history" ||
      !isWindowVisible ||
      document.visibilityState !== "visible"
    ) {
      setDetail(null);
      return () => {
        cancelled = true;
      };
    }

    const loadDetail = async () => {
      try {
        const nextDetail = await invoke<ClipDetail>("get_clip_detail", {
          id: selectedId,
        });
        if (!cancelled) {
          setDetail(nextDetail);
        }
      } catch (detailError) {
        if (!cancelled) {
          setDetail(null);
          setError(
            detailError instanceof Error ? detailError.message : String(detailError),
          );
        }
      }
    };

    void loadDetail();

    return () => {
      cancelled = true;
    };
  }, [activeTab, isWindowVisible, reloadToken, selectedId]);

  useEffect(() => {
    if (selectedId === null) {
      return;
    }

    setIsImagePreviewOpen(false);
    detailScrollRef.current?.scrollTo({ top: 0, behavior: "auto" });

    const selectedRow = listScrollRef.current?.querySelector<HTMLElement>(
      `[data-clip-row="${selectedId}"]`,
    );
    selectedRow?.scrollIntoView({ block: "nearest" });
  }, [selectedId]);

  useEffect(() => {
    if (!isImagePreviewOpen) {
      return undefined;
    }

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setIsImagePreviewOpen(false);
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [isImagePreviewOpen]);

  useEffect(() => {
    if (!actionMessage) {
      return undefined;
    }

    const timeoutId = window.setTimeout(() => {
      setActionMessage("");
    }, 3200);

    return () => {
      window.clearTimeout(timeoutId);
    };
  }, [actionMessage]);

  useEffect(() => {
    if (unlockDialogClipId === null) {
      return;
    }

    const timeoutId = window.setTimeout(() => {
      unlockPasswordInputRef.current?.focus();
      unlockPasswordInputRef.current?.select();
    }, 0);

    return () => {
      window.clearTimeout(timeoutId);
    };
  }, [unlockDialogClipId]);

  useEffect(() => {
    if (unlockDialogClipId === null) {
      return undefined;
    }

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeUnlockDialog();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [unlockDialogClipId, isUnlockingClip]);

  useEffect(() => {
    if (!isSelectionMode && !isBulkUnlockDialogOpen) {
      return undefined;
    }

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") {
        return;
      }

      event.preventDefault();
      if (isBulkUnlockDialogOpen) {
        setIsBulkUnlockDialogOpen(false);
        setBulkUnlockPassword("");
        return;
      }

      exitSelectionMode();
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [isSelectionMode, isBulkUnlockDialogOpen]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (
        activeTab !== "history" ||
        isSelectionMode ||
        !visibleClips.length ||
        event.altKey ||
        event.ctrlKey ||
        event.metaKey
      ) {
        return;
      }

      const target = event.target as HTMLElement | null;
      const isInput = target?.tagName === "INPUT";
      const isTextArea = target?.tagName === "TEXTAREA";
      const isEditable = Boolean(target?.isContentEditable);
      const isSearchInputFocused = target === searchInputRef.current;

      if ((isInput || isTextArea || isEditable) && !isSearchInputFocused) {
        return;
      }

      if (event.key === "ArrowDown") {
        event.preventDefault();
        setSelectedId((currentId) => {
          const currentIndex = visibleClips.findIndex((clip) => clip.id === currentId);
          const nextIndex =
            currentIndex < visibleClips.length - 1 ? currentIndex + 1 : 0;
          return visibleClips[nextIndex]?.id ?? currentId;
        });
      }

      if (event.key === "ArrowUp") {
        event.preventDefault();
        setSelectedId((currentId) => {
          const currentIndex = visibleClips.findIndex((clip) => clip.id === currentId);
          const nextIndex =
            currentIndex > 0 ? currentIndex - 1 : visibleClips.length - 1;
          return visibleClips[nextIndex]?.id ?? currentId;
        });
      }

      if (event.key === "Enter" && selectedId !== null) {
        event.preventDefault();
        if (selectedSummary?.isLocked) {
          openUnlockDialog(selectedId);
        } else {
          void pasteClip(selectedId);
        }
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [activeTab, isSelectionMode, visibleClips, selectedId, actionBusy, selectedSummary]);

  return (
    <main
      className="app-shell"
      onContextMenu={(event) => {
        event.preventDefault();
      }}
    >
      <header className="topbar">
        <div className="title-group">
          <h1>OmniClip</h1>
        </div>

        <div className="headline-stats">
          <div className="status-pill">
            {status ? `${status.totalClips} clips` : "Loading..."}
          </div>
          <div className="status-pill subtle-pill">
            {status ? `${status.importedHistoryItems} imported` : "Waiting..."}
          </div>
          <div className="status-pill subtle-pill">
            {settingsLoaded ? desktopSettings.shortcut : "Shortcut..."}
          </div>
        </div>
      </header>

      <nav className="view-tabs" aria-label="OmniClip views">
        <button
          className={`view-tab ${activeTab === "history" ? "active" : ""}`}
          type="button"
          onClick={() => setActiveTab("history")}
        >
          Clipboard
        </button>
        <button
          className={`view-tab ${activeTab === "settings" ? "active" : ""}`}
          type="button"
          onClick={() => setActiveTab("settings")}
        >
          Settings
        </button>
        <button
          className={`view-tab ${activeTab === "about" ? "active" : ""}`}
          type="button"
          onClick={() => setActiveTab("about")}
        >
          About
        </button>
      </nav>

      {error || actionMessage ? (
        <div className="toast-region" aria-live="polite" aria-atomic="true">
          {error ? (
            <div className="banner error-banner" role="alert">
              {error}
            </div>
          ) : null}
          {actionMessage ? (
            <div className="banner success-banner" role="status">
              {actionMessage}
            </div>
          ) : null}
        </div>
      ) : null}

      {activeTab === "history" ? (
        <>
          <section className="toolbar-panel">
            <input
              ref={searchInputRef}
              className="search-input"
              value={search}
              onChange={(event) => {
                exitSelectionMode();
                setClipLoadLimit(INITIAL_CLIP_LOAD_LIMIT);
                setSearch(event.currentTarget.value);
              }}
              placeholder="Search clipboard history..."
              spellCheck={false}
              autoFocus
            />

            <div className="toolbar-actions">
              <button
                className="toolbar-button"
                type="button"
                onClick={() => void refreshHistory()}
                disabled={isRefreshingHistory}
              >
                {isRefreshingHistory ? "Refreshing..." : "Refresh History"}
              </button>
              <button
                className="toolbar-button"
                type="button"
                onClick={() => selectedId !== null && void copyClip(selectedId)}
                disabled={
                  isSelectionMode ||
                  !selectedSummary ||
                  actionBusy ||
                  selectedSummary.isLocked
                }
              >
                {isRestoring ? "Copying..." : "Copy Selected"}
              </button>
              <button
                className="toolbar-button primary-button"
                type="button"
                onClick={() => selectedId !== null && void pasteClip(selectedId)}
                disabled={
                  isSelectionMode ||
                  !selectedSummary ||
                  actionBusy ||
                  selectedSummary.isLocked
                }
              >
                {isPasting ? "Pasting..." : "Paste Selected"}
              </button>
            </div>
          </section>

          <section className="workspace">
            <section className="panel list-panel">
              <div className="panel-header">
                <span>Clipboard History</span>
                <div className="panel-header-controls">
                  <label className="history-filter-label" htmlFor="clip-type-filter">
                    Show
                  </label>
                  <select
                    id="clip-type-filter"
                    className="history-filter-select"
                    value={clipFilter}
                    onChange={(event) => {
                      const nextFilter = event.currentTarget.value as ClipFilter;
                      exitSelectionMode();
                      setClipFilter(nextFilter);
                      saveClipFilterPreference(nextFilter);
                    }}
                  >
                    {CLIP_FILTER_OPTIONS.map((option) => (
                      <option key={option.value} value={option.value}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                  <span>{shownCountLabel}</span>
                </div>
              </div>

              {isSelectionMode ? (
                <div className="bulk-action-bar">
                  <span className="bulk-selection-count">
                    {bulkSelectedCount > 0
                      ? `${bulkSelectedCount} selected`
                      : "Select clips"}
                  </span>
                  <div className="bulk-action-buttons">
                    <button
                      className="mini-action-button"
                      type="button"
                      onClick={selectAllVisibleClips}
                      disabled={visibleClips.length === 0 || isBulkActionBusy}
                    >
                      Select All
                    </button>
                    <button
                      className="mini-action-button"
                      type="button"
                      onClick={() => void bulkSetFavorite()}
                      disabled={bulkSelectedCount === 0 || isBulkActionBusy}
                    >
                      {areBulkSelectedAllFavorite ? "Unfavorite" : "Favorite"}
                    </button>
                    {bulkSelectedUnlockedClips.length > 0 ? (
                      <button
                        className="mini-action-button"
                        type="button"
                        onClick={() => void bulkLockUnlockedClips()}
                        disabled={isBulkActionBusy}
                      >
                        {bulkSelectedLockedClips.length > 0 ? "Lock Unlocked" : "Lock"}
                      </button>
                    ) : null}
                    {bulkSelectedLockedClips.length > 0 ? (
                      <button
                        className="mini-action-button"
                        type="button"
                        onClick={openBulkUnlockDialog}
                        disabled={isBulkActionBusy}
                      >
                        {bulkSelectedUnlockedClips.length > 0
                          ? "Unlock Locked"
                          : "Unlock"}
                      </button>
                    ) : null}
                    <button
                      className="mini-icon-button danger-mini-button"
                      type="button"
                      onClick={() => void bulkDeleteSelectedClips()}
                      disabled={bulkSelectedCount === 0 || isBulkActionBusy}
                      aria-label="Delete selected clips"
                      title="Delete selected clips"
                    >
                      <IconGlyph kind="delete" />
                    </button>
                    <button
                      className="mini-action-button secondary-mini-action"
                      type="button"
                      onClick={exitSelectionMode}
                      disabled={isBulkActionBusy}
                    >
                      Done
                    </button>
                  </div>
                </div>
              ) : null}

              <div className="table-wrap" ref={listScrollRef}>
                <table className="clip-table">
                  <thead>
                    <tr>
                      <th className="fav-column">
                        {isSelectionMode ? "Select" : "Mark"}
                      </th>
                      <th className="type-column">Type</th>
                      <th>Preview</th>
                      <th className="time-column">Saved</th>
                    </tr>
                  </thead>
                  <tbody>
                    {visibleClips.map((clip) => {
                      const isSelected = clip.id === selectedId;
                      const isBulkSelected = selectedClipIds.has(clip.id);

                      return (
                        <tr
                          key={clip.id}
                          data-clip-row={clip.id}
                          className={[
                            isSelected ? "selected-row" : "",
                            isSelectionMode && isBulkSelected ? "bulk-selected-row" : "",
                            clip.isLocked ? "locked-row" : "",
                          ]
                            .filter(Boolean)
                            .join(" ")}
                          onPointerDown={(event) => startRowLongPress(clip.id, event)}
                          onPointerUp={clearLongPressTimer}
                          onPointerLeave={clearLongPressTimer}
                          onPointerCancel={clearLongPressTimer}
                          onClick={() => handleRowClick(clip.id)}
                          onDoubleClick={() => {
                            if (isSelectionMode) {
                              return;
                            }

                            if (clip.isLocked) {
                              openUnlockDialog(clip.id);
                            } else {
                              void pasteClip(clip.id);
                            }
                          }}
                        >
                          <td>
                            {isSelectionMode ? (
                              <button
                                className={`select-check-button ${isBulkSelected ? "active" : ""
                                  }`}
                                type="button"
                                onPointerDown={(event) => event.stopPropagation()}
                                onClick={(event) => {
                                  event.stopPropagation();
                                  toggleClipSelection(clip.id);
                                  setSelectedId(clip.id);
                                }}
                                aria-pressed={isBulkSelected}
                                aria-label={
                                  isBulkSelected ? "Unselect clip" : "Select clip"
                                }
                                title={isBulkSelected ? "Unselect clip" : "Select clip"}
                              >
                                {isBulkSelected ? "\u2713" : ""}
                              </button>
                            ) : (
                              <div
                                className="clip-markers"
                                onPointerDown={(event) => event.stopPropagation()}
                              >
                                <button
                                  className={`favorite-button ${clip.isFavorite ? "active" : ""}`}
                                  type="button"
                                  onClick={(event) => {
                                    event.stopPropagation();
                                    void toggleFavorite(clip);
                                  }}
                                  disabled={favoriteBusyId === clip.id}
                                  aria-label={clip.isFavorite ? "Remove favorite" : "Add favorite"}
                                  title={clip.isFavorite ? "Unstar clip" : "Star clip"}
                                >
                                  {clip.isFavorite ? "\u2605" : "\u2606"}
                                </button>
                                <button
                                  className={`lock-button ${clip.isLocked ? "active" : ""}`}
                                  type="button"
                                  onClick={(event) => {
                                    event.stopPropagation();
                                    void toggleClipLock(clip);
                                  }}
                                  disabled={lockBusyId === clip.id}
                                  aria-label={clip.isLocked ? "Unlock clip" : "Lock clip"}
                                  title={clip.isLocked ? "Unlock sensitive clip" : "Lock sensitive clip"}
                                >
                                  <IconGlyph kind={clip.isLocked ? "eyeOff" : "eye"} />
                                </button>
                              </div>
                            )}
                          </td>
                          <td>
                            <span className="type-badge">
                              {typeLabel(clip.contentType)}
                            </span>
                          </td>
                          <td
                            className={`preview-column ${clip.isLocked ? "masked-preview-cell" : ""}`}
                            title={clip.isLocked ? "Sensitive clip is locked" : clip.textPreview}
                          >
                            {clip.textPreview}
                          </td>
                          <td className="time-cell">
                            {formatTimestamp(clip.createdAt)}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>

                {!isLoading && clips.length === 0 && !error ? (
                  <div className="empty-state">
                    {deferredSearch.trim()
                      ? "No clips match the current search."
                      : "Copy some text, a link, or an image in Windows. OmniClip will keep it here and also pull older native clipboard history when available."}
                  </div>
                ) : null}

                {!isLoading && clips.length > 0 && visibleClips.length === 0 && !error ? (
                  <div className="empty-state">
                    No clips match the current type filter.
                  </div>
                ) : null}

                {!isLoading && hasMoreClips && !error ? (
                  <div className="load-more-row">
                    <button
                      className="toolbar-button secondary-button"
                      type="button"
                      onClick={loadMoreClips}
                      disabled={isLoadingMore}
                    >
                      {isLoadingMore ? "Loading..." : `Load more (${CLIP_LOAD_STEP})`}
                    </button>
                  </div>
                ) : null}
              </div>
            </section>

            <section className="panel detail-panel">
              <div className="panel-header detail-headline">
                <span className="detail-heading-text">Preview</span>
                {detail ? (
                  <button
                    className={`mini-icon-button metadata-toggle-button ${isPreviewMetaVisible ? "active" : ""
                      }`}
                    type="button"
                    onClick={togglePreviewMeta}
                    aria-pressed={isPreviewMetaVisible}
                    aria-label={
                      isPreviewMetaVisible
                        ? "Hide preview details"
                        : "Show preview details"
                    }
                    title={
                      isPreviewMetaVisible
                        ? "Hide saved/source/size details"
                        : "Show saved/source/size details"
                    }
                  >
                    <IconGlyph kind="info" />
                  </button>
                ) : null}
              </div>

              {detail ? (
                <div className="detail-body">
                  <div className="detail-toolbar">
                    <div className="detail-actions">
                      <button
                        className="mini-action-button"
                        type="button"
                        onClick={() => void saveSelectedClip()}
                        disabled={isExportingClip || detail.isLocked}
                        title={
                          detail.isLocked
                            ? "Unlock this sensitive clip before saving it"
                            : detail.contentType === "image"
                              ? "Save image and reveal it in Explorer"
                              : "Save clip and reveal it in Explorer"
                        }
                      >
                        <IconGlyph kind="save" />
                        <span>{isExportingClip ? "Saving..." : "Save"}</span>
                      </button>
                      <button
                        className={`mini-action-button lock-action-button ${detail.isLocked ? "active" : ""}`}
                        type="button"
                        onClick={() => void toggleClipLock(detail)}
                        disabled={lockBusyId === detail.id}
                        title={
                          detail.isLocked
                            ? "Unlock this sensitive clip"
                            : "Lock this clip behind the master password"
                        }
                      >
                        <IconGlyph kind={detail.isLocked ? "eyeOff" : "eye"} />
                        <span>{detail.isLocked ? "Unlock" : "Lock"}</span>
                      </button>
                      <button
                        className={`favorite-button large detail-toggle-button ${detail.isFavorite ? "active" : ""}`}
                        type="button"
                        onClick={() => void toggleFavorite(detail)}
                        disabled={favoriteBusyId === detail.id}
                      >
                        {detail.isFavorite ? "\u2605 Starred" : "\u2606 Star"}
                      </button>
                      <button
                        className="mini-icon-button danger-mini-button"
                        type="button"
                        onClick={() => void deleteSelectedClip()}
                        disabled={isDeletingClip}
                        title="Delete this clip from OmniClip history"
                        aria-label="Delete selected clip"
                      >
                        <IconGlyph kind="delete" />
                      </button>
                    </div>
                  </div>

                  {isPreviewMetaVisible ? (
                    <div className="detail-meta">
                      <div>
                        <span className="meta-label">Saved</span>
                        <strong>{formatTimestamp(detail.createdAt)}</strong>
                      </div>
                      <div>
                        <span className="meta-label">Size</span>
                        <strong>{formatBytes(detail.byteSize)}</strong>
                      </div>
                      <div>
                        <span className="meta-label">Source</span>
                        <strong>
                          {detail.sourceId
                            ? "Windows clipboard history"
                            : "Live clipboard monitor"}
                        </strong>
                      </div>
                      {detail.imageWidth && detail.imageHeight ? (
                        <div>
                          <span className="meta-label">Dimensions</span>
                          <strong>{`${detail.imageWidth} x ${detail.imageHeight}`}</strong>
                        </div>
                      ) : null}
                    </div>
                  ) : null}

                  <div className="detail-preview-area" ref={detailScrollRef}>
                    {detail.isLocked ? (
                      <div className="locked-preview-state">
                        <div
                          className={`locked-preview-visual ${detail.contentType === "image"
                            ? "locked-preview-image"
                            : "locked-preview-text"
                            }`}
                        >
                          <div className="locked-preview-blur" />
                        </div>
                        <strong>Locked sensitive clip</strong>
                        <p>
                          This clip is hidden until you unlock it with the
                          master password saved in Settings.
                        </p>
                        <button
                          className="mini-action-button"
                          type="button"
                          onClick={() => openUnlockDialog(detail.id)}
                        >
                          <IconGlyph kind="eyeOff" />
                          <span>Unlock Clip</span>
                        </button>
                      </div>
                    ) : null}

                    {detail.contentType === "image" && detail.imageDataUrl && !detail.isLocked ? (
                      <button
                        className="image-preview-frame image-preview-trigger"
                        type="button"
                        onClick={() => setIsImagePreviewOpen(true)}
                        title="Open image preview"
                      >
                        <img
                          className="image-preview"
                          src={detail.imageDataUrl}
                          alt={detail.textPreview}
                        />
                        <span className="image-preview-hint">Click to expand</span>
                      </button>
                    ) : null}

                    {detail.contentType === "url" && detail.fullText && !detail.isLocked ? (
                      <div className="text-preview-block">
                        <a
                          className="link-preview"
                          href={detail.fullText}
                          target="_blank"
                          rel="noreferrer"
                        >
                          {detail.fullText}
                        </a>
                        {richTextPreviewHtml ? (
                          <div className="rich-text-preview-block">
                            <div
                              className="rich-text-preview-body"
                              dangerouslySetInnerHTML={{ __html: richTextPreviewHtml }}
                            />
                          </div>
                        ) : (
                          <pre>{detail.fullText}</pre>
                        )}
                      </div>
                    ) : null}

                    {detail.contentType === "text" && detail.fullText && !detail.isLocked ? (
                      <div className="text-preview-block">
                        {richTextPreviewHtml ? (
                          <div className="rich-text-preview-block">
                            <div
                              className="rich-text-preview-body"
                              dangerouslySetInnerHTML={{ __html: richTextPreviewHtml }}
                            />
                          </div>
                        ) : (
                          <pre>{detail.fullText}</pre>
                        )}
                      </div>
                    ) : null}
                  </div>
                </div>
              ) : (
                <div className="detail-empty-state">
                  {clips.length === 0
                    ? "Clipboard history is empty right now."
                    : "Select a row to inspect the full clipboard item."}
                </div>
              )}
            </section>
          </section>
        </>
      ) : activeTab === "settings" ? (
        <section className="settings-workspace">
          <section className="panel settings-panel">
            <div className="panel-header">
              <span>Desktop Settings</span>
              <span>{settingsLoaded ? "Ready" : "Loading..."}</span>
            </div>

            <div className="settings-body">
              <section className="settings-card">
                <h2>Background</h2>
                <label className="toggle-row">
                  <input
                    type="checkbox"
                    checked={settingsDraft.backgroundModeEnabled}
                    onChange={(event) => {
                      const { checked } = event.currentTarget;
                      setSettingsDraft((current) => ({
                        ...current,
                        backgroundModeEnabled: checked,
                      }));
                    }}
                  />
                  <div className="toggle-copy">
                    <strong>Keep OmniClip running in the background</strong>
                    <span>
                      When this stays on, clicking the window close button hides
                      OmniClip to the tray instead of quitting it.
                    </span>
                  </div>
                </label>
              </section>

              <section className="settings-card">
                <h2>Startup</h2>
                <label className="toggle-row">
                  <input
                    type="checkbox"
                    checked={settingsDraft.launchOnStartupEnabled}
                    disabled={IS_DEV_RUNTIME}
                    onChange={(event) => {
                      const { checked } = event.currentTarget;
                      setSettingsDraft((current) => ({
                        ...current,
                        launchOnStartupEnabled: checked,
                      }));
                    }}
                  />
                  <div className="toggle-copy">
                    <strong>Launch OmniClip when Windows starts</strong>
                    <span>
                      OmniClip starts hidden in the tray after sign-in and waits
                      for your configured shortcut instead of opening the full
                      window.
                    </span>
                  </div>
                </label>
                {IS_DEV_RUNTIME ? (
                  <p className="settings-hint">
                    Startup is disabled while running <code>tauri dev</code>.
                    Use the packaged installer build to test Windows startup,
                    otherwise Windows launches the dev shell and the localhost
                    frontend is unavailable after reboot.
                  </p>
                ) : null}
              </section>

              <section className="settings-card">
                <h2>Appearance</h2>
                <label className="toggle-row">
                  <input
                    type="checkbox"
                    checked={settingsDraft.darkModeEnabled}
                    onChange={(event) => {
                      const { checked } = event.currentTarget;
                      setSettingsDraft((current) => ({
                        ...current,
                        darkModeEnabled: checked,
                      }));
                    }}
                  />
                  <div className="toggle-copy">
                    <strong>Use dark mode</strong>
                    <span>
                      Switch OmniClip between a light Windows look and a darker
                      desktop theme. The title bar follows the same mode after
                      you save.
                    </span>
                  </div>
                </label>
                <p className="settings-hint">
                  Theme presets below change the full app surface style, not
                  just a single accent color. Pick one, preview it live, then
                  save settings to keep it after restart.
                </p>
              </section>

              <section className="settings-card theme-gallery-card">
                <div className="theme-gallery-header">
                  <div>
                    <h2>Theme Gallery</h2>
                    <p className="settings-hint theme-gallery-hint">
                      Each preset adapts to both light and dark mode while
                      changing the app framing, softness, and palette.
                    </p>
                  </div>
                  <span className="theme-gallery-mode-pill">
                    {settingsDraft.darkModeEnabled
                      ? "Dark mode active"
                      : "Light mode active"}
                  </span>
                </div>

                <div className="theme-gallery-grid">
                  {THEME_PRESETS.map((preset) => {
                    const isSelected = settingsDraft.themePreset === preset.id;

                    return (
                      <article
                        key={preset.id}
                        className={`theme-card ${isSelected ? "selected" : ""}`}
                      >
                        <div className="theme-card-preview-row">
                          <div
                            className="theme-preview-mini"
                            style={buildThemePreviewStyle(preset.preview.dark)}
                          >
                            <span className="theme-preview-mode">Dark</span>
                            <div className="theme-preview-hero" />
                            <div className="theme-preview-accent-row">
                              <span className="theme-preview-accent-bar" />
                              <span className="theme-preview-muted-bar short" />
                            </div>
                            <div className="theme-preview-line" />
                            <div className="theme-preview-muted-bar" />
                          </div>
                          <div
                            className="theme-preview-mini light"
                            style={buildThemePreviewStyle(preset.preview.light)}
                          >
                            <span className="theme-preview-mode">Light</span>
                            <div className="theme-preview-hero" />
                            <div className="theme-preview-accent-row">
                              <span className="theme-preview-accent-bar" />
                              <span className="theme-preview-muted-bar short" />
                            </div>
                            <div className="theme-preview-line" />
                            <div className="theme-preview-muted-bar" />
                          </div>
                        </div>

                        <div className="theme-card-body">
                          <div className="theme-card-copy">
                            <strong>{preset.label}</strong>
                            <p>{preset.blurb}</p>
                          </div>
                          <button
                            className={`theme-card-button ${isSelected ? "selected" : ""
                              }`}
                            type="button"
                            onClick={() => {
                              setSettingsDraft((current) => ({
                                ...current,
                                themePreset: preset.id,
                              }));
                            }}
                            aria-pressed={isSelected}
                          >
                            {isSelected ? "Selected" : "Choose"}
                          </button>
                        </div>
                      </article>
                    );
                  })}
                </div>
              </section>

              <section className="settings-card">
                <h2>Sensitive Clips</h2>
                <label className="toggle-row">
                  <input
                    type="checkbox"
                    checked={settingsDraft.sensitiveClipsEnabled}
                    onChange={(event) => {
                      const { checked } = event.currentTarget;
                      setSettingsDraft((current) => ({
                        ...current,
                        sensitiveClipsEnabled: checked,
                      }));
                    }}
                  />
                  <div className="toggle-copy">
                    <strong>Enable sensitive clip protection</strong>
                    <span>
                      Locked clips stay hidden in the list and preview until you
                      unlock them with the master password.
                    </span>
                  </div>
                </label>
                <label className="toggle-row secondary-toggle-row">
                  <input
                    type="checkbox"
                    checked={settingsDraft.autoLockSensitiveClips}
                    disabled={!settingsDraft.sensitiveClipsEnabled}
                    onChange={(event) => {
                      const { checked } = event.currentTarget;
                      setSettingsDraft((current) => ({
                        ...current,
                        autoLockSensitiveClips: checked,
                      }));
                    }}
                  />
                  <div className="toggle-copy">
                    <strong>Auto-lock copied passwords and tokens</strong>
                    <span>
                      OmniClip detects likely passwords, tokens, and secrets, then
                      locks those new clips automatically. Once you unlock a clip,
                      it stays unlocked.
                    </span>
                  </div>
                </label>
                <div className="settings-field-grid">
                  <div>
                    <label className="field-label" htmlFor="master-password-input">
                      {desktopSettings.hasMasterPassword
                        ? "Replace master password"
                        : "Set master password"}
                    </label>
                    <input
                      id="master-password-input"
                      className="settings-input"
                      type="password"
                      value={newMasterPassword}
                      onChange={(event) => setNewMasterPassword(event.currentTarget.value)}
                      placeholder={
                        desktopSettings.hasMasterPassword
                          ? "Leave blank to keep current password"
                          : "Enter a new master password"
                      }
                      autoComplete="new-password"
                    />
                  </div>
                  <div>
                    <label className="field-label" htmlFor="confirm-master-password-input">
                      Confirm master password
                    </label>
                    <input
                      id="confirm-master-password-input"
                      className="settings-input"
                      type="password"
                      value={confirmMasterPassword}
                      onChange={(event) => setConfirmMasterPassword(event.currentTarget.value)}
                      placeholder="Retype the master password"
                      autoComplete="new-password"
                    />
                  </div>
                </div>
                <p className="settings-hint">
                  {desktopSettings.hasMasterPassword
                    ? "A master password is already stored. Leave the fields blank to keep it, or enter a new password to replace it."
                    : "Sensitive clip protection needs a master password before OmniClip can lock or unlock clips."}
                </p>
                <p className="settings-hint">
                  Turning protection off stops auto-locking new clips. Already
                  locked clips stay locked until you unlock them.
                </p>
              </section>

              <section className="settings-card">
                <h2>Shortcut</h2>
                <label className="field-label" htmlFor="shortcut-input">
                  Quick window shortcut
                </label>
                <input
                  id="shortcut-input"
                  className="settings-input"
                  placeholder={DEFAULT_SETTINGS.shortcut}
                  value={settingsDraft.shortcut}
                  onChange={(event) => {
                    const { value } = event.currentTarget;
                    setSettingsDraft((current) => ({
                      ...current,
                      shortcut: value,
                    }));
                  }}
                  autoCapitalize="none"
                  autoCorrect="off"
                  spellCheck={false}
                />
                <p className="settings-hint">
                  Use combinations like <code>Alt+Shift+V</code>,{" "}
                  <code>Ctrl+Alt+V</code>, or <code>Ctrl+Alt+Space</code>. The
                  shortcut opens OmniClip over your current app so{" "}
                  <strong>Paste Selected</strong> can hide again and return the
                  paste to that same window.
                </p>
                <p className="settings-hint">
                  Current saved hotkey:{" "}
                  <strong>{desktopSettings.shortcut || DEFAULT_SETTINGS.shortcut}</strong>
                </p>
              </section>

              <section className="settings-card">
                <h2>Tray Behavior</h2>
                <p className="settings-hint">
                  Right-click the OmniClip tray icon to open the quick window,
                  open the full window, hide OmniClip, or quit it completely.
                </p>
                <p className="settings-hint">
                  The saved shortcut currently opens the quick floating window.
                  Double-clicking a row or pressing <code>Enter</code> in the
                  history list now uses <strong>Paste Selected</strong>.
                </p>
              </section>

              <section className="settings-card">
                <h2>Clip Expiry</h2>
                <label className="toggle-row">
                  <input
                    type="checkbox"
                    checked={settingsDraft.clipExpiryEnabled}
                    onChange={(event) => {
                      const { checked } = event.currentTarget;
                      setSettingsDraft((current) => ({
                        ...current,
                        clipExpiryEnabled: checked,
                      }));
                    }}
                  />
                  <div className="toggle-copy">
                    <strong>Auto-delete old clips</strong>
                    <span>
                      OmniClip can automatically clean out older non-starred clips
                      so temporary history does not keep growing forever.
                    </span>
                  </div>
                </label>
                <label className="field-label" htmlFor="clip-expiry-days">
                  Retention window
                </label>
                <select
                  id="clip-expiry-days"
                  className="settings-select"
                  value={settingsDraft.clipExpiryDays}
                  disabled={!settingsDraft.clipExpiryEnabled}
                  onChange={(event) => {
                    const nextDays = Number(event.currentTarget.value);
                    setSettingsDraft((current) => ({
                      ...current,
                      clipExpiryDays: nextDays,
                    }));
                  }}
                >
                  {CLIP_EXPIRY_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
                <p className="settings-hint">
                  Favorite clips are kept. Only older non-starred clips are cleaned
                  up by the retention rule.
                </p>
              </section>

              <section className="settings-card">
                <h2>History Backup</h2>
                <p className="settings-hint">
                  Export your full OmniClip history to a backup file and import
                  it later after reinstalling or moving to another copy of the
                  app.
                </p>
                <p className="settings-hint">
                  Import keeps the current history. If clips already exist,
                  imported items are merged in and moved to the top instead of
                  wiping what you already have.
                </p>
                <div className="settings-button-row">
                  <button
                    className="toolbar-button secondary-button"
                    type="button"
                    onClick={() => void exportHistoryArchive()}
                    disabled={isExportingHistory}
                  >
                    {isExportingHistory ? "Exporting..." : "Export All History"}
                  </button>
                  <button
                    className="toolbar-button secondary-button"
                    type="button"
                    onClick={() => void importHistoryArchive()}
                    disabled={isImportingHistory}
                  >
                    {isImportingHistory ? "Importing..." : "Import Backup"}
                  </button>
                </div>
              </section>

              <section className="settings-card danger-card">
                <h2>History Cleanup</h2>
                <p className="settings-hint">
                  Clear saved OmniClip history, reset the current clipboard, and
                  clear Windows clipboard history when Windows allows it.
                </p>
                <button
                  className="toolbar-button danger-button"
                  type="button"
                  onClick={() => void clearHistory()}
                  disabled={isClearingHistory}
                >
                  {isClearingHistory ? "Clearing..." : "Clear Clipboard History"}
                </button>
              </section>
            </div>

            <div className="settings-actions">
              <button
                className="toolbar-button secondary-button"
                type="button"
                onClick={() => setSettingsDraft(desktopSettings)}
                disabled={!settingsDirty || isSavingSettings}
              >
                Revert Changes
              </button>
              <button
                className="toolbar-button secondary-button"
                type="button"
                onClick={() => {
                  setSettingsDraft({
                    ...DEFAULT_SETTINGS,
                    hasMasterPassword: desktopSettings.hasMasterPassword,
                  });
                  setNewMasterPassword("");
                  setConfirmMasterPassword("");
                }}
                disabled={isSavingSettings}
              >
                Reset Default
              </button>
              <button
                className="toolbar-button primary-button"
                type="button"
                onClick={() => void saveDesktopSettings()}
                disabled={!settingsLoaded || !settingsDirty || isSavingSettings}
              >
                {isSavingSettings ? "Saving..." : "Save Settings"}
              </button>
            </div>
          </section>
        </section>
      ) : (
        <section className="settings-workspace">
          <section className="panel settings-panel">
            <div className="panel-header">
              <span>About OmniClip</span>
              <span>{appVersion === "Loading..." ? "Loading..." : `v${appVersion}`}</span>
            </div>

            <div className="about-body">
              <section className="about-card about-lead-card">
                <div className="about-badge-row">
                  <span className="about-badge">Clipboard Manager</span>
                  <span className="about-badge subtle-pill">Version {appVersion}</span>
                </div>
                <h2>OmniClip</h2>
                <p className="about-copy">
                  OmniClip keeps a persistent Windows clipboard history with
                  fast search, image preview, tray access, and instant
                  return-to-app paste.
                </p>
                <div className="about-meta-grid">
                  <div className="about-meta-item">
                    <span className="meta-label">Developer</span>
                    <strong>Eyuel Engida</strong>
                  </div>
                  <div className="about-meta-item">
                    <span className="meta-label">Theme</span>
                    <strong>
                      {themePresetLabel(desktopSettings.themePreset)} /{" "}
                      {desktopSettings.darkModeEnabled ? "Dark" : "Light"}
                    </strong>
                  </div>
                  <div className="about-meta-item">
                    <span className="meta-label">Shortcut</span>
                    <strong>{desktopSettings.shortcut}</strong>
                  </div>
                  <div className="about-meta-item">
                    <span className="meta-label">Background</span>
                    <strong>
                      {desktopSettings.backgroundModeEnabled ? "Enabled" : "Disabled"}
                    </strong>
                  </div>
                  <div className="about-meta-item">
                    <span className="meta-label">Startup</span>
                    <strong>
                      {desktopSettings.launchOnStartupEnabled ? "Enabled" : "Disabled"}
                    </strong>
                  </div>
                </div>
              </section>

              <section className="about-card">
                <h2>Donate</h2>
                <p className="about-copy">
                  Support OmniClip development with a Buy Me a Coffee contribution.
                </p>
                <div className="about-link-grid">
                  <button
                    className="about-link-button donate-link-button"
                    type="button"
                    onClick={() => void openExternalLink(DONATE_URL)}
                  >
                    <span className="about-link-icon donate-link-icon">
                      <IconGlyph kind="github" />
                    </span>
                    <span className="about-link-copy">
                      <strong>Sponsor on GitHub</strong>
                      <span>{DONATE_URL.replace(/^https?:\/\//, "")}</span>
                    </span>
                    <span className="about-link-trailing">
                      <IconGlyph kind="external" />
                    </span>
                  </button>
                </div>
              </section>

              <section className="about-card">
                <h2>Developer Contact</h2>
                <p className="about-copy">
                  Eyuel Engida&apos;s official profiles.
                </p>
                <div className="about-link-grid">
                  {SOCIAL_LINKS.map((link) => (
                    <button
                      key={link.label}
                      className="about-link-button"
                      type="button"
                      onClick={() => void openExternalLink(link.url)}
                    >
                      <span className="about-link-icon">
                        <IconGlyph kind={link.icon} />
                      </span>
                      <span className="about-link-copy">
                        <strong>{link.label}</strong>
                        <span>{link.url.replace(/^https?:\/\//, "")}</span>
                      </span>
                      <span className="about-link-trailing">
                        <IconGlyph kind="external" />
                      </span>
                    </button>
                  ))}
                </div>
              </section>

              <section className="about-card">
                <h2>More Apps by Eyuel Engida</h2>
                <div className="about-app-grid">
                  {MORE_APPS.map((appLink) => (
                    <button
                      key={appLink.name}
                      className="about-app-button"
                      type="button"
                      onClick={() => void openExternalLink(appLink.url)}
                    >
                      <span className="about-app-icon">
                        <IconGlyph kind="store" />
                      </span>
                      <span className="about-app-copy">
                        <strong>{appLink.name}</strong>
                        <span>{appLink.blurb}</span>
                      </span>
                      <span className="about-link-trailing">
                        <IconGlyph kind="external" />
                      </span>
                    </button>
                  ))}
                </div>
              </section>
            </div>
          </section>
        </section>
      )}

      {unlockDialogClip ? (
        <div
          className="modal-backdrop"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) {
              closeUnlockDialog();
            }
          }}
        >
          <div className="modal-panel" role="dialog" aria-modal="true" aria-labelledby="unlock-dialog-title">
            <div className="modal-header">
              <strong id="unlock-dialog-title">Unlock Sensitive Clip</strong>
            </div>
            <div className="modal-body">
              <p className="settings-hint modal-copy">
                Enter the OmniClip master password to reveal and use this
                {unlockDialogClip.contentType === "image" ? " image" : " clip"}.
              </p>
              <input
                ref={unlockPasswordInputRef}
                className="settings-input"
                type="password"
                value={unlockPassword}
                onChange={(event) => setUnlockPassword(event.currentTarget.value)}
                placeholder="Master password"
                autoComplete="current-password"
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void unlockClip();
                  }
                }}
              />
              <p className="settings-hint">
                Selected clip: <strong>{unlockDialogClip.textPreview}</strong>
              </p>
            </div>
            <div className="modal-actions">
              <button
                className="toolbar-button secondary-button"
                type="button"
                onClick={closeUnlockDialog}
                disabled={isUnlockingClip}
              >
                Cancel
              </button>
              <button
                className="toolbar-button primary-button"
                type="button"
                onClick={() => void unlockClip()}
                disabled={isUnlockingClip}
              >
                {isUnlockingClip ? "Unlocking..." : "Unlock Clip"}
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {isBulkUnlockDialogOpen ? (
        <div
          className="modal-backdrop"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !isBulkActionBusy) {
              setIsBulkUnlockDialogOpen(false);
              setBulkUnlockPassword("");
            }
          }}
        >
          <div className="modal-panel" role="dialog" aria-modal="true" aria-labelledby="bulk-unlock-dialog-title">
            <div className="modal-header">
              <strong id="bulk-unlock-dialog-title">Unlock Selected Clips</strong>
            </div>
            <div className="modal-body">
              <p className="settings-hint modal-copy">
                Enter the master password to unlock {bulkSelectedLockedClips.length}
                selected locked clips.
              </p>
              <input
                className="settings-input"
                type="password"
                value={bulkUnlockPassword}
                onChange={(event) => setBulkUnlockPassword(event.currentTarget.value)}
                placeholder="Master password"
                autoComplete="current-password"
                autoFocus
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void bulkUnlockLockedClips();
                  }
                }}
              />
            </div>
            <div className="modal-actions">
              <button
                className="toolbar-button secondary-button"
                type="button"
                onClick={() => {
                  setIsBulkUnlockDialogOpen(false);
                  setBulkUnlockPassword("");
                }}
                disabled={isBulkActionBusy}
              >
                Cancel
              </button>
              <button
                className="toolbar-button primary-button"
                type="button"
                onClick={() => void bulkUnlockLockedClips()}
                disabled={isBulkActionBusy}
              >
                {isBulkActionBusy ? "Unlocking..." : "Unlock Clips"}
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {isImagePreviewOpen &&
        detail?.contentType === "image" &&
        detail.imageDataUrl &&
        !detail.isLocked ? (
        <div
          className="modal-backdrop image-modal-backdrop"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) {
              setIsImagePreviewOpen(false);
            }
          }}
        >
          <div
            className="image-modal-panel"
            role="dialog"
            aria-modal="true"
            aria-label="Expanded image preview"
          >
            <div className="image-modal-header">
              <strong>Preview</strong>
              <button
                className="mini-icon-button"
                type="button"
                onClick={() => setIsImagePreviewOpen(false)}
                aria-label="Close image preview"
                title="Close image preview"
              >
                x
              </button>
            </div>
            <div className="image-modal-body">
              <img
                className="image-modal-preview"
                src={detail.imageDataUrl}
                alt={detail.textPreview}
              />
            </div>
          </div>
        </div>
      ) : null}

      <footer className="footer-bar">
        <span>
          {activeTab === "history"
            ? selectedSummary
              ? `Selected ${selectedIndex + 1} of ${visibleClips.length}`
              : "No clip selected"
            : activeTab === "settings"
              ? desktopSettings.backgroundModeEnabled
                ? "Background mode is enabled"
                : "Background mode is disabled"
              : appVersion === "Loading..."
                ? "Loading app details"
                : `OmniClip v${appVersion}`}
        </span>
        <div className="footer-path-wrap">
          <span className="footer-path" title={status?.databasePath ?? ""}>
            {status?.databasePath ?? "Resolving local database path..."}
          </span>
          <button
            className="copy-icon-button"
            type="button"
            onClick={() => {
              if (status?.databasePath) {
                void copyTextValue(status.databasePath);
              }
            }}
            disabled={!status?.databasePath}
            aria-label="Copy database path"
            title="Copy database path"
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <rect x="5.5" y="2.5" width="7" height="9" rx="1.1" />
              <path d="M3.5 5.5v7a1 1 0 0 0 1 1h5.6" />
              <path d="M7 1.5h4" />
            </svg>
          </button>
        </div>
      </footer>
    </main>
  );
}

export default App;
