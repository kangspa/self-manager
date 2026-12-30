// Applies this app's Android-specific pieces to the Tauri-generated project
// (src-tauri/gen/android), and copies the NDK's libc++_shared.so, which is not
// in git, into it. Run once per clone; safe to re-run. The Kotlin sources live
// in gen/android and are tracked there: after a `tauri android init` that
// changed tracked files, restore those with git.
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const gen = path.join(root, "src-tauri", "gen", "android", "app");
if (!fs.existsSync(gen)) {
  console.error("src-tauri/gen/android 가 없습니다. 먼저 `npm run tauri android init` 을 실행하세요.");
  process.exit(1);
}

/** Writes `text` unless the file already says the same (a Windows checkout has CRLF line ends, which stay). */
function save(file, text) {
  const lf = (s) => s.replace(/\r\n/g, "\n");
  if (!fs.existsSync(file) || lf(fs.readFileSync(file, "utf8")) !== lf(text)) fs.writeFileSync(file, text);
}

// 1. Manifest: permissions, launcher-app visibility, notification listener service
const manifestPath = path.join(gen, "src", "main", "AndroidManifest.xml");
let m = fs.readFileSync(manifestPath, "utf8");
const MARK = "<!-- self-manager -->";
if (!m.includes(MARK)) {
  const perms = `${MARK}
    <uses-permission android:name="android.permission.RECORD_AUDIO" />
    <uses-permission android:name="android.permission.MODIFY_AUDIO_SETTINGS" />
    <uses-permission android:name="android.permission.POST_NOTIFICATIONS" />
    <uses-permission android:name="android.permission.WAKE_LOCK" />
    <queries>
        <intent>
            <action android:name="android.intent.action.MAIN" />
            <category android:name="android.intent.category.LAUNCHER" />
        </intent>
    </queries>
`;
  m = m.replace(/(<application\b)/, `${perms}    $1`);
  const service = `
        <service
            android:name=".NotificationListener"
            android:exported="false"
            android:label="Self Manager 가계부"
            android:permission="android.permission.BIND_NOTIFICATION_LISTENER_SERVICE">
            <intent-filter>
                <action android:name="android.service.notification.NotificationListenerService" />
            </intent-filter>
        </service>
`;
  m = m.replace(/(\s*<\/application>)/, `${service}$1`);
  fs.writeFileSync(manifestPath, m);
}
// Exact alarms for reminders (daily items, events): without them Android 12+
// may deliver a reminder up to an hour late. USE_EXACT_ALARM (Android 13+) is
// granted at install to reminder/calendar apps; SCHEDULE_EXACT_ALARM covers
// Android 12, where it is granted at install too. Checked on its own so a
// project set up before this was added gets it as well.
if (!m.includes("USE_EXACT_ALARM")) {
  const exact = `<uses-permission android:name="android.permission.SCHEDULE_EXACT_ALARM" android:maxSdkVersion="32" />
    <uses-permission android:name="android.permission.USE_EXACT_ALARM" />
    `;
  m = m.replace(/(<queries>)/, `${exact}$1`);
  fs.writeFileSync(manifestPath, m);
}

// 2. Google Identity (AuthorizationClient) dependency
const gradlePath = path.join(gen, "build.gradle.kts");
let g = fs.readFileSync(gradlePath, "utf8");
if (!g.includes("play-services-auth")) {
  g = g.replace(/dependencies\s*\{/, `dependencies {\n    implementation("com.google.android.gms:play-services-auth:21.3.0")`);
  fs.writeFileSync(gradlePath, g);
}

// 3. whisper.cpp links libc++_shared; the APK must ship it or the app crashes on start.
const sdk = process.env.ANDROID_HOME || path.join(process.env.LOCALAPPDATA ?? "", "Android", "Sdk");
const ndkRoot = process.env.NDK_HOME || (fs.existsSync(path.join(sdk, "ndk")) ? path.join(sdk, "ndk", fs.readdirSync(path.join(sdk, "ndk")).sort().pop()) : "");
const host = process.platform === "win32" ? "windows-x86_64" : process.platform === "darwin" ? "darwin-x86_64" : "linux-x86_64";
const libRoot = path.join(ndkRoot, "toolchains", "llvm", "prebuilt", host, "sysroot", "usr", "lib");
const abis = { "aarch64-linux-android": "arm64-v8a", "arm-linux-androideabi": "armeabi-v7a", "x86_64-linux-android": "x86_64", "i686-linux-android": "x86" };
for (const [triple, abi] of Object.entries(abis)) {
  const src = path.join(libRoot, triple, "libc++_shared.so");
  if (!fs.existsSync(src)) continue;
  const dst = path.join(gen, "src", "main", "jniLibs", abi);
  fs.mkdirSync(dst, { recursive: true });
  fs.copyFileSync(src, path.join(dst, "libc++_shared.so"));
}

// 4. No Android system backup: the app has its own Drive backup, and the data
// folder holds sign-in tokens that must not be restored onto another phone.
// allowBackup=false stops cloud backup; from Android 12 device-to-device
// transfer needs the extraction rules as well.
const xmlDir = path.join(gen, "src", "main", "res", "xml");
fs.mkdirSync(xmlDir, { recursive: true });
const domains = ["root", "file", "database", "sharedpref", "external"].map((d) => `        <exclude domain="${d}" path="." />`).join("\n");
save(
  path.join(xmlDir, "data_extraction_rules.xml"),
  `<?xml version="1.0" encoding="utf-8"?>
<!-- self-manager: nothing is backed up or moved by Android itself (see android-setup.mjs). -->
<data-extraction-rules>
    <cloud-backup>
${domains}
    </cloud-backup>
    <device-transfer>
${domains}
    </device-transfer>
</data-extraction-rules>
`,
);
let m2 = fs.readFileSync(manifestPath, "utf8");
if (!m2.includes("android:allowBackup")) {
  m2 = m2.replace(/<application\b/, `<application\n        android:allowBackup="false"\n        android:dataExtractionRules="@xml/data_extraction_rules"`);
  fs.writeFileSync(manifestPath, m2);
}

// 5. Release signing. With src-tauri/gen/android/keystore.properties
// (storeFile, storePassword, keyAlias, keyPassword; git-ignored) releases are
// signed with that release key. Without it they fall back to this PC's debug
// key, which only this machine has: losing it means no more updates that
// install over the old app. Google login on Android only works with a key
// whose SHA-1 is registered for an Android OAuth client in Google Cloud, so
// register the release key's SHA-1 before the first release signed with it
// (see docs/google-setup.md).
let g2 = fs.readFileSync(gradlePath, "utf8");
const SIGN_MARK = "// self-manager: release signing";
const prevLine = `${SIGN_MARK} (see scripts/android-setup.mjs)\n            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")`;
const signLine = `${SIGN_MARK} (see scripts/android-setup.mjs)\n            signingConfig = signingConfigs.findByName("release")\n                ?: signingConfigs.getByName("debug").also { project.logger.warn("self-manager: no keystore.properties - release APK is signed with this PC's debug key") }`;
const oldLine = `${SIGN_MARK} (see scripts/android-setup.mjs)\n            signingConfig = signingConfigs.getByName("debug")`;
g2 = g2.replace(/\r\n/g, "\n");
if (g2.includes(prevLine) && !g2.includes(signLine)) g2 = g2.replace(prevLine, signLine);
else if (g2.includes(oldLine)) g2 = g2.replace(oldLine, signLine);
else if (!g2.includes(SIGN_MARK)) g2 = g2.replace(/getByName\("release"\)\s*\{/, (m) => `${m}\n            ${signLine}`);
const KEY_MARK = "// self-manager: release key";
const oldKeyBlock = `${KEY_MARK} (see scripts/android-setup.mjs)
val releaseKey = Properties().apply {
    val f = rootProject.file("keystore.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}

android {
    signingConfigs {
        if (releaseKey.getProperty("storeFile") != null) {
            create("release") {
                storeFile = rootProject.file(releaseKey.getProperty("storeFile"))
                storePassword = releaseKey.getProperty("storePassword")
                keyAlias = releaseKey.getProperty("keyAlias")
                keyPassword = releaseKey.getProperty("keyPassword")
            }
        }
    }`;
// A keystore.properties that is there but incomplete (or points to a missing
// key) fails the build: it must never quietly fall back to the debug key.
const keyBlock = `${KEY_MARK} (see scripts/android-setup.mjs)
val releaseKeyFile = rootProject.file("keystore.properties")
val releaseKey = Properties().apply {
    if (releaseKeyFile.exists()) releaseKeyFile.inputStream().use { load(it) }
}
if (releaseKeyFile.exists()) {
    val missing = listOf("storeFile", "storePassword", "keyAlias", "keyPassword").filter { releaseKey.getProperty(it).isNullOrBlank() }
    if (missing.isNotEmpty()) throw GradleException("keystore.properties is missing: \${missing.joinToString()}")
    val store = rootProject.file(releaseKey.getProperty("storeFile"))
    if (!store.exists()) throw GradleException("keystore.properties: storeFile not found: \${store.path}")
}

android {
    signingConfigs {
        if (releaseKeyFile.exists()) {
            create("release") {
                storeFile = rootProject.file(releaseKey.getProperty("storeFile"))
                storePassword = releaseKey.getProperty("storePassword")
                keyAlias = releaseKey.getProperty("keyAlias")
                keyPassword = releaseKey.getProperty("keyPassword")
            }
        }
    }`;
if (g2.includes(oldKeyBlock)) g2 = g2.replace(oldKeyBlock, keyBlock);
else if (!g2.includes(KEY_MARK)) g2 = g2.replace(/\nandroid\s*\{/, `\n${keyBlock}`);
save(gradlePath, g2);

console.log("Android 설정을 적용했습니다:", path.relative(root, gen));
