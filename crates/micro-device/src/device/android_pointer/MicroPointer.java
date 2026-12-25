import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.MotionEvent;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.lang.reflect.Method;

public final class MicroPointer {
    public static void main(String[] args) throws Exception {
        Class<?> managerClass;
        try { managerClass = Class.forName("android.hardware.input.InputManagerGlobal"); }
        catch (ClassNotFoundException unavailable) { managerClass = Class.forName("android.hardware.input.InputManager"); }
        Object manager = managerClass.getDeclaredMethod("getInstance").invoke(null);
        Method inject = managerClass.getMethod("injectInputEvent", InputEvent.class, int.class);
        System.out.println("READY");
        BufferedReader input = new BufferedReader(new InputStreamReader(System.in));
        long downTime = 0;
        float x = 0, y = 0;
        boolean pressed = false;
        try {
            String line;
            while ((line = input.readLine()) != null) {
                String[] parts = line.trim().split(" ");
                if (parts.length != 3) { System.out.println("1"); continue; }
                int phase = Integer.parseInt(parts[0]);
                x = Float.parseFloat(parts[1]);
                y = Float.parseFloat(parts[2]);
                if (phase == 0) {
                    if (pressed) inject(inject, manager, downTime, MotionEvent.ACTION_UP, x, y);
                    downTime = SystemClock.uptimeMillis();
                    pressed = true;
                } else if (!pressed || phase < 1 || phase > 2) {
                    System.out.println("1");
                    continue;
                }
                int action = phase == 0 ? MotionEvent.ACTION_DOWN : phase == 1 ? MotionEvent.ACTION_MOVE : MotionEvent.ACTION_UP;
                boolean ok = inject(inject, manager, downTime, action, x, y);
                if (phase == 2) pressed = false;
                System.out.println(ok ? "0" : "1");
            }
        } finally {
            if (pressed) inject(inject, manager, downTime, MotionEvent.ACTION_UP, x, y);
        }
    }

    private static boolean inject(Method method, Object manager, long downTime, int action, float x, float y) throws Exception {
        MotionEvent event = MotionEvent.obtain(downTime, SystemClock.uptimeMillis(), action, x, y, 0);
        event.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        try { return (Boolean) method.invoke(manager, event, 2); }
        finally { event.recycle(); }
    }
}
