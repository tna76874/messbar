package io.github.tna76874.messbar

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.content.Context
import android.os.Build
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

/** Bluetooth LE sensors through BluetoothGatt. Calls block (they run on Rust worker threads). */
@SuppressLint("MissingPermission")
class BleHost(private val ctx: Context) {
    private val adapter = (ctx.getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager).adapter
    private val handles = ConcurrentHashMap<String, Long>()
    private val devices = ConcurrentHashMap<Long, BluetoothDevice>()
    private val links = ConcurrentHashMap<Long, Link>()
    private val next = AtomicLong(FIRST_HANDLE)

    private inner class Link(val handle: Long) : BluetoothGattCallback() {
        var gatt: BluetoothGatt? = null
        var command: BluetoothGattCharacteristic? = null
        val ready = CountDownLatch(1)
        @Volatile var ok = false
        @Volatile var op: CountDownLatch? = null

        override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
            if (newState == BluetoothProfile.STATE_CONNECTED) {
                g.discoverServices()
            } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                ready.countDown()
                op?.countDown()
            }
        }

        override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
            val service = g.getService(SERVICE) ?: return ready.countDown()
            command = service.getCharacteristic(COMMAND)
            val response = service.getCharacteristic(RESPONSE) ?: return ready.countDown()
            g.setCharacteristicNotification(response, true)
            val cccd = response.getDescriptor(CCCD) ?: return ready.countDown()
            val enable = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
            if (Build.VERSION.SDK_INT >= 33) {
                g.writeDescriptor(cccd, enable)
            } else {
                @Suppress("DEPRECATION")
                cccd.value = enable
                @Suppress("DEPRECATION")
                g.writeDescriptor(cccd)
            }
        }

        override fun onDescriptorWrite(g: BluetoothGatt, d: BluetoothGattDescriptor, status: Int) {
            ok = status == BluetoothGatt.GATT_SUCCESS && command != null
            ready.countDown()
        }

        override fun onCharacteristicWrite(g: BluetoothGatt, c: BluetoothGattCharacteristic, status: Int) {
            op?.countDown()
        }

        override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic, value: ByteArray) {
            Native.deliver(handle, value)
        }

        @Deprecated("Android < 13")
        @Suppress("DEPRECATION")
        override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic) {
            if (Build.VERSION.SDK_INT < 33) Native.deliver(handle, c.value)
        }
    }

    /** Scan for `ms` milliseconds and attach every sensor found. */
    fun scan(ms: Long) {
        val scanner = adapter?.bluetoothLeScanner ?: return
        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                val name = result.scanRecord?.deviceName ?: result.device.name ?: return
                if (!name.startsWith(NAME_PREFIX)) return
                val handle = handles.getOrPut(result.device.address) { next.getAndIncrement() }
                devices[handle] = result.device
                Native.attach(handle, 0, 0, true, name)
            }
        }
        scanner.startScan(callback)
        Thread.sleep(ms.coerceIn(500, 30_000))
        scanner.stopScan(callback)
    }

    fun open(handle: Long): Boolean {
        val device = devices[handle] ?: return false
        val link = Link(handle)
        link.gatt = device.connectGatt(ctx, false, link, BluetoothDevice.TRANSPORT_LE)
        if (!link.ready.await(15, TimeUnit.SECONDS) || !link.ok) {
            link.gatt?.close()
            return false
        }
        links[handle] = link
        return true
    }

    fun write(handle: Long, data: ByteArray): Boolean {
        val link = links[handle] ?: return false
        val gatt = link.gatt ?: return false
        val c = link.command ?: return false
        val latch = CountDownLatch(1)
        link.op = latch
        val type = BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
        val started = if (Build.VERSION.SDK_INT >= 33) {
            gatt.writeCharacteristic(c, data, type) == BluetoothGatt.GATT_SUCCESS
        } else {
            @Suppress("DEPRECATION")
            c.value = data
            c.writeType = type
            @Suppress("DEPRECATION")
            gatt.writeCharacteristic(c)
        }
        return started && latch.await(3, TimeUnit.SECONDS)
    }

    fun close(handle: Long) {
        val link = links.remove(handle) ?: return
        link.gatt?.disconnect()
        link.gatt?.close()
    }

    companion object {
        const val FIRST_HANDLE = 1L shl 32
        private const val NAME_PREFIX = "GDX"
        private val SERVICE: UUID = UUID.fromString("d91714ef-28b9-4f91-ba16-f0d9a604f112")
        private val COMMAND: UUID = UUID.fromString("f4bf14a6-c7d5-4b6d-8aa8-df1a7c83adcb")
        private val RESPONSE: UUID = UUID.fromString("b41e6675-a329-40e0-aa01-44d2f444babe")
        private val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
    }
}
