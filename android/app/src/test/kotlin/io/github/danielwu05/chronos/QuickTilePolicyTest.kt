package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import javax.xml.parsers.DocumentBuilderFactory

class QuickTilePolicyTest {

    // --- política do toque ---

    @Test
    fun inativo_comMotor_inicia() {
        assertEquals(
            TileTapAction.START,
            QuickTilePolicy.onTap(phase = "OFF", antiCheatActive = false, dartEngineAlive = true)
        )
    }

    @Test
    fun inativo_comAntiBurlaAtivo_aindaInicia() {
        assertEquals(
            TileTapAction.START,
            QuickTilePolicy.onTap(phase = "OFF", antiCheatActive = true, dartEngineAlive = true)
        )
    }

    @Test
    fun focoAtivo_antiBurlaPermitindo_para() {
        assertEquals(
            TileTapAction.STOP,
            QuickTilePolicy.onTap(phase = "FOCUS", antiCheatActive = false, dartEngineAlive = true)
        )
    }

    @Test
    fun focoAtivo_antiBurlaProibindo_abreApp() {
        assertEquals(
            TileTapAction.OPEN_APP,
            QuickTilePolicy.onTap(phase = "FOCUS", antiCheatActive = true, dartEngineAlive = true)
        )
    }

    @Test
    fun pausaAtiva_seguoMesmaRegraDoFoco() {
        assertEquals(
            TileTapAction.STOP,
            QuickTilePolicy.onTap(phase = "BREAK", antiCheatActive = false, dartEngineAlive = true)
        )
        assertEquals(
            TileTapAction.OPEN_APP,
            QuickTilePolicy.onTap(phase = "BREAK", antiCheatActive = true, dartEngineAlive = true)
        )
    }

    @Test
    fun motorDartAusente_sempreAbreApp() {
        for (phase in listOf("OFF", "FOCUS", "BREAK")) {
            for (antiCheat in listOf(false, true)) {
                assertEquals(
                    "phase=$phase antiCheat=$antiCheat",
                    TileTapAction.OPEN_APP,
                    QuickTilePolicy.onTap(phase, antiCheat, dartEngineAlive = false)
                )
            }
        }
    }

    @Test
    fun acaoPendente_inativoInicia_ativoPara() {
        assertEquals("start", QuickTilePolicy.pendingActionFor("OFF"))
        assertEquals("stop", QuickTilePolicy.pendingActionFor("FOCUS"))
        assertEquals("stop", QuickTilePolicy.pendingActionFor("BREAK"))
    }

    // --- subtítulo ---

    @Test
    fun subtitulo_foco_mmss() {
        assertEquals("20:34", QuickTilePolicy.subtitle("FOCUS", 1234L, sdkInt = 29))
        assertEquals("25:00", QuickTilePolicy.subtitle("FOCUS", 1500L, sdkInt = 34))
    }

    @Test
    fun subtitulo_pausa_prefixo() {
        assertEquals("Pausa 04:05", QuickTilePolicy.subtitle("BREAK", 245L, sdkInt = 30))
    }

    @Test
    fun subtitulo_semSubtituloAbaixoDaApi29() {
        assertNull(QuickTilePolicy.subtitle("FOCUS", 1234L, sdkInt = 28))
        assertNull(QuickTilePolicy.subtitle("BREAK", 245L, sdkInt = 26))
    }

    @Test
    fun subtitulo_inativoNaoTem() {
        assertNull(QuickTilePolicy.subtitle("OFF", 0L, sdkInt = 34))
    }

    @Test
    fun subtitulo_restanteNegativoViraZero() {
        assertEquals("00:00", QuickTilePolicy.subtitle("FOCUS", -5L, sdkInt = 34))
    }

    @Test
    fun ativo_soParaFocoEPausa() {
        assertTrue(QuickTilePolicy.isActive("FOCUS"))
        assertTrue(QuickTilePolicy.isActive("BREAK"))
        assertEquals(false, QuickTilePolicy.isActive("OFF"))
        assertEquals(false, QuickTilePolicy.isActive("qualquer"))
    }

    // --- resposta do Dart ---

    @Test
    fun resultadoDoDart_leMapa() {
        val r = TileDartResult.fromMap(
            mapOf("success" to false, "error" to "anti_cheat", "phase" to "FOCUS", "remainingSeconds" to 600)
        )
        assertNotNull(r)
        assertEquals(false, r!!.success)
        assertEquals("anti_cheat", r.error)
        assertEquals("FOCUS", r.phase)
        assertEquals(600L, r.remainingSeconds)
    }

    @Test
    fun resultadoDoDart_mapaNuloOuInvalido() {
        assertNull(TileDartResult.fromMap(null))
        assertNull(TileDartResult.fromMap("x"))
    }

    // --- manifesto ---

    @Test
    fun manifesto_declaraTileServiceComPermissaoEExportado() {
        val file = File("src/main/AndroidManifest.xml")
        assertTrue("manifesto não encontrado em ${file.absolutePath}", file.exists())
        val doc = DocumentBuilderFactory.newInstance().apply { isNamespaceAware = true }
            .newDocumentBuilder().parse(file)
        val androidNs = "http://schemas.android.com/apk/res/android"
        val services = doc.getElementsByTagName("service")
        var found = false
        for (i in 0 until services.length) {
            val el = services.item(i) as org.w3c.dom.Element
            if (el.getAttributeNS(androidNs, "name") == ".PomodoroTileService") {
                found = true
                assertEquals(
                    "android.permission.BIND_QUICK_SETTINGS_TILE",
                    el.getAttributeNS(androidNs, "permission")
                )
                assertEquals("true", el.getAttributeNS(androidNs, "exported"))
                val actions = el.getElementsByTagName("action")
                var hasQsTile = false
                for (j in 0 until actions.length) {
                    val a = actions.item(j) as org.w3c.dom.Element
                    if (a.getAttributeNS(androidNs, "name") == "android.service.quicksettings.action.QS_TILE") {
                        hasQsTile = true
                    }
                }
                assertTrue("falta a action QS_TILE", hasQsTile)
            }
        }
        assertTrue("PomodoroTileService não declarado no manifesto", found)
    }
}
