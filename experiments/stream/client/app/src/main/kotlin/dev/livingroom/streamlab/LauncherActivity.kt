package dev.livingroom.streamlab

import android.app.Activity
import android.app.AlertDialog
import android.content.res.ColorStateList
import android.graphics.Color
import android.os.Bundle
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast

internal val Command.label: String
    get() = when (name) {
        "start" -> "开始游戏"
        "stop" -> "结束会话"
        "retry" -> "重新开始"
        "recover" -> "恢复连接"
        else -> "请稍候…"
    }

/** Displays the commands allowed by the host, including their original session tokens. */
class LauncherActivity : Activity() {
    private val control by lazy { HostControl.get(this) }
    private lateinit var state: TextView
    private lateinit var details: TextView
    private lateinit var connection: TextView
    private lateinit var pairing: LinearLayout
    private lateinit var address: EditText
    private lateinit var code: EditText
    private lateinit var primary: Button
    private lateinit var end: Button
    private var previous: Command? = null

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        val root = FrameLayout(this).apply { setBackgroundColor(Color.rgb(17, 22, 30)) }
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(36, 24, 36, 24)
        }
        val display = resources.displayMetrics
        val width = minOf(display.widthPixels - 64, (620 * display.density).toInt())
        root.addView(content, FrameLayout.LayoutParams(width, -2, Gravity.CENTER))
        val mint = Color.rgb(138, 226, 210)
        content.addView(label(38, "sofaLink").apply { setTextColor(mint) })
        content.addView(label(20, "电脑游戏，坐下来玩。"))
        state = label(26)
        details = label(18)
        connection = label(15)
        content.addView(state)
        content.addView(details)
        content.addView(connection)

        pairing = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        address = field("电脑局域网 IP，例如 192.0.2.10").apply { setText(control.address) }
        code = field("电脑显示的 6 位配对码").apply {
            inputType = InputType.TYPE_CLASS_NUMBER
            isSaveEnabled = false
        }
        pairing.addView(address)
        pairing.addView(code)
        pairing.addView(Button(this).apply {
            text = "连接并配对"
            setOnClickListener {
                if (control.pair(address.text.toString(), code.text.toString())) code.text.clear()
                else notifyError("请输入电脑 IPv4 地址和 6 位配对码")
            }
        })
        content.addView(pairing)

        primary = Button(this).apply {
            textSize = 20f
            setOnFocusChangeListener { _, focused ->
                backgroundTintList = ColorStateList.valueOf(if (focused) mint else Color.rgb(42, 54, 67))
                setTextColor(if (focused) Color.rgb(17, 22, 30) else Color.WHITE)
            }
        }
        end = Button(this).apply { text = "结束会话" }
        content.addView(primary)
        content.addView(end)
        content.addView(Button(this).apply {
            text = "连接设置"
            setOnClickListener { settings() }
        })
        setContentView(root)
    }

    private fun label(size: Int, value: String = "") = TextView(this).apply {
        text = value
        textSize = size.toFloat()
        setTextColor(Color.WHITE)
        setPadding(0, 8, 0, 8)
    }

    private fun field(prompt: String) = EditText(this).apply {
        setTextColor(Color.WHITE)
        setHintTextColor(Color.LTGRAY)
        setSingleLine()
        hint = prompt
    }

    private fun notifyError(message: String) = Toast.makeText(this, message, Toast.LENGTH_SHORT).show()

    private fun settings() {
        val input = field("电脑地址").apply { setText(control.address) }
        AlertDialog.Builder(this).setTitle("电脑地址").setView(input)
            .setMessage("更改地址或端口后需要重新配对。")
            .setPositiveButton("保存地址") { _, _ ->
                if (control.address(input.text.toString())) address.setText(control.address)
                else notifyError("请输入有效的 IPv4 地址和端口")
            }
            .setNeutralButton("重新配对") { _, _ -> control.forget() }
            .setNegativeButton("取消", null).show()
    }

    override fun onResume() {
        super.onResume()
        previous = null
        control.resume(this)
    }

    override fun onPause() {
        control.pause(this)
        super.onPause()
    }

    internal fun render(screen: Screen, busy: Boolean, unpaired: Boolean) {
        connection.showText(screen.connection)
        pairing.visibility = if (unpaired) View.VISIBLE else View.GONE
        state.showText(when {
            unpaired -> "连接你的电脑"
            !screen.connected -> "最新会话状态暂不可用"
            else -> screen.message
        })
        details.showText(when {
            unpaired -> "输入电脑地址与电脑显示的配对码。"
            !screen.connected && screen.message.isNotEmpty() -> "上次状态：" + screen.message
            else -> screen.details
        })
        val keepOn = screen.phase !in listOf("", "idle", "faulted") && screen.connected
        window.setFlags(if (keepOn) WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON else 0,
            WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        val action = screen.commands.firstOrNull()
        primary.showText(action?.label ?: if (screen.connected) "请稍候…" else "等待电脑状态")
        primary.isEnabled = action != null && !busy
        primary.setOnClickListener { action?.let(control::submit) }
        val stop = screen.commands.firstOrNull { it.name == "stop" && it != action }
        end.visibility = if (stop != null) View.VISIBLE else View.GONE
        end.isEnabled = !busy
        end.setOnClickListener { stop?.let(control::submit) }
        if (primary.isEnabled && action != previous) primary.requestFocus()
        if (!busy) previous = action
    }

    private fun TextView.showText(value: String) {
        if (!value.contentEquals(text)) text = value
    }
}
