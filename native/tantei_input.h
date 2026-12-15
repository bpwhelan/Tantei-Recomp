/* Windows input for Tantei's SwitchRecomp backend (AGPL-3.0). */
#include <windowsx.h>

enum { INPUT_DESKTOP, INPUT_TOUCH, INPUT_CLASSIC };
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
} input_state;

static void input_reset(void) {
    AcquireSRWLockExclusive(&input_lock);
    memset(&input_state, 0, sizeof input_state);
    ReleaseSRWLockExclusive(&input_lock);
}

static void input_set(unsigned key, u64 mask, int down) {
    if (!mask || key >= 256) return;
    AcquireSRWLockExclusive(&input_lock);
    if (down && !input_state.held[key]) {
        /* The message pump can receive a complete tap between two game frames. */
        input_state.recent[key] = mask;
        input_state.expires[key] = GetTickCount64() + 85;
    }
    input_state.held[key] = down ? mask : 0;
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
    input_state.pointer_x = x;
    input_state.pointer_y = y;
    if (msg == WM_MBUTTONDOWN) {
        input_state.drag_x = x;
        input_state.drag_y = y;
        input_state.dragging = 1;
    } else if (msg == WM_MBUTTONUP) input_state.dragging = 0;
    if (input_profile == INPUT_TOUCH && msg == WM_LBUTTONDOWN) {
        input_state.touching = 1;
        input_state.touch_until = GetTickCount64() + 85;
    } else if (msg == WM_LBUTTONUP) input_state.touching = 0;
    ReleaseSRWLockExclusive(&input_lock);
    if (msg == WM_LBUTTONDOWN || msg == WM_MBUTTONDOWN || msg == WM_RBUTTONDOWN)
        SetCapture(window);
    else if (msg != WM_MOUSEMOVE && !(w & (MK_LBUTTON | MK_MBUTTON | MK_RBUTTON)))
        ReleaseCapture();
    if (input_profile == INPUT_DESKTOP && (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONUP))
        input_set(VK_LBUTTON, 1, msg == WM_LBUTTONDOWN);
    if (msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP)
        input_set(VK_RBUTTON, 2, msg == WM_RBUTTONDOWN);
    return 1;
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
    if (!focused) return 0;
    AcquireSRWLockShared(&input_lock);
    for (int i = 0; i < 256; ++i) {
        keys |= input_state.held[i];
        if (now < input_state.expires[i]) keys |= input_state.recent[i];
    }
    if (input_state.dragging) {
        *drag_lx = drag_axis(input_state.pointer_x - input_state.drag_x);
        *drag_ly = drag_axis(input_state.drag_y - input_state.pointer_y);
    }
    if (input_state.touching || now < input_state.touch_until) {
        int width = g_ww, height = width * 9 / 16;
        if (height > g_wh) { height = g_wh; width = height * 16 / 9; }
        int x = input_state.pointer_x - (g_ww - width) / 2;
        int y = input_state.pointer_y - (g_wh - height) / 2;
        if (x >= 0 && y >= 0 && x < width && y < height) {
            g_pad.touch = 1;
            g_pad.tx = x * 1280 / width;
            g_pad.ty = y * 720 / height;
        }
    }
    ReleaseSRWLockShared(&input_lock);
    return keys;
}
