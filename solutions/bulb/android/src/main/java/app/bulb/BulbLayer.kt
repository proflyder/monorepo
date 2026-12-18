package app.bulb

import android.content.res.AssetManager
import android.opengl.GLES30 as GL
import java.nio.ByteBuffer
import java.nio.ByteOrder

class BulbLayer private constructor(assets: AssetManager, name: String, private val vertices: Int) : java.io.Closeable {
    constructor(assets: AssetManager, ribbon: Boolean = false) : this(assets, if (ribbon) "ribbon" else "tide", if (ribbon) 3 else 72)

    companion object {
        fun spill(assets: AssetManager): BulbLayer = BulbLayer(assets, "spill", 3)
    }

    private var program = GL.glCreateProgram()
    private val ubo = IntArray(1)
    private val data = ByteBuffer.allocateDirect(256).order(ByteOrder.nativeOrder()).asFloatBuffer()
    init {
        val ok = IntArray(1)
        try {
            for ((type, suffix) in listOf(GL.GL_VERTEX_SHADER to "vert", GL.GL_FRAGMENT_SHADER to "frag")) {
                val source = assets.open("bulb/$name.$suffix").bufferedReader().use { it.readText() }
                val shader = GL.glCreateShader(type)
                try {
                    GL.glShaderSource(shader, source)
                    GL.glCompileShader(shader)
                    GL.glGetShaderiv(shader, GL.GL_COMPILE_STATUS, ok, 0)
                    check(ok[0] != 0) { GL.glGetShaderInfoLog(shader) }
                    GL.glAttachShader(program, shader)
                } finally { GL.glDeleteShader(shader) }
            }
            GL.glLinkProgram(program)
            GL.glGetProgramiv(program, GL.GL_LINK_STATUS, ok, 0)
            check(ok[0] != 0) { GL.glGetProgramInfoLog(program) }
            GL.glGetProgramiv(program, GL.GL_ACTIVE_UNIFORM_BLOCKS, ok, 0)
            for (i in 0 until ok[0]) GL.glUniformBlockBinding(program, i, 0)
            GL.glGenBuffers(1, ubo, 0)
            GL.glBindBuffer(GL.GL_UNIFORM_BUFFER, ubo[0])
            GL.glBufferData(GL.GL_UNIFORM_BUFFER, 256, null, GL.GL_DYNAMIC_DRAW)
        } catch (e: Throwable) { close(); throw e }
    }
    fun draw(snapshot: FloatArray) {
        require(snapshot.size == 64)
        check(program != 0)
        data.clear()
        data.put(snapshot)
        data.flip()
        GL.glUseProgram(program)
        GL.glBindBufferBase(GL.GL_UNIFORM_BUFFER, 0, ubo[0])
        GL.glBufferSubData(GL.GL_UNIFORM_BUFFER, 0, 256, data)
        GL.glDisable(GL.GL_DEPTH_TEST)
        GL.glDisable(GL.GL_CULL_FACE)
        GL.glEnable(GL.GL_BLEND)
        GL.glBlendEquation(GL.GL_FUNC_ADD)
        GL.glBlendFunc(GL.GL_ONE, GL.GL_ONE_MINUS_SRC_ALPHA)
        GL.glDrawArrays(GL.GL_TRIANGLES, 0, vertices)
    }
    override fun close() {
        if (program == 0) return
        GL.glDeleteBuffers(1, ubo, 0)
        GL.glDeleteProgram(program)
        program = 0
    }
}
