package dev.livingroom.streamlab;

import android.app.Activity;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.Bundle;
import android.view.Choreographer;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.WindowManager;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import org.json.JSONArray;
import org.json.JSONObject;

/** Shell-only control for the virtual display, with no network, decoder or audio. */
public final class SurfaceProbeActivity extends Activity
        implements SurfaceHolder.Callback, Choreographer.FrameCallback {
    private final Paint paint = new Paint();
    private final JSONArray posts = new JSONArray();
    private SurfaceHolder holder;
    private long startNs;
    private int seconds;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN |
                             WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        seconds = getIntent().getBooleanExtra("sustained", false) ? 56 : 16;
        deleteFile("surface-probe.json");
        SurfaceView view = new SurfaceView(this);
        holder = view.getHolder();
        android.view.Display.Mode mode = getDisplay().getMode();
        holder.setFixedSize(getIntent().getIntExtra("width", mode.getPhysicalWidth()),
                            getIntent().getIntExtra("height", mode.getPhysicalHeight()));
        holder.addCallback(this);
        paint.setColor(0xff368fc6);
        setContentView(view);
    }

    @Override public void surfaceCreated(SurfaceHolder surface) {
        startNs = System.nanoTime();
        Choreographer.getInstance().postFrameCallback(this);
    }
    @Override public void surfaceChanged(SurfaceHolder h, int format, int w, int height) {}
    @Override public void surfaceDestroyed(SurfaceHolder surface) {
        Choreographer.getInstance().removeFrameCallback(this);
    }

    @Override public void doFrame(long frameTimeNs) {
        Canvas canvas = holder.lockHardwareCanvas();
        int width = canvas.getWidth(), height = canvas.getHeight();
        try {
            canvas.drawColor(0xff101b2c);
            int x = (posts.length() * 17) % width;
            canvas.drawRect(x, 0, x + width / 8f, height, paint);
        } finally {
            holder.unlockCanvasAndPost(canvas);
        }
        long now = System.nanoTime();
        posts.put(now);
        if (now - startNs < seconds * 1_000_000_000L) {
            Choreographer.getInstance().postFrameCallback(this);
            return;
        }
        try (FileOutputStream out = openFileOutput("surface-probe.json", MODE_PRIVATE)) {
            JSONObject sample = new JSONObject().put("startNs", startNs).put("endNs", now)
                    .put("width", width).put("height", height).put("posts", posts);
            out.write(sample.toString().getBytes(StandardCharsets.UTF_8));
        } catch (Exception e) {
            throw new IllegalStateException("Cannot save surface timings", e);
        }
    }
}
