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
import android.util.Log
import java.util.concurrent.ConcurrentHashMap

/** USB HID devices through UsbManager: interrupt endpoints, no kernel driver needed. */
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
                ACTION_PERMISSION ->
                    if (intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)) attach(device)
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
        usb.deviceList.values.forEach(::consider)
    }

    fun consider(device: UsbDevice) {
        if (!Native.isSupportedUsb(device.vendorId, device.productId)) return
        if (usb.hasPermission(device)) {
            attach(device)
        } else {
            val intent = Intent(ACTION_PERMISSION).setPackage(ctx.packageName)
            val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            usb.requestPermission(device, PendingIntent.getBroadcast(ctx, device.deviceId, intent, flags))
        }
    }

    private fun attach(device: UsbDevice) {
        val name = device.productName ?: "USB-Gerät"
        Native.attach(device.deviceId.toLong(), device.vendorId, device.productId, false, name)
    }

    fun open(handle: Long): Boolean {
        val device = usb.deviceList.values.firstOrNull { it.deviceId.toLong() == handle } ?: return false
        val connection = usb.openDevice(device) ?: return false
        val iface = device.getInterface(0)
        if (!connection.claimInterface(iface, true)) {
            connection.close()
            return false
        }
        var input: UsbEndpoint? = null
        var output: UsbEndpoint? = null
        for (i in 0 until iface.endpointCount) {
            val ep = iface.getEndpoint(i)
            if (ep.type != UsbConstants.USB_ENDPOINT_XFER_INT) continue
            if (ep.direction == UsbConstants.USB_DIR_IN) input = ep else output = ep
        }
        if (input == null) {
            connection.releaseInterface(iface)
            connection.close()
            return false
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
        if (n < 0) Log.w(TAG, "USB-Schreiben fehlgeschlagen")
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
        private const val TAG = "messbar"
        private const val ACTION_PERMISSION = "io.github.tna76874.messbar.USB_PERMISSION"
    }
}

@Suppress("DEPRECATION")
private fun Intent.parcelableDevice(): UsbDevice? =
    if (Build.VERSION.SDK_INT >= 33) getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
    else getParcelableExtra(UsbManager.EXTRA_DEVICE)
