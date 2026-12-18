package dev.livingroom.streamlab

import org.json.JSONObject

@ConsistentCopyVisibility
data class Command internal constructor(
    val name: String,
    internal val payload: String,
    internal val instance: String,
    internal val session: Long,
    internal val generation: Long,
    internal val connection: Long
)

data class Screen(
    val connection: String = "请输入电脑地址与配对码",
    val phase: String = "",
    val message: String = "",
    val details: String = "",
    val commands: List<Command> = emptyList(),
    val connected: Boolean = false
)

class Request internal constructor(val address: String, val body: String, internal val command: Command?)

/** Single writer. The transport only receives serialized requests, never live state. */
class ControlSession(private val device: String, address: String, key: String) {
    var address = address
        private set
    var key = key
        private set
    var screen = if (key.isEmpty()) Screen() else Screen(connection = "正在连接电脑…")
        private set
    var playback = Playback()
        private set
    private var instance = ""
    private var pending: Command? = null
    private var flight: Request? = null
    private var pairCode = ""
    private var connection = 0L
    private var offeredRecovery: Command? = null
    private var suppressed: Pair<String, Long>? = null
    val submitting get() = pending != null || flight?.command != null

    private fun reset(endpoint: String, credential: String, message: String) {
        connection++
        address = endpoint
        key = credential
        pairCode = ""
        pending = null
        offeredRecovery = null
        flight = null
        instance = ""
        playback = Playback()
        screen = Screen(connection = message)
    }

    fun changeAddress(endpoint: String): Boolean {
        val next = endpoint.trim()
        if (!validAddress(next)) return false
        if (next == address && key.isNotEmpty()) reset(next, key, "正在重新连接电脑…")
        else reset(next, "", "请输入电脑显示的配对码")
        return true
    }

    fun forget() = reset(address, "", "请输入电脑地址与配对码")

    fun failed(request: Request, message: String = "电脑连接中断 · 正在重连") {
        if (flight !== request) return
        connection++
        flight = null
        pending = null
        offeredRecovery = null
        screen = screen.copy(connection = message, commands = emptyList(), connected = false)
    }

    fun pair(endpoint: String, code: String): Boolean {
        if (!validAddress(endpoint.trim()) || !code.trim().matches(Regex("[0-9]{6}"))) return false
        reset(endpoint.trim(), "", "正在配对…")
        pairCode = code.trim()
        return true
    }

    private fun validAddress(endpoint: String): Boolean {
        val parts = endpoint.substringBefore(':').split('.')
        return parts.size == 4 && parts.all {
            it.matches(Regex("[0-9]{1,3}")) && it.toInt() <= 255
        } && endpoint.substringAfter(':', "47990").toIntOrNull() in 1..65535
    }

    fun submit(command: Command): Boolean {
        if (submitting || command !in screen.commands) return false
        if (command.name == "stop" || command.name == "recover") {
            suppressed = command.instance to command.session
        }
        pending = command
        return true
    }

    fun nextRequest(foreground: Boolean = false): Request? {
        if (flight != null || address.isEmpty() || (key.isEmpty() && pairCode.isEmpty())) return null
        // A poll may have replaced the host, token or allowed actions since the click.
        // A lost stop response must never turn into a request to restart playback.
        val resume = offeredRecovery?.takeIf {
            foreground && pending == null && it in screen.commands &&
                (it.instance to it.session) != suppressed
        }
        if (resume != null) suppressed = resume.instance to resume.session
        offeredRecovery = null
        val command = pending?.takeIf { it in screen.commands } ?: resume
        pending = null
        val data = JSONObject().put("version", 1).put("device_id", device).put("key", key)
            .put("op", when {
                pairCode.isNotEmpty() -> "pair"
                command != null -> "command"
                else -> "poll"
            })
        if (pairCode.isNotEmpty()) data.put("pair_code", pairCode)
        else playback.report(data)
        if (command != null) {
            data.put("command", JSONObject(command.payload))
                .put("expected_instance", command.instance)
                .put("expected_token", JSONObject()
                    .put("session", command.session).put("generation", command.generation))
        }
        return Request(address, data.toString(), command).also { flight = it }
    }

    fun receive(request: Request, body: String): Directive? {
        if (flight !== request) return null
        val response = JSONObject(body)
        require(response.getInt("version") == 1)
        if (pairCode.isNotEmpty()) {
            val credential = response.optString("paired_key")
            reset(address, credential, if (credential.isEmpty()) response.optString("error", "配对失败")
                else "正在连接电脑…")
            return null
        }
        if (response.optBoolean("pairing_required")) {
            reset(address, "", "需要重新配对，请输入电脑显示的配对码")
            return null
        }
        if (!response.has("snapshot")) {
            failed(request, response.optString("error", "电脑状态暂不可用"))
            return null
        }
        val host = response.getString("instance")
        if (host != instance) {
            instance = host
            playback = Playback()
            connection++
        }
        val state = response.getJSONObject("snapshot")
        val token = state.getJSONObject("token")
        val available = state.getJSONArray("available_commands")
        val commands = List(available.length()) { i ->
            val data = available.getJSONObject(i)
            Command(data.getString("command"), data.toString(), instance,
                token.getLong("session"), token.getLong("generation"), connection)
        }
        val details = listOf("application", "host_audio", "issue").mapNotNull {
            state.optJSONObject(it)?.optString("message")?.takeIf(String::isNotBlank)
        }
        val phase = state.getString("phase")
        val directive = playback.apply(phase, response.optJSONObject("action"))
        offeredRecovery = commands.singleOrNull {
            it.name == "recover" && it.generation == 0L && phase == "degraded" &&
                response.optBoolean("resume_available") && request.command == null
        }
        val notice = if (response.isNull("error")) "已连接电脑" else response.getString("error")
        screen = Screen(notice, phase, state.getString("message"),
            details.joinToString("\n"), commands, connected = true)
        flight = null
        return directive
    }
}
