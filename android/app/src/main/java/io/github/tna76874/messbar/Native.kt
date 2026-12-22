package io.github.tna76874.messbar

/** Functions of libmessbar.so (crates/messbar-android). */
object Native {
    init {
        System.loadLibrary("messbar")
    }

    /** Starts the station on 127.0.0.1; returns the port or -1. Saves to [dataDir]. */
    external fun start(port: Int, demo: Boolean, dataDir: String): Int

    /**
     * A device is available. For BLE vendor/product are ignored. False if it is
     * unknown; known ones are listed even if they cannot be used yet.
     */
    external fun attach(handle: Long, vendorId: Int, productId: Int, ble: Boolean, name: String): Boolean

    external fun detach(handle: Long)

    /** One USB input report or BLE notification. */
    external fun deliver(handle: Long, data: ByteArray)

    /** Line for the diagnostic recording. */
    external fun note(text: String)

    /** Name to show, from what the device reports (may be empty) and the known ids. */
    external fun usbName(vendorId: Int, productId: Int, reported: String): String?

    external fun isSupportedUsb(vendorId: Int, productId: Int): Boolean
}
