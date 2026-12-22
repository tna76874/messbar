package io.github.tna76874.messbar

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.MediaStore
import android.util.Base64
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.webkit.WebResourceRequest
import android.webkit.WebViewClient
import android.widget.Toast
import java.io.File
import java.net.URL
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.concurrent.thread

/**
 * Runs the station (Rust) in-process and shows its web UI. USB and Bluetooth
 * are handled by [UsbHost] and [BleHost], which feed the bytes to Rust.
 */
class MainActivity : Activity() {
    private lateinit var web: WebView
    private var fileCallback: ValueCallback<Array<Uri>>? = null
    private var cameraRequest: PermissionRequest? = null
    private var station = ""

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Bridge.usb = UsbHost(applicationContext)
        Bridge.ble = BleHost(applicationContext)

        web = WebView(this)
        web.settings.javaScriptEnabled = true
        web.settings.domStorageEnabled = true
        // The camera picture for scanning a QR code starts by itself.
        web.settings.mediaPlaybackRequiresUserGesture = false
        web.webViewClient = object : WebViewClient() {
            /** Links to other sites (vendors' descriptions) open in the browser. */
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                if (request.url.host == "127.0.0.1") return false
                runCatching { startActivity(Intent(Intent.ACTION_VIEW, request.url)) }
                return true
            }
        }
        web.webChromeClient = object : WebChromeClient() {
            /** Camera for scanning the QR code of a group; only for the own page. */
            override fun onPermissionRequest(request: PermissionRequest) {
                val camera = arrayOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE)
                if (request.origin.host != "127.0.0.1" || !request.resources.contentEquals(camera)) {
                    request.deny()
                } else if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                    request.grant(camera)
                } else {
                    cameraRequest?.deny()
                    cameraRequest = request
                    requestPermissions(arrayOf(Manifest.permission.CAMERA), ASK_CAMERA)
                }
            }

            override fun onPermissionRequestCanceled(request: PermissionRequest) {
                if (cameraRequest == request) cameraRequest = null
            }

            /** "Datei öffnen" and "Katalog laden". */
            override fun onShowFileChooser(
                view: WebView,
                callback: ValueCallback<Array<Uri>>,
                params: FileChooserParams,
            ): Boolean {
                fileCallback?.onReceiveValue(null)
                fileCallback = callback
                // The file types have no MIME type of their own: offer all files.
                val pick = Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                return try {
                    @Suppress("DEPRECATION")
                    startActivityForResult(pick, PICK_FILE)
                    true
                } catch (e: ActivityNotFoundException) {
                    fileCallback = null
                    false
                }
            }
        }
        web.setDownloadListener { url, _, _, _, _ -> saveDownload(url) }
        setContentView(web)

        requestPermissionsIfNeeded()

        val port = Native.start(0, true, filesDir.absolutePath)
        if (port <= 0) {
            Toast.makeText(this, "Messstation konnte nicht starten", Toast.LENGTH_LONG).show()
            return
        }
        Bridge.usb.register()
        station = "http://127.0.0.1:$port/"
        web.loadUrl(station + invitation(intent))
    }

    /** Scanned with the camera app: the page asks before it joins the group. */
    private fun invitation(intent: Intent): String {
        val link = intent.data?.takeIf { it.scheme == "messbar" && it.host == "verbund" }
        return link?.encodedQuery?.let { "#verbund?$it" } ?: ""
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, results)
        if (requestCode != ASK_CAMERA) return
        val request = cameraRequest ?: return
        cameraRequest = null
        if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            request.grant(arrayOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE))
        } else {
            request.deny()
        }
    }

    @Deprecated("Activity result of the file chooser")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == PICK_FILE) {
            fileCallback?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(resultCode, data))
            fileCallback = null
        } else {
            @Suppress("DEPRECATION")
            super.onActivityResult(requestCode, resultCode, data)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val invitation = invitation(intent)
        if (invitation.isNotEmpty() && station.isNotEmpty()) web.loadUrl(station + invitation)
        // USB_DEVICE_ATTACHED while running
        Bridge.usb.refresh()
    }

    @Deprecated("Back navigation inside the web UI")
    override fun onBackPressed() {
        if (web.canGoBack()) web.goBack() else @Suppress("DEPRECATION") super.onBackPressed()
    }

    private fun requestPermissionsIfNeeded() {
        val wanted = if (Build.VERSION.SDK_INT >= 31) {
            arrayOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
        } else {
            arrayOf(Manifest.permission.ACCESS_FINE_LOCATION)
        }
        val missing = wanted.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isNotEmpty()) requestPermissions(missing.toTypedArray(), 1)
    }

    /** Downloads of the station (CSV export, diagnostic recording): fetch and store in Downloads. */
    private fun saveDownload(url: String) {
        thread {
            val result = runCatching {
                val bytes = if (url.startsWith("data:")) dataUrl(url) else URL(url).readBytes()
                val stamp = SimpleDateFormat("yyyy-MM-dd_HH-mm-ss", Locale.ROOT).format(Date())
                val diag = url.contains("/api/trace")
                val name = if (diag) "messbar-diagnose-$stamp.txt" else "messung-$stamp.csv"
                if (Build.VERSION.SDK_INT >= 29) {
                    val values = ContentValues().apply {
                        put(MediaStore.Downloads.DISPLAY_NAME, name)
                        put(MediaStore.Downloads.MIME_TYPE, if (diag) "text/plain" else "text/csv")
                        put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Messbar")
                    }
                    val uri: Uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                        ?: error("Speichern nicht möglich")
                    contentResolver.openOutputStream(uri)!!.use { it.write(bytes) }
                    "Download/Messbar/$name"
                } else {
                    val dir = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)!!
                    File(dir, name).writeBytes(bytes)
                    File(dir, name).path
                }
            }
            runOnUiThread {
                val msg = result.fold({ "Gespeichert: $it" }, { "Export fehlgeschlagen: ${it.message}" })
                Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
            }
        }
    }

    /** Content of a data URL, percent-encoded or base64. */
    private fun dataUrl(url: String): ByteArray {
        val (head, body) = url.split(",", limit = 2)
        // Uri.decode keeps '+' as it is, unlike URLDecoder.
        val text = Uri.decode(body)
        return if (head.endsWith(";base64")) Base64.decode(text, Base64.DEFAULT) else text.toByteArray()
    }

    private companion object {
        const val PICK_FILE = 2
        const val ASK_CAMERA = 3
    }
}
