package com.selfmanager.app

import android.Manifest
import android.accounts.Account
import android.accounts.AccountManager
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.ContentUris
import android.content.Intent
import android.content.ContentValues
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.Base64
import android.provider.Settings
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.text.TextUtils
import android.webkit.MimeTypeMap
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.result.IntentSenderRequest
import androidx.annotation.RequiresApi
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.android.gms.auth.GoogleAuthUtil
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.Scope
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.util.UUID
import kotlin.concurrent.thread

@InvokeArg
class AuthArgs {
    var interactive: Boolean = true
    var scopes: Array<String> = arrayOf()
    /** The signed-in account's address: a silent request asks for exactly that account. */
    var account: String? = null
    /** Show the phone's account chooser first (login: each profile holds its own account). */
    var pickAccount: Boolean = false
}

@InvokeArg
class ClearTokenArgs {
    var token: String = ""
}

@InvokeArg
class SaveArgs {
    var path: String = ""
    var name: String = ""
    var mime: String = "application/octet-stream"
    /** Then open the copy in the default app, or ask which one. */
    var open: Boolean = false
}

@InvokeArg
class WatchArgs {
    var packages: Array<String> = arrayOf()
}

@InvokeArg
class ProfileArgs {
    var profile: String = ""
}

@InvokeArg
class PickedArgs {
    var uri: String = ""
}

/**
 * Android-only bridge used from Rust (src/mobile.rs):
 * Google authorization, the notification-listener queue, and the app list.
 */
@TauriPlugin
class NativePlugin(private val activity: Activity) : Plugin(activity) {

    // ---------- Google (Identity Services AuthorizationClient) ----------

    /**
     * The interactive login in progress. A new login ends the previous one
     * (rejected at once); whatever arrives for an ended login is dropped.
     * Each login screen gets its own result callback (`launchForResult`), so
     * a screen's result only ever reaches the request that opened it.
     */
    private var loginInvoke: Invoke? = null

    /** False once a newer login replaced this one (its replies are dropped). */
    private fun live(invoke: Invoke) = loginInvoke === invoke

    private fun fail(invoke: Invoke, msg: String) {
        if (loginInvoke === invoke) loginInvoke = null
        invoke.reject(msg)
    }

    private fun done(invoke: Invoke, ret: JSObject) {
        if (loginInvoke === invoke) loginInvoke = null
        invoke.resolve(ret)
    }

    /**
     * Opens a login screen with a callback of its own. Tauri's
     * startActivityForResult keeps one callback per launcher, shared with
     * every other screen opened for a result (file pickers, other plugins, a
     * second login): a later screen takes it over and the earlier result
     * lands on the wrong request, or nowhere. A registry entry under a fresh
     * key cannot be taken over; it is removed once its result arrives.
     * The key is random, not a counter: when Android restores the app after
     * killing it, the registry comes back with the results of screens opened
     * before, and a counter starting over would hand one to a new request.
     */
    private fun <I> launchForResult(invoke: Invoke, contract: ActivityResultContract<I, ActivityResult>, input: I, onResult: (ActivityResult) -> Unit) {
        try {
            val registry = (activity as ComponentActivity).activityResultRegistry
            var launcher: ActivityResultLauncher<I>? = null
            launcher = registry.register("selfmanager.google.login.${UUID.randomUUID()}", contract) { result ->
                launcher?.unregister()
                onResult(result)
            }
            launcher.launch(input)
        } catch (e: Exception) {
            fail(invoke, e.message ?: "구글 로그인 창을 열지 못했습니다")
        }
    }

    @Command
    fun googleAuthorize(invoke: Invoke) {
        val args = invoke.parseArgs(AuthArgs::class.java)
        if (args.interactive) {
            loginInvoke?.reject("새 로그인 요청으로 이전 로그인이 취소됐습니다")
            loginInvoke = invoke
        }
        if (args.pickAccount) {
            // Without an account Google silently reuses the last one, so another
            // account could never be added. The system chooser needs no permission.
            val intent = AccountManager.newChooseAccountIntent(null, null, arrayOf("com.google"), null, null, null, null)
            launchForResult(invoke, ActivityResultContracts.StartActivityForResult(), intent) { result ->
                if (!live(invoke)) return@launchForResult
                val name = result.data?.getStringExtra(AccountManager.KEY_ACCOUNT_NAME)
                if (result.resultCode != Activity.RESULT_OK || name.isNullOrBlank()) {
                    fail(invoke, "구글 로그인이 취소됐습니다")
                } else {
                    authorize(invoke, args, name)
                }
            }
            return
        }
        authorize(invoke, args, args.account)
    }

    private fun authorize(invoke: Invoke, args: AuthArgs, account: String?) {
        val scopes = args.scopes.filter { it.startsWith("https://") }.map { Scope(it) }
        val builder = AuthorizationRequest.builder().setRequestedScopes(scopes)
        val chosen = account?.takeIf { it.isNotBlank() }
        chosen?.let { builder.setAccount(Account(it, "com.google")) }
        val request = builder.build()
        Identity.getAuthorizationClient(activity).authorize(request)
            .addOnSuccessListener { result ->
                // A replaced login (already rejected) opens no more screens.
                if (args.interactive && !live(invoke)) return@addOnSuccessListener
                if (result.hasResolution()) {
                    if (!args.interactive) {
                        fail(invoke, "구글 재로그인이 필요합니다")
                        return@addOnSuccessListener
                    }
                    // The consent screen; its result comes back to this request only.
                    val req = IntentSenderRequest.Builder(result.pendingIntent!!.intentSender).build()
                    launchForResult(invoke, ActivityResultContracts.StartIntentSenderForResult(), req) { r ->
                        onConsent(invoke, r, chosen)
                    }
                } else {
                    resolve(invoke, result, chosen)
                }
            }
            .addOnFailureListener { e ->
                if (args.interactive && !live(invoke)) return@addOnFailureListener
                fail(invoke, e.message ?: "authorization failed")
            }
    }

    /** The consent screen's answer for `invoke`, asked for `account`. */
    private fun onConsent(invoke: Invoke, result: ActivityResult, account: String?) {
        if (!live(invoke)) return
        if (result.resultCode != Activity.RESULT_OK) {
            fail(invoke, "구글 로그인이 취소됐습니다")
            return
        }
        try {
            val auth = Identity.getAuthorizationClient(activity).getAuthorizationResultFromIntent(result.data)
            resolve(invoke, auth, account)
        } catch (e: Exception) {
            fail(invoke, e.message ?: "authorization failed")
        }
    }

    /**
     * Drops a token from Play services' cache. authorize() keeps handing out a
     * cached token, even one Google no longer accepts (revoked, or expired
     * before the app expected); once cleared, the next authorize() gets a new one.
     */
    @Command
    fun googleClearToken(invoke: Invoke) {
        val token = invoke.parseArgs(ClearTokenArgs::class.java).token
        if (token.isBlank()) {
            invoke.resolve(JSObject())
            return
        }
        // A blocking call: never on the main thread.
        Thread {
            try {
                GoogleAuthUtil.clearToken(activity, token)
                invoke.resolve(JSObject())
            } catch (e: Exception) {
                invoke.reject(e.message ?: "clear token failed")
            }
        }.start()
    }

    /** Replies with the token and the account it was asked for (if one was). */
    private fun resolve(invoke: Invoke, r: AuthorizationResult, account: String?) {
        val token = r.accessToken
        if (token.isNullOrEmpty()) {
            fail(invoke, "access token 없음")
            return
        }
        val ret = JSObject()
        ret.put("accessToken", token)
        account?.let { ret.put("account", it) }
        done(invoke, ret)
    }

    // ---------- Notification listener ----------

    @Command
    fun setWatchedPackages(invoke: Invoke) {
        val args = invoke.parseArgs(WatchArgs::class.java)
        NotificationStore.setWatched(activity, args.packages.toSet())
        invoke.resolve(JSObject())
    }

    @Command
    fun drainNotifications(invoke: Invoke) {
        val args = invoke.parseArgs(ProfileArgs::class.java)
        val items = JSArray()
        for (n in NotificationStore.drain(activity, args.profile)) items.put(n)
        val ret = JSObject()
        ret.put("items", items)
        invoke.resolve(ret)
    }

    @Command
    fun ackNotifications(invoke: Invoke) {
        NotificationStore.ack(activity, invoke.parseArgs(ProfileArgs::class.java).profile)
        invoke.resolve(JSObject())
    }

    @Command
    fun notificationAccess(invoke: Invoke) {
        val flat = Settings.Secure.getString(activity.contentResolver, "enabled_notification_listeners") ?: ""
        val me = ComponentName(activity, NotificationListener::class.java).flattenToString()
        val granted = flat.split(":").any { TextUtils.equals(it, me) }
        val ret = JSObject()
        ret.put("granted", granted)
        invoke.resolve(ret)
    }

    @Command
    fun openNotificationSettings(invoke: Invoke) {
        activity.startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        invoke.resolve(JSObject())
    }

    /** Apps that posted notifications recently (most useful candidates first). */
    @Command
    fun recentPackages(invoke: Invoke) {
        val arr = JSArray()
        val pm = activity.packageManager
        for (pkg in NotificationStore.recent(activity)) {
            val label = try { pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString() } catch (e: Exception) { pkg }
            arr.put(JSObject().put("package", pkg).put("label", label))
        }
        invoke.resolve(JSObject().put("apps", arr))
    }

    /**
     * Launcher apps (visible without QUERY_ALL_PACKAGES via the <queries> entry
     * in the manifest), each with a small icon so the list can be scanned by eye.
     * Off the main thread: hundreds of icons would freeze the app for seconds.
     */
    @Command
    fun listApps(invoke: Invoke) {
        thread {
            try {
                invoke.resolve(JSObject().put("apps", launcherApps()))
            } catch (e: Exception) {
                invoke.reject(e.message ?: "앱 목록을 읽지 못했습니다")
            }
        }
    }

    private fun launcherApps(): JSArray {
        val pm = activity.packageManager
        val intent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val apps = pm.queryIntentActivities(intent, PackageManager.MATCH_ALL)
            .distinctBy { it.activityInfo.packageName }
            .filter { it.activityInfo.packageName != activity.packageName }
            .map { Triple(it.activityInfo.packageName, it.loadLabel(pm).toString(), it) }
            .sortedBy { it.second }
        val arr = JSArray()
        for ((pkg, label, info) in apps) {
            val o = JSObject().put("package", pkg).put("label", label)
            iconOf(info.loadIcon(pm))?.let { o.put("icon", it) }
            arr.put(o)
        }
        return arr
    }

    /** A 48px PNG data URL of an app icon, or null if it can't be drawn. */
    private fun iconOf(d: android.graphics.drawable.Drawable): String? = try {
        val size = 48
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        d.setBounds(0, 0, size, size)
        d.draw(Canvas(bmp))
        val out = java.io.ByteArrayOutputStream()
        bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
        "data:image/png;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    } catch (e: Exception) {
        null
    }

    // ---------- Files ----------

    /**
     * Copies a file the user picked (a content:// address, which only Android
     * can open) into the cache, for Rust to read and delete. The name comes from
     * the other app, so it is only reported; the copy gets a name of its own.
     */
    @Command
    fun copyPicked(invoke: Invoke) {
        val uri = Uri.parse(invoke.parseArgs(PickedArgs::class.java).uri)
        thread {
            val copy = File(File(activity.cacheDir, "import"), UUID.randomUUID().toString())
            try {
                copy.parentFile?.mkdirs()
                val input = activity.contentResolver.openInputStream(uri) ?: throw IOException("파일을 열 수 없습니다")
                input.use { from -> copy.outputStream().use { from.copyTo(it) } }
                invoke.resolve(JSObject().put("path", copy.path).put("name", nameOf(uri)))
            } catch (e: Exception) {
                copy.delete()
                invoke.reject(e.message ?: "파일을 읽지 못했습니다")
            }
        }
    }

    /** The name a picked file is shown under; without one, the end of its address. */
    private fun nameOf(uri: Uri): String {
        val shown = try {
            activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        } catch (e: Exception) {
            null // Some apps answer no questions about their files.
        }
        return shown?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment ?: "녹음"
    }

    /** A copy the user can find: where it is, for opening it and for the message. */
    private class Saved(val uri: Uri, val place: String)

    /**
     * Saves a copy of an app file where the user finds it, and with `open`
     * shows it in the default app (or lets the user pick one).
     * Android 10+ puts it straight into Download. Older ones need a storage
     * permission for that: asked for only when a file is opened by a tap;
     * refused, or for a plain save, the system's save screen asks for the place.
     */
    @Command
    fun saveToDownloads(invoke: Invoke) {
        val args = invoke.parseArgs(SaveArgs::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            saveInBackground(invoke, args) { toMediaStore(args) }
        } else if (args.open) {
            withStoragePermission { granted ->
                if (granted) saveInBackground(invoke, args) { toDownloadFolder(args) } else askWhere(invoke, args)
            }
        } else {
            askWhere(invoke, args)
        }
    }

    private fun askWhere(invoke: Invoke, args: SaveArgs) {
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(typeOf(args))
            .putExtra(Intent.EXTRA_TITLE, args.name)
        startActivityForResult(invoke, intent, "onSaveDocument")
    }

    @ActivityCallback
    fun onSaveDocument(invoke: Invoke, result: ActivityResult) {
        val uri = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || uri == null) {
            invoke.reject("저장을 취소했습니다")
            return
        }
        val args = invoke.parseArgs(SaveArgs::class.java)
        saveInBackground(invoke, args) {
            activity.contentResolver.openOutputStream(uri).use { out -> File(args.path).inputStream().use { it.copyTo(out!!) } }
            Saved(uri, args.name)
        }
    }

    /** Copies off the main thread (a big file would freeze the app), then opens the copy if asked to. */
    private fun saveInBackground(invoke: Invoke, args: SaveArgs, save: () -> Saved) {
        thread {
            try {
                val saved = save()
                if (args.open && !view(saved.uri, typeOf(args))) {
                    invoke.reject("저장했지만 이 파일을 열 수 있는 앱이 없습니다 (${saved.place})")
                } else {
                    invoke.resolve(JSObject().put("place", saved.place))
                }
            } catch (e: Exception) {
                invoke.reject(e.message ?: "파일을 저장하지 못했습니다")
            }
        }
    }

    /**
     * Android itself opens the user's default app for the type, or asks which
     * one ("한 번만" / "항상"). No app takes the type: any app may be picked.
     */
    private fun view(uri: Uri, mime: String): Boolean {
        for (type in listOf(mime, "*/*").distinct()) {
            try {
                activity.startActivity(
                    Intent(Intent.ACTION_VIEW)
                        .setDataAndType(uri, type)
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                )
                return true
            } catch (e: ActivityNotFoundException) {
                // Next, wider type.
            }
        }
        return false
    }

    /** The file's type; one stored without a type (many PC files) gets it from its extension. */
    private fun typeOf(args: SaveArgs): String {
        val unknown = "application/octet-stream"
        if (args.mime.isNotBlank() && args.mime != unknown) return args.mime
        val ext = args.name.substringAfterLast('.', "").lowercase()
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: unknown
    }

    /** `old` holds the same bytes as `src`: a copy saved before and not changed since. */
    private fun isCopy(src: File, old: () -> InputStream?): Boolean = try {
        old()?.buffered(1 shl 16)?.use { x ->
            src.inputStream().buffered(1 shl 16).use { y ->
                var i = x.read()
                while (i >= 0 && i == y.read()) i = x.read()
                i < 0 && y.read() < 0
            }
        } ?: false
    } catch (e: IOException) {
        false // Gone or unreadable: not a copy to open again.
    }

    /** "a.pdf" as "a" and ".pdf": a number for a taken name goes between them. */
    private fun split(name: String): Pair<String, String> {
        val dot = name.lastIndexOf('.').let { if (it < 0) name.length else it }
        return name.substring(0, dot) to name.substring(dot)
    }

    /** `name` itself, or numbered because it was taken: "a (1).pdf". */
    private fun numbered(name: String): Regex {
        val (stem, ext) = split(name)
        val number = "( \\(\\d+\\))?"
        return Regex(Regex.escape(stem) + number + Regex.escape(ext) + number)
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun toMediaStore(args: SaveArgs): Saved {
        val src = File(args.path)
        val resolver = activity.contentResolver
        val table = MediaStore.Downloads.EXTERNAL_CONTENT_URI
        // Opened before: that copy again, also when Android had to number its name
        // ("a (1).pdf"). Without a permission this lists only files this app saved.
        if (args.open) {
            val mine = numbered(args.name)
            val columns = arrayOf(MediaStore.Downloads._ID, MediaStore.Downloads.DISPLAY_NAME)
            resolver.query(table, columns, "${MediaStore.Downloads.SIZE} = ?", arrayOf(src.length().toString()), null)?.use { c ->
                while (c.moveToNext()) {
                    val name = c.getString(1) ?: continue
                    val uri = ContentUris.withAppendedId(table, c.getLong(0))
                    if (mine.matches(name) && isCopy(src) { resolver.openInputStream(uri) }) return Saved(uri, "다운로드/$name")
                }
            }
        }
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, args.name)
            put(MediaStore.Downloads.MIME_TYPE, typeOf(args))
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = resolver.insert(table, values) ?: throw Exception("다운로드 폴더에 파일을 만들 수 없습니다")
        try {
            resolver.openOutputStream(uri).use { out -> src.inputStream().use { it.copyTo(out!!) } }
            values.clear()
            values.put(MediaStore.Downloads.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
        } catch (e: Exception) {
            resolver.delete(uri, null, null) // No half-written file left behind.
            throw e
        }
        // Android numbers a name that is taken: "a (1).pdf".
        val name = resolver.query(uri, arrayOf(MediaStore.Downloads.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }
        return Saved(uri, "다운로드/" + (name ?: args.name))
    }

    /**
     * Writes `src` to `file` unless that name is taken (then false). Download is
     * shared with other apps, which can swap the file behind a name at any
     * moment. So the name is used once: O_EXCL creates and opens in one step,
     * and everything after goes through that open file. A failed copy is emptied
     * and left there, as deleting goes by name and could hit another app's file.
     */
    private fun writeNew(src: File, file: File): Boolean {
        src.inputStream().use { input ->
            if ((file.parentFile?.usableSpace ?: 0L) < src.length()) throw IOException("저장 공간이 부족합니다")
            val fd = try {
                Os.open(file.path, OsConstants.O_CREAT or OsConstants.O_EXCL or OsConstants.O_WRONLY, 0b110_110_000)
            } catch (e: ErrnoException) {
                if (e.errno == OsConstants.EEXIST) return false
                throw e
            }
            try {
                // Unbuffered, and it does not own fd: closed below, once.
                input.copyTo(FileOutputStream(fd))
            } catch (e: Exception) {
                try {
                    Os.ftruncate(fd, 0)
                } catch (_: ErrnoException) {
                    // The copy's own error is the one to report.
                }
                throw e
            } finally {
                Os.close(fd)
            }
        }
        return true
    }

    /** Android 9 and older, with the storage permission. */
    @Suppress("DEPRECATION") // The replacement (MediaStore.Downloads) starts at Android 10.
    private fun toDownloadFolder(args: SaveArgs): Saved {
        val src = File(args.path)
        val dir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        dir.mkdirs()
        // Every copy is looked at before anything is written: opening one again
        // needs no free space, whatever number its name has.
        val mine = numbered(args.name)
        var file = dir.listFiles()?.firstOrNull { f ->
            mine.matches(f.name) && f.isFile && f.length() == src.length() && isCopy(src) { f.inputStream() }
        }
        if (file == null) {
            val (stem, ext) = split(args.name)
            var next = File(dir, args.name)
            var n = 1
            while (!writeNew(src, next)) next = File(dir, "$stem (${n++})$ext")
            file = next
            // Lists it in the phone's file and download apps.
            MediaScannerConnection.scanFile(activity, arrayOf(file.path), arrayOf(typeOf(args)), null)
        }
        return Saved(FileProvider.getUriForFile(activity, activity.packageName + ".fileprovider", file), "다운로드/" + file.name)
    }

    /** Asks once if needed; `then` gets whether it is allowed. Own registry key, as in `launchForResult`. */
    private fun withStoragePermission(then: (Boolean) -> Unit) {
        val permission = Manifest.permission.WRITE_EXTERNAL_STORAGE
        if (ContextCompat.checkSelfPermission(activity, permission) == PackageManager.PERMISSION_GRANTED) return then(true)
        var launcher: ActivityResultLauncher<String>? = null
        launcher = (activity as ComponentActivity).activityResultRegistry
            .register("selfmanager.storage.${UUID.randomUUID()}", ActivityResultContracts.RequestPermission()) { granted ->
                launcher?.unregister()
                then(granted)
            }
        launcher.launch(permission)
    }
}
