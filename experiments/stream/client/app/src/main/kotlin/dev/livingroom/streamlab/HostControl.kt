package dev.livingroom.streamlab

import android.app.Application
import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.widget.Button
import android.widget.LinearLayout
import android.widget.Toast
import java.io.DataInputStream
import java.io.DataOutputStream
import java.lang.ref.WeakReference
import java.net.InetSocketAddress
import java.net.Socket
import java.util.UUID
import java.util.concurrent.Executors

class TvApplication : Application() {
    val control by lazy { HostControl(this) }
}

/** Main-thread owner of the TV connection. Only socket I/O and capability probes run off-thread. */
class HostControl internal constructor(private val context: Application) {
    companion object {
        @JvmStatic fun get(context: Context): HostControl {
            check(Looper.myLooper() == Looper.getMainLooper())
            return (context.applicationContext as TvApplication).control
        }
    }

    private val prefs = context.getSharedPreferences("sofalink-control", Context.MODE_PRIVATE)
    private val session = ControlSession(
        prefs.getString("deviceId", null) ?: UUID.randomUUID().toString().also {
            prefs.edit().putString("deviceId", it).apply()
        },
        prefs.getString("host", "").orEmpty(), prefs.getString("key", "").orEmpty()
    )
    private val main = Handler(Looper.getMainLooper())
    private val io = Executors.newSingleThreadExecutor { Thread(it, "sofalink-control") }
    private var home = WeakReference<LauncherActivity>(null)
    private var player = WeakReference<MainActivity>(null)
    private var launch: Directive.Start? = null
    private val tick = Runnable { poll() }
    private var busy = false
    private val expire = Runnable { closePlayer() }

    val address get() = session.address

    init { main.post(tick) }

    fun resume(activity: LauncherActivity) {
        home = WeakReference(activity)
        render()
        launchIfReady()
    }

    fun pause(activity: LauncherActivity) {
        if (home.get() === activity) home.clear()
    }

    fun pair(host: String, code: String): Boolean {
        if (!session.pair(host, code)) return false
        changedHost()
        return true
    }

    fun address(host: String): Boolean {
        if (!session.changeAddress(host)) return false
        changedHost()
        return true
    }

    fun forget() {
        session.forget()
        changedHost()
    }

    private fun changedHost() {
        closePlayer()
        save()
        render()
        schedule(0)
    }

    private fun save() {
        prefs.edit().putString("host", session.address)
            .putString("key", session.key.ifEmpty { null }).apply()
    }

    private fun render() {
        home.get()?.render(session.screen, session.submitting, session.key.isEmpty())
    }

    fun submit(command: Command) {
        if (session.submit(command)) {
            render()
            schedule(0)
        }
    }

    private fun schedule(delay: Long) {
        main.removeCallbacks(tick)
        if (!busy) main.postDelayed(tick, delay)
    }

    private fun poll() {
        val foreground = home.get()?.hasWindowFocus() == true || player.get()?.hasWindowFocus() == true
        val request = session.nextRequest(foreground) ?: return
        busy = true
        io.execute {
            val result = runCatching { exchange(request) }
            main.post {
                busy = false
                val previousKey = session.key
                val previousPlayback = session.playback
                val action = try {
                    session.receive(request, result.getOrThrow())
                } catch (_: Exception) {
                    session.failed(request)
                    null
                }
                if (previousKey != session.key) save()
                if (previousPlayback !== session.playback) closePlayer()
                if (session.screen.connected) {
                    main.removeCallbacks(expire)
                    main.postDelayed(expire, 3500)
                }
                when (action) {
                    is Directive.Probe -> probe(action)
                    is Directive.Start -> {
                        launch = action
                        launchIfReady()
                    }
                    is Directive.Stop -> {
                        closePlayer()
                        session.playback.stopped(action.session)
                    }
                    null -> Unit
                }
                render()
                schedule(if (session.submitting) 0 else 250)
            }
        }
    }

    private fun probe(action: Directive.Probe) {
        busy = true
        io.execute {
            val result = try {
                requireNotNull(MediaCapabilities.query(context, action.request).getString("capabilities"))
            } catch (_: Exception) {
                """{"error":"无法完成电视音视频能力探测"}"""
            }
            main.post {
                session.playback.probed(action, result)
                busy = false
                schedule(0)
            }
        }
    }

    private fun launchIfReady() {
        val start = launch ?: return
        val activity = home.get() ?: player.get() ?: return
        if (start.session != session.playback.desired || !session.screen.connected) return
        launch = null
        val intent = Intent(activity, MainActivity::class.java)
        for ((name, value) in start.extras) {
            when (value) {
                is Boolean -> intent.putExtra(name, value)
                is Number -> intent.putExtra(name, value.toInt())
                is String -> intent.putExtra(name, value)
            }
        }
        activity.startActivity(intent)
        closePlayer()
    }

    fun attach(activity: MainActivity): Boolean {
        val id = activity.intent.getStringExtra("sessionId") ?: return false
        if (session.playback.desired != id) return false
        player = WeakReference(activity)
        return true
    }

    fun running(activity: MainActivity, value: Boolean) {
        if (player.get() === activity) {
            session.playback.running(activity.intent.getStringExtra("sessionId") ?: return, value)
        }
    }

    fun stop(activity: MainActivity) {
        if (player.get() === activity) {
            session.screen.commands.firstOrNull { it.name == "stop" }?.let(::submit)
        }
    }

    fun menu(activity: MainActivity) {
        if (player.get() !== activity) return
        val actions = session.screen.commands.filter { it.name == "stop" || it.name == "recover" }
        // Each remote action owns its focus. A selected ListView row can lose
        // selection as the player gives up pointer capture to the dialog.
        val list = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            val padding = (16 * resources.displayMetrics.density).toInt()
            setPadding(padding, padding, padding, padding)
        }
        val dialog = AlertDialog.Builder(activity).setTitle("sofaLink 会话").setView(list).create()
        fun row(title: String, action: () -> Unit) = Button(activity).apply {
            text = title
            isFocusableInTouchMode = true
            setOnClickListener {
                dialog.dismiss()
                if (player.get() === activity) action()
            }
            list.addView(this, LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
        }
        val resume = row("继续游玩") {}
        for (command in actions) {
            row(command.label) {
                if (command in session.screen.commands && !session.submitting) submit(command)
                else Toast.makeText(activity, "会话状态已变化，请重新打开菜单", Toast.LENGTH_SHORT).show()
            }
        }
        dialog.setOnShowListener { resume.requestFocus() }
        dialog.show()
    }

    private fun closePlayer() {
        launch = null
        val old = player.get() ?: return
        old.endManagedStream()
        player.clear()
    }
}

private fun exchange(request: Request): String = Socket().use { socket ->
    val host = request.address.substringBefore(':')
    val port = request.address.substringAfter(':', "47990").toInt()
    socket.connect(InetSocketAddress(host, port), 800)
    socket.soTimeout = 1200
    socket.tcpNoDelay = true
    val bytes = request.body.toByteArray()
    require(bytes.size in 1..65536)
    DataOutputStream(socket.getOutputStream()).apply {
        writeInt(bytes.size)
        write(bytes)
        flush()
    }
    val input = DataInputStream(socket.getInputStream())
    val size = input.readInt()
    require(size in 1..65536)
    ByteArray(size).also { input.readFully(it) }.toString(Charsets.UTF_8)
}
