package dev.zed.gpui;

import android.app.NativeActivity;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.os.IBinder;
import android.text.InputType;
import android.view.RoundedCorner;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

import java.util.List;

/**
 * The activity of a GPUI app that needs the window's insets or the soft keyboard.
 *
 * <p>An app names this class as its activity in the manifest, or subclasses it. When
 * the native platform starts, it registers the natives below on this class, or on the
 * nearest superclass that declares them, so a subclass needs no declarations of its own.
 * NativeActivity loads the app's library from {@code android.app.lib_name}; this class
 * does not load it. With a plain NativeActivity the app runs, but gets no insets and no
 * keyboard.
 *
 * <p>The insets go to the native side in physical pixels: the safe area (system bars and
 * display cutouts), the keyboard, and on API 31 and later the rounded corner radii. The
 * native side asks for the keyboard to be shown or hidden. The keyboard's text does not
 * reach the app yet.
 *
 * <p>On API 30 and later the window is edge to edge, so the keyboard does not resize it
 * and the keyboard is an inset. On API 26 to 29 the window keeps the default: adjustResize
 * resizes it when the keyboard shows, so the keyboard inset stays 0, and the safe area is
 * the window's system window insets, which are 0 because the window is laid out between
 * the bars.
 *
 * <p>Adapted from gpui-mobile, used under its Apache-2.0 license option.
 */
public class GpuiActivity extends NativeActivity {
    /** The delay between the window gaining focus and a wanted keyboard showing, so the window settles. */
    private static final long SHOW_AFTER_FOCUS_MS = 60;

    /**
     * The alpha of the input proxy. Not 0, which would hide the view from the autofill
     * service that a later change may use.
     */
    private static final float PROXY_ALPHA = 0.01f;

    /** The view the keyboard connects to, created in onCreate. */
    private InputProxy inputProxy;

    /**
     * Whether the app wants the keyboard. {@link #showSoftKeyboard} sets it and
     * {@link #hideSoftKeyboard} clears it.
     */
    private boolean keyboardWanted;

    /** Shows the keyboard after the window's focus comes, if it is still wanted. */
    private final Runnable showWhenFocused = () -> {
        if (keyboardWanted) showKeyboardNow();
    };

    // setDecorFitsSystemWindows is deprecated in the API 35 SDK, where Android 15 enforces
    // edge to edge for apps targeting 35. It still decides the layout on API 30 to 34.
    @SuppressWarnings("deprecation")
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (Build.VERSION.SDK_INT >= 30) getWindow().setDecorFitsSystemWindows(false);
        inputProxy = new InputProxy();
        inputProxy.setAlpha(PROXY_ALPHA);
        addContentView(inputProxy, new ViewGroup.LayoutParams(1, 1));
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            reportInsets(insets);
            return view.onApplyWindowInsets(insets);
        });
        if (Build.VERSION.SDK_INT >= 30) setInsetsAnimationCallback(decor);
    }

    @Override public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        // The IME ignores a request made before the window has focus, so a wanted keyboard
        // is shown once the focus comes back.
        if (hasFocus && keyboardWanted) inputProxy.postDelayed(showWhenFocused, SHOW_AFTER_FOCUS_MS);
    }

    /** Reports the insets while the keyboard animates. API 30 and later. */
    private void setInsetsAnimationCallback(View decor) {
        decor.setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(
                WindowInsetsAnimation.Callback.DISPATCH_MODE_STOP) {
            @Override public WindowInsets onProgress(WindowInsets insets,
                    List<WindowInsetsAnimation> runningAnimations) {
                reportInsets(insets);
                return insets;
            }

            @Override public void onEnd(WindowInsetsAnimation animation) {
                // The values at rest are exact, so the animation's end reports them again.
                reportInsets(getWindow().getDecorView().getRootWindowInsets());
            }
        });
    }

    /**
     * Reports the current insets. The native side calls this once it has registered its
     * methods, since the insets may have been reported before that. Any thread.
     */
    public void refreshInsets() {
        runOnUiThread(() -> reportInsets(getWindow().getDecorView().getRootWindowInsets()));
    }

    /**
     * Shows the soft keyboard for the focused field. Any thread. If the window has no focus
     * yet, the keyboard is shown when it gets the focus.
     */
    public void showSoftKeyboard() {
        runOnUiThread(() -> {
            keyboardWanted = true;
            if (getWindow().getDecorView().hasWindowFocus()) showKeyboardNow();
        });
    }

    /** Hides the soft keyboard. Any thread. */
    public void hideSoftKeyboard() {
        runOnUiThread(() -> {
            keyboardWanted = false;
            inputProxy.removeCallbacks(showWhenFocused);
            IBinder token = inputProxy.getWindowToken();
            InputMethodManager imm = getSystemService(InputMethodManager.class);
            if (imm != null && token != null) imm.hideSoftInputFromWindow(token, 0);
            inputProxy.clearFocus();
        });
    }

    /** Gives the proxy the focus and asks the IME to show. UI thread, with the window focused. */
    private void showKeyboardNow() {
        inputProxy.requestFocus();
        InputMethodManager imm = getSystemService(InputMethodManager.class);
        if (imm == null) return;
        imm.restartInput(inputProxy);
        imm.showSoftInput(inputProxy, InputMethodManager.SHOW_IMPLICIT);
    }

    /**
     * Sends the insets to the native side: the safe area as left, top, right and bottom, the
     * keyboard in the same order, then the corner radii as top-left, top-right, bottom-right
     * and bottom-left. Values are physical pixels. Rust reads them in this order.
     */
    @SuppressWarnings("deprecation")
    private void reportInsets(WindowInsets insets) {
        if (insets == null) return;
        int[] values = new int[12];
        if (Build.VERSION.SDK_INT >= 30) {
            putInsets(values, 0, insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout()));
            putInsets(values, 4, insets.getInsets(WindowInsets.Type.ime()));
        } else {
            // The keyboard resizes the window on these versions, so it is not an inset.
            values[0] = insets.getSystemWindowInsetLeft();
            values[1] = insets.getSystemWindowInsetTop();
            values[2] = insets.getSystemWindowInsetRight();
            values[3] = insets.getSystemWindowInsetBottom();
        }
        if (Build.VERSION.SDK_INT >= 31) {
            values[8] = cornerRadius(insets, RoundedCorner.POSITION_TOP_LEFT);
            values[9] = cornerRadius(insets, RoundedCorner.POSITION_TOP_RIGHT);
            values[10] = cornerRadius(insets, RoundedCorner.POSITION_BOTTOM_RIGHT);
            values[11] = cornerRadius(insets, RoundedCorner.POSITION_BOTTOM_LEFT);
        }
        pushInsets(values);
    }

    private static void putInsets(int[] values, int start, Insets insets) {
        values[start] = insets.left;
        values[start + 1] = insets.top;
        values[start + 2] = insets.right;
        values[start + 3] = insets.bottom;
    }

    /** The radius of one corner, or 0 where the display's corner is square or unknown. API 31 and later. */
    private static int cornerRadius(WindowInsets insets, int position) {
        RoundedCorner corner = insets.getRoundedCorner(position);
        return corner == null ? 0 : corner.getRadius();
    }

    /**
     * Calls the native side. The natives are registered on the app's own thread after
     * NativeActivity has loaded the library, so an early report throws UnsatisfiedLinkError.
     * The native side asks for the insets again once it has registered them (refreshInsets),
     * so the early value is not needed.
     */
    private void pushInsets(int[] values) {
        try {
            nativeInsets(values);
        } catch (UnsatisfiedLinkError notRegisteredYet) {
            // Dropped: refreshInsets reports the current insets after the registration.
        }
    }

    /**
     * The view the soft keyboard connects to. It has no text and is not drawn. It takes the
     * focus when the keyboard is shown, and its input connection is a plain one for now.
     */
    private final class InputProxy extends View {
        InputProxy() {
            super(GpuiActivity.this);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
            outAttrs.inputType = InputType.TYPE_CLASS_TEXT;
            outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            return new BaseInputConnection(this, false);
        }
    }

    /**
     * The insets, as sent by {@link #pushInsets}: the safe area left, top, right and bottom,
     * the keyboard left, top, right and bottom, then the corner radii top-left, top-right,
     * bottom-right and bottom-left. Physical pixels.
     */
    private static native void nativeInsets(int[] insets);
}
