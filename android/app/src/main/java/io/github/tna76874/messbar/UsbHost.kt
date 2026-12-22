package io.github.tna76874.messbar

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import android.os.Build
import java.util.concurrent.ConcurrentHashMap

/**
 * USB devices through UsbManager, no kernel driver needed: HID devices with
 * interrupt endpoints, others with a pair of bulk endpoints.
 */
class UsbHost(private val ctx: Context) {
    private val usb = ctx.getSystemService(Context.USB_SERVICE) as UsbManager
    private val open = ConcurrentHashMap<Long, Conn>()

    private class Conn(
        val connection: UsbDeviceConnection,
        val iface: UsbInterface,
        val input: UsbEndpoint,
        val output: UsbEndpoint?,
    ) {
        @Volatile var running = true
        var reader: Thread? = null
    }

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val device = intent.parcelableDevice() ?: return
            when (intent.action) {
                ACTION_PERMISSION -> {
                    // Asked directly: the extra is missing on some devices.
                    val granted = usb.hasPermission(device)
                    Native.note("USB ${describe(device)}: Zugriff ${if (granted) "erlaubt" else "abgelehnt"}")
                    if (granted) attach(device)
                }
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> consider(device)
                UsbManager.ACTION_USB_DEVICE_DETACHED -> {
                    close(device.deviceId.toLong())
                    Native.detach(device.deviceId.toLong())
                }
            }
        }
    }

    fun register() {
        val filter = IntentFilter().apply {
            addAction(ACTION_PERMISSION)
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        if (Build.VERSION.SDK_INT >= 33) {
            ctx.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            @Suppress("UnspecifiedRegisterReceiverFlag")
            ctx.registerReceiver(receiver, filter)
        }
        refresh()
    }

    /** Attach every supported device; ask for permission where needed. */
    fun refresh() {
        val devices = usb.deviceList.values
        if (devices.isEmpty()) {
            Native.note("USB: Android meldet kein Gerät (OTG-Adapter, Kabel, Stromversorgung des Geräts prüfen)")
        }
        devices.forEach(::consider)
    }

    private fun describe(d: UsbDevice) =
        "%04x:%04x %s".format(d.vendorId, d.productId, name(d))

    private fun name(d: UsbDevice) =
        Native.usbName(d.vendorId, d.productId, d.productName ?: "") ?: "USB-Gerät"

    fun consider(device: UsbDevice) {
        if (!Native.isSupportedUsb(device.vendorId, device.productId)) {
            // Known ones appear in the list all the same, no access needed.
            attach(device)
            Native.note("USB ${describe(device)}: wird nicht unterstützt")
            return
        }
        if (usb.hasPermission(device)) {
            attach(device)
        } else {
            Native.note("USB ${describe(device)}: frage nach Zugriff")
            val intent = Intent(ACTION_PERMISSION).setPackage(ctx.packageName)
            val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            usb.requestPermission(device, PendingIntent.getBroadcast(ctx, device.deviceId, intent, flags))
        }
    }

    private fun attach(device: UsbDevice) {
        Native.attach(device.deviceId.toLong(), device.vendorId, device.productId, false, name(device))
    }

    /** Interface with its input and output (HID devices may lack the latter). */
    private fun endpoints(device: UsbDevice): Triple<UsbInterface, UsbEndpoint, UsbEndpoint?>? {
        for (type in intArrayOf(UsbConstants.USB_ENDPOINT_XFER_INT, UsbConstants.USB_ENDPOINT_XFER_BULK)) {
            for (i in 0 until device.interfaceCount) {
                val iface = device.getInterface(i)
                val all = (0 until iface.endpointCount).map(iface::getEndpoint).filter { it.type == type }
                val input = all.firstOrNull { it.direction == UsbConstants.USB_DIR_IN } ?: continue
                val output = all.firstOrNull { it.direction == UsbConstants.USB_DIR_OUT }
                // Without output only HID devices can be written to.
                if (output == null && type == UsbConstants.USB_ENDPOINT_XFER_BULK) continue
                return Triple(iface, input, output)
            }
        }
        return null
    }

    private fun refuse(device: UsbDevice, why: String): Boolean {
        Native.note("USB ${describe(device)}: $why")
        return false
    }

    fun open(handle: Long): Boolean {
        val device = usb.deviceList.values.firstOrNull { it.deviceId.toLong() == handle } ?: return false
        if (!usb.hasPermission(device)) return refuse(device, "kein Zugriff erlaubt")
        val (iface, input, output) = endpoints(device) ?: return refuse(device, "keine passenden Endpunkte")
        val connection = usb.openDevice(device) ?: return refuse(device, "lässt sich nicht öffnen")
        if (!connection.claimInterface(iface, true)) {
            connection.close()
            return refuse(device, "ist durch ein anderes Programm belegt")
        }
        val conn = Conn(connection, iface, input, output)
        conn.reader = Thread({
            val buf = ByteArray(input.maxPacketSize)
            while (conn.running) {
                val n = connection.bulkTransfer(input, buf, buf.size, 200)
                if (n > 0) Native.deliver(handle, buf.copyOf(n))
            }
        }, "messbar-usb-$handle").apply { isDaemon = true; start() }
        open[handle] = conn
        return true
    }

    fun write(handle: Long, data: ByteArray): Boolean {
        val c = open[handle] ?: return false
        val n = if (c.output != null) {
            c.connection.bulkTransfer(c.output, data, data.size, 1000)
        } else {
            // HID SET_REPORT (output report, id 0) over the control pipe.
            c.connection.controlTransfer(0x21, 0x09, 0x0200, c.iface.id, data, data.size, 1000)
        }
        if (n < 0) Native.note("USB: Schreiben fehlgeschlagen")
        return n >= 0
    }

    fun close(handle: Long) {
        val c = open.remove(handle) ?: return
        c.running = false
        c.reader?.join(500)
        c.connection.releaseInterface(c.iface)
        c.connection.close()
    }

    companion object {
        private const val ACTION_PERMISSION = "io.github.tna76874.messbar.USB_PERMISSION"
    }
}

@Suppress("DEPRECATION")
private fun Intent.parcelableDevice(): UsbDevice? =
    if (Build.VERSION.SDK_INT >= 33) getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
    else getParcelableExtra(UsbManager.EXTRA_DEVICE)
