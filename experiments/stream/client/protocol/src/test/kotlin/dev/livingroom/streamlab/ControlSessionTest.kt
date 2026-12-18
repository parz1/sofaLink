package dev.livingroom.streamlab

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ControlSessionTest {
    private val tv = ControlSession("tv-1", "10.0.2.2:47990", "saved-key")

    private fun poll(instance: String = "host-a", generation: Int = 0) {
        val request = requireNotNull(tv.nextRequest())
        assertEquals("poll", JSONObject(request.body).getString("op"))
        tv.receive(request, """{
            "version":1,"instance":"$instance",
            "snapshot":{"phase":"idle","message":"准备就绪","token":{"session":3,"generation":$generation},
                "available_commands":[{"command":"start","activity":"desktop_stream"}]}}
        """)
    }

    private fun reconnect(allowed: Boolean = true, generation: Int = 0) {
        val poll = tv.nextRequest()!!
        tv.receive(poll, """{"version":1,"instance":"host-a","resume_available":$allowed,
            "snapshot":{"phase":"degraded","message":"断线","token":{"session":3,"generation":$generation},
            "available_commands":[{"command":"recover"},{"command":"stop"}]}}""")
    }

    @Test fun recentDisconnectResumesOnlyOnceAndOnlyInForeground() {
        reconnect()
        val hidden = tv.nextRequest(foreground = false)!!
        assertEquals("poll", JSONObject(hidden.body).getString("op"))
        tv.failed(hidden)
        reconnect()
        val resume = tv.nextRequest(foreground = true)!!
        val wire = JSONObject(resume.body)
        assertEquals("recover", wire.getJSONObject("command").getString("command"))
        assertEquals("host-a", wire.getString("expected_instance"))
        assertEquals(3, wire.getJSONObject("expected_token").getInt("session"))
        tv.failed(resume)
        reconnect()
        assertEquals("poll", JSONObject(tv.nextRequest(foreground = true)!!.body).getString("op"))
    }

    @Test fun explicitStopWinsAndDoesNotResumeOnLostReply() {
        reconnect()
        assertTrue(tv.submit(tv.screen.commands.last()))
        val stop = tv.nextRequest(foreground = true)!!
        assertEquals("stop", JSONObject(stop.body).getJSONObject("command").getString("command"))
        tv.failed(stop)
        reconnect()
        assertEquals("poll", JSONObject(tv.nextRequest(foreground = true)!!.body).getString("op"))
    }

    @Test fun noResumeWithoutOfferOrAfterGenerationChange() {
        reconnect(allowed = false)
        val expired = tv.nextRequest(foreground = true)!!
        assertEquals("poll", JSONObject(expired.body).getString("op"))
        tv.failed(expired)
        reconnect(generation = 1)
        assertEquals("poll", JSONObject(tv.nextRequest(foreground = true)!!.body).getString("op"))
    }

    @Test fun clickIsBoundToTheRenderedHostAndGeneration() {
        poll()
        val start = tv.screen.commands.single()
        assertTrue(tv.submit(start))
        assertFalse(tv.submit(start))
        val wire = JSONObject(tv.nextRequest()!!.body)
        assertEquals("command", wire.getString("op"))
        assertEquals("host-a", wire.getString("expected_instance"))
        assertEquals(3, wire.getJSONObject("expected_token").getInt("session"))
        assertEquals(0, wire.getJSONObject("expected_token").getInt("generation"))
        assertEquals("desktop_stream", wire.getJSONObject("command").getString("activity"))
    }

    @Test fun hostRestartDuringPollInvalidatesQueuedClick() {
        poll()
        val old = tv.screen.commands.single()
        val request = tv.nextRequest()!!
        assertTrue(tv.submit(old))
        tv.receive(request, """{"version":1,"instance":"host-b","snapshot":{
            "phase":"idle","message":"准备就绪","token":{"session":3,"generation":0},
            "available_commands":[{"command":"start","activity":"desktop_stream"}]}}""")
        assertFalse(tv.submit(old))
        assertEquals("poll", JSONObject(tv.nextRequest()!!.body).getString("op"))
    }

    @Test fun changingEndpointNeverForwardsCredentialsToAnotherComputer() {
        assertFalse(tv.changeAddress("10.0.0.259"))
        assertFalse(tv.changeAddress("10.0.0.2:65536"))
        assertTrue(tv.changeAddress(" 10.0.2.2:47990 "))
        assertEquals("saved-key", tv.key)
        val poll = tv.nextRequest()!!
        assertTrue(tv.changeAddress("10.0.2.2:48000"))
        tv.receive(poll, """{"version":1,"pairing_required":true}""")
        assertEquals("", tv.key)
        assertNull(tv.nextRequest())
        assertTrue(tv.pair(tv.address, "123456"))
        assertEquals("", JSONObject(tv.nextRequest()!!.body).getString("key"))
    }

    @Test fun latePairingReplyCannotOverwriteNewAddressOrCredentials() {
        assertTrue(tv.pair("10.0.2.2:50000", "000123"))
        val old = tv.nextRequest()!!
        assertEquals("000123", JSONObject(old.body).getString("pair_code"))
        assertTrue(tv.pair("10.0.2.2:51000", "456789"))
        val current = tv.nextRequest()!!
        tv.receive(old, """{"version":1,"paired_key":"obsolete"}""")
        assertEquals("", tv.key)
        tv.receive(current, """{"version":1,"paired_key":"fresh"}""")
        val poll = tv.nextRequest()!!
        assertEquals("10.0.2.2:51000", poll.address)
        assertEquals("fresh", JSONObject(poll.body).getString("key"))
        assertFalse(poll.body.contains("456789"))
    }

    @Test fun disconnectDropsClicksAndInvalidatesMenuEvenIfHostTokenIsUnchanged() {
        poll()
        val click = tv.screen.commands.single()
        val inFlight = tv.nextRequest()!!
        assertTrue(tv.submit(click))
        tv.failed(inFlight)
        assertTrue(tv.screen.commands.isEmpty())
        poll()
        assertFalse(tv.submit(click))
        assertTrue(tv.submit(tv.screen.commands.single()))
        tv.failed(tv.nextRequest()!!)
        assertEquals("poll", JSONObject(tv.nextRequest()!!.body).getString("op"))
    }

    private fun action(phase: String, action: String): Directive? {
        val request = tv.nextRequest()!!
        return tv.receive(request, """{"version":1,"instance":"host-a",
            "snapshot":{"phase":"$phase","message":"stream","token":{"session":4,"generation":0},
                "available_commands":[{"command":"stop"}]},"action":$action}""")
    }

    @Test fun stopAcknowledgementRequiresTheMatchingPlayerToClose() {
        val start = """{"kind":"start","session":"s2","extras":{"sessionId":"s2","managed":true}}"""
        assertTrue(action("starting_client", start) is Directive.Start)
        tv.playback.running("s2", true)
        assertNull(action("playing", start))
        assertNull(action("playing", """{"kind":"stop","session":"s1"}"""))
        assertTrue(action("stopping", """{"kind":"stop","session":"s2"}""") is Directive.Stop)
        val before = tv.nextRequest()!!
        assertTrue(JSONObject(before.body).getBoolean("client_running"))
        assertEquals("", JSONObject(before.body).optString("client_stopped_session"))
        tv.playback.stopped("s2")
        tv.failed(before)
        val after = JSONObject(tv.nextRequest()!!.body)
        assertFalse(after.getBoolean("client_running"))
        assertEquals("s2", after.getString("client_stopped_session"))
    }

    @Test fun capabilityReportBelongsToOneProbeAndIsNotReusedAfterRestart() {
        val probe = action("checking", """{"kind":"probe","id":"p1","request":{"version":1}}""")
            as Directive.Probe
        tv.playback.probed(probe, """{"version":1,"video":[]}""")
        val request = tv.nextRequest()!!
        val wire = JSONObject(request.body)
        assertEquals("p1", wire.getString("probe_complete"))
        assertEquals("p1", wire.getJSONArray("probe").getString(0))
        tv.receive(request, """{"version":1,"instance":"host-b","snapshot":{
            "phase":"checking","message":"","token":{"session":1,"generation":0},
            "available_commands":[]}}""")
        tv.playback.probed(probe, """{"error":"stale"}""")
        val next = JSONObject(tv.nextRequest()!!.body)
        assertFalse(next.has("probe"))
        assertEquals("", next.optString("probe_complete"))
    }
}
