package io.github.tna76874.messbar

/**
 * Called from Rust (any thread) to move bytes. Handles below [BleHost.FIRST_HANDLE]
 * are USB device ids, the others Bluetooth devices.
 */
object Bridge {
    lateinit var usb: UsbHost
    lateinit var ble: BleHost

    private fun isBle(handle: Long) = handle >= BleHost.FIRST_HANDLE

    @JvmStatic
    fun open(handle: Long): Boolean =
        runCatching { if (isBle(handle)) ble.open(handle) else usb.open(handle) }.getOrDefault(false)

    @JvmStatic
    fun write(handle: Long, data: ByteArray): Boolean =
        runCatching { if (isBle(handle)) ble.write(handle, data) else usb.write(handle, data) }.getOrDefault(false)

    @JvmStatic
    fun close(handle: Long) {
        runCatching { if (isBle(handle)) ble.close(handle) else usb.close(handle) }
    }

    /** A front-end asked for a device search: refresh USB, scan BLE. */
    @JvmStatic
    fun scan(timeoutMs: Long) {
        runCatching { usb.refresh() }
        runCatching { ble.scan(timeoutMs) }
    }
}
