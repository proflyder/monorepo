package app.bulb

import android.content.Context
import android.graphics.Color
import android.util.Base64
import android.webkit.WebView
import android.webkit.WebViewClient
import org.json.JSONObject

class BulbView(context: Context, private val onReady: (BulbView) -> Unit) : WebView(context) {
    private var active = false
    private var busy = false
    private var generation = 0
    private var sampleRate = 48000
    init {
        setBackgroundColor(Color.TRANSPARENT)
        settings.javaScriptEnabled = true
        settings.allowFileAccess = false
        settings.allowContentAccess = false
        settings.blockNetworkLoads = true
        webViewClient = object : WebViewClient() {
            override fun onPageFinished(view: WebView, url: String) {
                evaluateJavascript("!!window.BulbView") {
                    if (it == "true") {
                        active = true
                        onReady(this@BulbView)
                    }
                }
            }
        }
        val html = context.assets.open("Bulb-View.html").bufferedReader().use { it.readText() }
        loadDataWithBaseURL("https://bulb.invalid/", html, "text/html", "UTF-8", null)
    }

    fun setSourceGain(gain: Float) {
        require(gain in 0f..1f)
        check(active)
        evaluateJavascript("BulbView.gain($gain)", null)
    }

    fun reset(rate: Int) {
        require(rate == 44100 || rate == 48000)
        check(active)
        sampleRate = rate
        generation++
        busy = false
        evaluateJavascript("BulbView.reset($rate)", null)
    }

    fun offer(pcm: ByteArray, channels: Int): Boolean {
        require(channels in 1..2)
        val hop = sampleRate / 100 * channels * 2
        require(pcm.size in hop..(10 * hop) && pcm.size % hop == 0)
        if (!active || busy) return false
        busy = true
        val ticket = generation
        val encoded = Base64.encodeToString(pcm, Base64.NO_WRAP)
        evaluateJavascript("BulbView.pcm16('$encoded',$channels)") {
            if (generation == ticket) busy = false
        }
        return true
    }

    fun configure(scene: JSONObject, result: (Boolean) -> Unit) {
        check(active)
        val json = JSONObject.quote(scene.toString())
        evaluateJavascript("(()=>{try{BulbView.configure(JSON.parse($json));return true}catch(e){return false}})()") {
            result(it == "true")
        }
    }

    override fun destroy() {
        active = false
        generation++
        super.destroy()
    }
}
