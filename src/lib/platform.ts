/**
 * Android (the phone app) or a PC (installed or portable exe).
 * Read once from the WebView's user agent at start-up; it never changes.
 * Used by: lib/api (binary uploads), components/EmojiPicker, features/home,
 * features/calendar/reminders, features/ledger/Inbox, features/settings.
 */
export const isAndroid = navigator.userAgent.includes("Android");
