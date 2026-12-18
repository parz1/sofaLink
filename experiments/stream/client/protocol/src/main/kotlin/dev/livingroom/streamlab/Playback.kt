package dev.livingroom.streamlab

import org.json.JSONObject
import org.json.JSONArray

sealed interface Directive {
    class Probe(val id: String, val request: String) : Directive
    class Start(val session: String, val extras: Map<String, Any>) : Directive
    class Stop(val session: String) : Directive
}

/** Observed client state for the host. A stop request alone is never evidence of cleanup. */
class Playback internal constructor() {
    var desired: String? = null
        private set
    private var session = ""
    private var running = false
    private var stopped = ""
    private var probe: Directive.Probe? = null
    private var capabilities: JSONObject? = null

    fun probed(request: Directive.Probe, result: String) {
        if (probe === request) capabilities = JSONObject(result)
    }

    fun running(id: String, value: Boolean) {
        if (id == session && (!value || desired == id)) running = value
    }

    fun stopped(id: String) {
        if (id != session) return
        running = false
        desired = null
        stopped = id
    }

    internal fun report(data: JSONObject) {
        data.put("client_session", session)
            .put("client_running", running)
            .put("client_stopped_session", stopped)
        val id = probe?.id ?: return
        val result = capabilities ?: return
        data.put("probe_complete", id)
        if (result.has("error")) data.put("probe_error", result.getString("error"))
        else data.put("probe", JSONArray().put(id).put(result))
    }

    internal fun apply(phase: String, action: JSONObject?): Directive? {
        if (action?.optString("kind") == "probe") {
            val id = action.getString("id")
            if (probe?.id == id) return null
            capabilities = null
            return Directive.Probe(id, action.getJSONObject("request").toString()).also { probe = it }
        }
        if (action?.optString("kind") == "stop") {
            val id = action.getString("session")
            if (id == stopped || (session != id && desired != null)) return null
            session = id
            desired = null
            return Directive.Stop(id)
        }
        if (phase == "idle" || phase == "faulted") {
            return desired?.let { desired = null; Directive.Stop(it) }
        }
        if (phase != "starting_client" && phase != "recovering") return null
        if (action?.optString("kind") != "start") return null
        val id = action.getString("session")
        if (id == session) return null
        val extras = action.getJSONObject("extras")
        require(id.isNotBlank() && extras.getString("sessionId") == id && extras.getBoolean("managed"))
        val values = extras.keys().asSequence().associateWith { extras.get(it) }
        desired = id
        probe = null
        capabilities = null
        session = id
        stopped = ""
        running = false
        return Directive.Start(id, values)
    }
}
