/* Windows input for Tantei's SwitchRecomp backend (AGPL-3.0). */
#include <windowsx.h>

enum { INPUT_DESKTOP, INPUT_TOUCH, INPUT_CLASSIC };
enum { TAP_MS = 85 };
enum { CLICK_IDLE, CLICK_NEW, CLICK_SAMPLED };
enum { AIM_IDLE, AIM_CONFIRM, AIM_REFRESH, AIM_MOVE };
static int input_profile;
static u64 keymap(WPARAM key);
static SRWLOCK input_lock = SRWLOCK_INIT;
static struct {
    u64 held[256];
    u64 recent[256];
    ULONGLONG expires[256];
    int pointer_x, pointer_y;
    int drag_x, drag_y;
    int dragging, touching;
    ULONGLONG touch_until;
    int pointer_known, moved;
    int click_stage, click_x, click_y;
    int aim_x, aim_y, aim_stage;
} input_state;

static void input_reset(void) {
    AcquireSRWLockExclusive(&input_lock);
    memset(&input_state, 0, sizeof input_state);
    ReleaseSRWLockExclusive(&input_lock);
}

static void input_set_locked(unsigned key, u64 mask, int down) {
    if (down && !input_state.held[key]) {
        input_state.moved = 0;
        if (key != VK_LBUTTON && (mask & 3)) input_state.click_stage = CLICK_IDLE;
        /* The message pump can receive a complete tap between two game frames. */
        input_state.recent[key] = mask;
        input_state.expires[key] = GetTickCount64() + TAP_MS;
    }
    input_state.held[key] = down ? mask : 0;
}

static void input_set(unsigned key, u64 mask, int down) {
    if (!mask || key >= 256) return;
    AcquireSRWLockExclusive(&input_lock);
    input_set_locked(key, mask, down);
    ReleaseSRWLockExclusive(&input_lock);
}

static void input_key(WPARAM key, int down) {
    u64 mask = keymap(key);
    if (input_profile != INPUT_CLASSIC) {
        if (key == VK_RETURN) mask = 1;
        if (key == VK_BACK) mask = 2;
        if (key == VK_TAB) mask = 1u << 10;
    }
    input_set((unsigned)key, mask, down);
}

/* Both presenters center a 16:9 image in the client area. The games use
   1920x1080 UI coordinates even in handheld mode. Switch touch uses 1280x720. */
static int input_map(int x, int y, int target_w, int target_h, int *px, int *py) {
    int ww = g_ww, wh = g_wh;
    int width = ww, height = width * 9 / 16;
    if (height > wh) { height = wh; width = height * 16 / 9; }
    x -= (ww - width) / 2;
    y -= (wh - height) / 2;
    if (x < 0 || y < 0 || x >= width || y >= height) return 0;
    *px = x * target_w / width;
    *py = y * target_h / height;
    return 1;
}

static int input_mouse(HWND window, UINT msg, WPARAM w, LPARAM l) {
    if (input_profile == INPUT_CLASSIC) return 0;
    if (msg == WM_MOUSEWHEEL) {
        unsigned vk = GET_WHEEL_DELTA_WPARAM(w) > 0 ? VK_UP : VK_DOWN;
        unsigned slot = vk == VK_UP ? VK_F23 : VK_F24;
        input_set(slot, keymap(vk), 1);
        input_set(slot, keymap(vk), 0);
        return 1;
    }
    if (msg != WM_MOUSEMOVE && msg != WM_LBUTTONDOWN && msg != WM_LBUTTONUP &&
        msg != WM_RBUTTONDOWN && msg != WM_RBUTTONUP && msg != WM_MBUTTONDOWN &&
        msg != WM_MBUTTONUP) return 0;
    int x = GET_X_LPARAM(l), y = GET_Y_LPARAM(l);
    AcquireSRWLockExclusive(&input_lock);
    if (input_profile == INPUT_DESKTOP && !g_mouse_mode && !input_state.dragging &&
        msg == WM_MOUSEMOVE && (!input_state.pointer_known ||
        x != input_state.pointer_x || y != input_state.pointer_y)) {
        input_state.moved = 1;
    }
    input_state.pointer_known = 1;
    input_state.pointer_x = x;
    input_state.pointer_y = y;
    if (msg == WM_MBUTTONDOWN) {
        input_state.moved = 0;
        input_state.drag_x = x;
        input_state.drag_y = y;
        input_state.dragging = 1;
    } else if (msg == WM_MBUTTONUP) input_state.dragging = 0;
    if (input_profile == INPUT_DESKTOP && (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP)) {
        int down = msg == WM_LBUTTONDOWN;
        if (down && !g_mouse_mode && !input_state.dragging) {
            /* A complete tap can arrive before the next game tick. Keep its
               position even if the mouse moves again before A is sampled. */
            down = input_map(x, y, 1920, 1080, &input_state.click_x, &input_state.click_y);
            input_state.click_stage = down ? CLICK_NEW : CLICK_IDLE;
            if (!down) input_state.recent[VK_LBUTTON] = 0;
            input_state.moved = 0;
        }
        input_set_locked(VK_LBUTTON, 1, down);
    }
    if (input_profile == INPUT_TOUCH && msg == WM_LBUTTONDOWN) {
        input_state.touching = 1;
        input_state.touch_until = GetTickCount64() + TAP_MS;
    } else if (msg == WM_LBUTTONUP) input_state.touching = 0;
    ReleaseSRWLockExclusive(&input_lock);
    if (msg == WM_LBUTTONDOWN || msg == WM_MBUTTONDOWN || msg == WM_RBUTTONDOWN)
        SetCapture(window);
    else if (msg != WM_MOUSEMOVE && !(w & (MK_LBUTTON | MK_MBUTTON | MK_RBUTTON)))
        ReleaseCapture();
    if (msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP)
        input_set(VK_RBUTTON, 2, msg == WM_RBUTTONDOWN);
    return 1;
}

/* The translated game asks for a position only while processing a choice or
   an investigation. Consume each motion once so a stationary pointer never
   fights keys, the wheel, middle-drag, or a controller. Caller holds input_lock. */
static int input_point(int pressed, int *x, int *y) {
    if (input_profile != INPUT_DESKTOP || g_mouse_mode || input_state.dragging) return 0;
    if (pressed && input_state.click_stage != CLICK_IDLE) {
        *x = input_state.click_x;
        *y = input_state.click_y;
        input_state.click_stage = CLICK_IDLE;
        return 2;
    }
    if (pressed || !input_state.moved) return 0;
    input_state.moved = 0;
    return input_map(input_state.pointer_x, input_state.pointer_y, 1920, 1080, x, y);
}

__declspec(dllexport) int tantei_pointer(int pressed, int *x, int *y) {
    AcquireSRWLockExclusive(&input_lock);
    int event = input_point(pressed, x, y);
    ReleaseSRWLockExclusive(&input_lock);
    return event;
}

/* All three games check A before moving the magnifier. For a mouse click
   let them first write the new position, then refresh the object under it.
   Count actual investigation updates, independent of presentation speed. */
__declspec(dllexport) void tantei_examine(u64 *confirm) {
    AcquireSRWLockExclusive(&input_lock);
    if (!confirm) { /* Back was pressed during the delayed click. */
        input_state.aim_stage = AIM_IDLE;
    } else if (input_state.aim_stage != AIM_IDLE) {
        *confirm = input_state.aim_stage == AIM_CONFIRM;
        if (*confirm) input_state.aim_stage = AIM_IDLE;
    } else if (*confirm && input_point(1, &input_state.aim_x, &input_state.aim_y)) {
        *confirm = 0;
        input_state.aim_stage = AIM_MOVE;
    }
    ReleaseSRWLockExclusive(&input_lock);
}

__declspec(dllexport) void tantei_aim(u64 *x, u64 *y) {
    AcquireSRWLockExclusive(&input_lock);
    int px = input_state.aim_x, py = input_state.aim_y;
    int locked = input_state.aim_stage >= AIM_REFRESH;
    if (locked) --input_state.aim_stage;
    if (locked || input_point(0, &px, &py)) {
        /* Same 32-unit inset as the stick path, including at screen edges. */
        *x = (u64)(px < 32 ? 32 : px > 1888 ? 1888 : px);
        *y = (u64)(py < 32 ? 32 : py > 1048 ? 1048 : py);
    }
    ReleaseSRWLockExclusive(&input_lock);
}

static int drag_axis(int delta) {
    if (delta >= 64) return 32767;
    if (delta <= -64) return -32767;
    return delta * 511;
}

static u64 input_poll(int focused, int *drag_lx, int *drag_ly) {
    u64 keys = 0;
    ULONGLONG now = GetTickCount64();
    g_pad.touch = 0;
    if (!focused) { input_reset(); return 0; }
    AcquireSRWLockExclusive(&input_lock);
    /* Keep the click paired with the same pad sample even on a long frame.
       A click used to advance dialogue must not affect a later pad press. */
    if (input_state.click_stage == CLICK_NEW) {
        input_state.click_stage = CLICK_SAMPLED;
        input_state.expires[VK_LBUTTON] = now + TAP_MS;
    } else if (!input_state.held[VK_LBUTTON] && now >= input_state.expires[VK_LBUTTON]) {
        input_state.click_stage = CLICK_IDLE;
    }
    for (int i = 0; i < 256; ++i) {
        keys |= input_state.held[i];
        if (now < input_state.expires[i]) keys |= input_state.recent[i];
    }
    if (input_state.dragging) {
        *drag_lx = drag_axis(input_state.pointer_x - input_state.drag_x);
        *drag_ly = drag_axis(input_state.drag_y - input_state.pointer_y);
    }
    if (input_state.touching || now < input_state.touch_until) {
        g_pad.touch = input_map(input_state.pointer_x, input_state.pointer_y,
                               1280, 720, &g_pad.tx, &g_pad.ty);
    }
    ReleaseSRWLockExclusive(&input_lock);
    return keys;
}
