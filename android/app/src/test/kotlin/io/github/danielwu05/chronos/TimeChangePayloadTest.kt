package io.github.danielwu05.chronos

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Test

class TimeChangePayloadTest {

    @Test
    fun timeChangedPayloadIncludesTimeZoneId() {
        val payload = ChronosPlatformChannel.buildTimeChangedPayload(
            action = Intent.ACTION_TIMEZONE_CHANGED,
            elapsedRealtimeMs = 12345L,
            wallNowSecs = 1750000000L,
            bootCount = 2L,
            timeZoneId = "Asia/Tokyo"
        )
        assertEquals("time_changed", payload["type"])
        assertEquals(Intent.ACTION_TIMEZONE_CHANGED, payload["action"])
        assertEquals("Asia/Tokyo", payload["timeZoneId"])
    }

    @Test
    fun monotonicClockInfoPayloadIncludesTimeZoneId() {
        val payload = ChronosPlatformChannel.buildMonotonicClockInfoPayload(
            elapsedRealtimeMs = 12345L,
            wallNowSecs = 1750000000L,
            bootCount = 2L,
            timeZoneId = "Asia/Tokyo"
        )
        assertEquals(12345L, payload["elapsedRealtimeMs"])
        assertEquals(1750000000L, payload["wallNowSecs"])
        assertEquals(2L, payload["bootCount"])
        assertEquals("Asia/Tokyo", payload["timeZoneId"])
    }
}
