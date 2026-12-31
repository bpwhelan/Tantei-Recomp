/* Exercise both sides of the runtime / translated DLL boundary without a game. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
#define CHECK(x) do { if (!(x)) { fprintf(stderr, "line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

static int g_ww = 1920, g_wh = 1080, g_mouse_mode;
static struct { int touch, tx, ty; } g_pad;
static ULONGLONG ticks = 1000;
#define GetTickCount64() ticks
#define SetCapture(window) ((void)(window))
#define ReleaseCapture() ((void)0)
#include "../native/tantei_input.h"

static u64 keymap(WPARAM key) {
    return key == VK_UP ? 1 << 13 : key == VK_DOWN ? 1 << 15 : 0;
}

/* The exports are looked up on this EXE, just like the game does. */
typedef struct { u64 x[32]; u8 *mem; } CPU;
typedef void (*GuestFn)(CPU *, u64);
#define RD16(a) (*(u16 *)(M + (a)))
#define RD32(a) (*(u32 *)(M + (a)))
#define RD64(a) (*(u64 *)(M + (a)))
#define RDS8(a) (*(int8_t *)(M + (a)))
#define WR8(a,v) (M[a] = (u8)(v))
#define WR16(a,v) (RD16(a) = (u16)(v))
#define WR32(a,v) (RD32(a) = (u32)(v))
#ifdef _MSC_VER
#pragma warning(push)
#pragma warning(disable: 4191) /* Windows GetProcAddress returns FARPROC. */
#endif
#include "../native/tantei_pointer.h"
#ifdef _MSC_VER
#pragma warning(pop)
#endif

static void mouse(UINT msg, int x, int y) {
    CHECK(input_mouse(NULL, msg, 0, MAKELPARAM(x, y)));
}
static void click(int x, int y) {
    ticks += 100;
    mouse(WM_LBUTTONDOWN, x, y);
    mouse(WM_LBUTTONUP, x, y);
}
static void profiles(void) {
    int x, y, lx = 0, ly = 0;
    g_ww = 1600;
    g_wh = 1200;
    mouse(WM_MOUSEMOVE, 800, 600);
    CHECK(tantei_point(0, &x, &y) == 1 && x == 960 && y == 540);
    mouse(WM_MOUSEMOVE, 800, 600);
    CHECK(!tantei_point(0, &x, &y));
    click(800, 149);
    CHECK(!input_poll(1, &lx, &ly));
    click(800, 150);
    ticks += 200; /* A complete click between polls on a slow machine. */
    CHECK(input_poll(1, &lx, &ly) == 1);
    ticks += 200; /* A long game frame after the pad was sampled. */
    CHECK(tantei_point(1, &x, &y) == 2 && x == 960 && y == 0);
    CHECK(!tantei_point(1, &x, &y));
    click(700, 600); /* Advance a line of dialogue, then use a gamepad. */
    CHECK(input_poll(1, &lx, &ly) == 1);
    ticks += 100;
    CHECK(!input_poll(1, &lx, &ly) && !tantei_point(1, &x, &y));
    g_ww = 2560;
    g_wh = 1080;
    click(319, 540);
    CHECK(!input_poll(1, &lx, &ly));
    click(320, 540);
    CHECK(tantei_point(1, &x, &y) == 2 && !x && y == 540);
    click(2240, 540);
    CHECK(!input_poll(1, &lx, &ly));
    mouse(WM_MBUTTONDOWN, 800, 600);
    mouse(WM_MOUSEMOVE, 900, 700);
    CHECK(!input_poll(1, &lx, &ly) && lx == 32767 && ly == -32767);
    mouse(WM_MBUTTONUP, 900, 700);
    CHECK(!tantei_point(0, &x, &y));
    mouse(WM_MOUSEMOVE, 995, 545);
    CHECK(input_mouse(NULL, WM_MOUSEWHEEL, MAKEWPARAM(0, WHEEL_DELTA), 0));
    CHECK(input_poll(1, &lx, &ly) == keymap(VK_UP));
    CHECK(!tantei_point(0, &x, &y));
    click(820, 510);
    CHECK(!input_poll(0, &lx, &ly) && !tantei_point(1, &x, &y));
    input_profile = INPUT_TOUCH;
    click(1280, 540);
    CHECK(!input_poll(1, &lx, &ly) && g_pad.touch && g_pad.tx == 640 && g_pad.ty == 360);
    CHECK(!tantei_point(1, &x, &y));
    input_profile = INPUT_CLASSIC;
    CHECK(!input_mouse(NULL, WM_LBUTTONDOWN, 0, 0));
    input_profile = INPUT_DESKTOP;
    g_mouse_mode = 1;
    click(1200, 400);
    CHECK(!tantei_point(1, &x, &y) && input_poll(1, &lx, &ly) == 1);
    g_mouse_mode = 0;
    g_ww = 1920;
    input_reset();
}

static void search(void) {
    u64 x = 0, y = 0, a = 1;
    mouse(WM_MOUSEMOVE, 0, 1079);
    tantei_cursor(&x, &y);
    CHECK(x == 32 && y == 1048);
    x = 75;
    tantei_cursor(&x, &y);
    CHECK(x == 75); /* A stationary mouse leaves the stick alone. */
    click(1100, 210);
    mouse(WM_MOUSEMOVE, 40, 100);
    for (int i = 0; i < 2; ++i) {
        tantei_search_confirm(&a);
        CHECK(!a);
        tantei_cursor(&x, &y);
        CHECK(x == 1100 && y == 210);
    }
    tantei_search_confirm(&a);
    CHECK(a);
    a = 0;
    tantei_search_confirm(&a);
    CHECK(!a);
    click(500, 502);
    a = 1;
    tantei_search_confirm(&a);
    tantei_cursor(&x, &y);
    tantei_search_confirm(NULL);
    tantei_cursor(&x, &y);
    tantei_search_confirm(&a);
    CHECK(!a);
    input_key(VK_RETURN, 1);
    a = 1;
    tantei_search_confirm(&a);
    CHECK(a);
    input_reset();
}

static void count_rows(CPU *c, u64 entry) {
    CHECK(entry == 42 && c->x[0] <= 2);
    c->x[0] = 4;
    c->x[1] = 99;
}
static void choices(void) {
    u64 storage[256] = {0};
    u8 *M = (u8 *)storage;
    CPU c = {0};
    c.mem = M;
    RD64(128) = 256; /* Selection */
    RD64(120) = 272; /* Scroll */
    RD64(72) = 288;  /* Middle panel visibility */
    WR32(328, 550);
    mouse(WM_MOUSEMOVE, 920, 258);
    tantei_commands(&c, 2, 128, count_rows, 42, 320);
    CHECK(M[258] == 1 && !c.x[0] && !c.x[1]);
    WR32(292, 1);
    click(820, 411);
    c.x[0] = 1;
    tantei_commands(&c, 2, 128, count_rows, 42, 320);
    CHECK(M[258] == 2 && c.x[0]);
    click(500, 320); /* Covered panel */
    tantei_commands(&c, 2, 128, count_rows, 42, 320);
    CHECK(!c.x[0] && M[258] == 2);
    WR8(272, 2);
    click(300, 265); /* Below the last visible choice */
    c.x[0] = 1;
    tantei_commands(&c, 0, 128, count_rows, 42, 0);
    CHECK(!c.x[0] && !M[256]);
    click(300, 194);
    c.x[0] = 1;
    tantei_commands(&c, 0, 128, count_rows, 42, 0);
    CHECK(c.x[0] && M[256] == 1);

    WR32(420, 16); /* Confirm mapping */
    WR32(452, 18); /* Confirm + another button */
    WR16(480, 3);
    WR16(482, 2);
    click(1120, 640);
    tantei_prompt(M, 480, 452, 400, 1);
    CHECK(RD16(484) == 1 && RD32(452) == 18);
    click(960, 640); /* Between buttons */
    tantei_prompt(M, 480, 452, 400, 1);
    CHECK(RD16(484) == 1 && RD32(452) == 2);
    /* Emio also has stacked responses with different localized widths. */
    WR16(482, 3);
    WR32(480 + 0xac, 2);
    WR32(480 + 0x80 + 8, 340);
    mouse(WM_MOUSEMOVE, 1050, 692);
    tantei_prompt(M, 480, 452, 400, 1);
    CHECK(RD16(484) == 2 && RD32(452) == 2);
    WR32(452, 18);
    click(1200, 692);
    tantei_prompt(M, 480, 452, 400, 1);
    CHECK(RD16(484) == 2 && RD32(452) == 2);
    WR32(452, 16);
    WR32(544, 3);
    RD64(720) = 544;
    RD64(736) = 548;
    click(1500, 910);
    tantei_title(&c, 720, 0, 452, 400);
    CHECK(RD32(548) == 2 && RD32(452) == 16);
    click(875, 530);
    tantei_files(&c, 736, 452, 400);
    CHECK(RD32(548) == 1 && RD32(452) == 16);
    click(1100, 620);
    tantei_pause(&c, 452, 400, 1);
    CHECK(!RD32(452));
}

static void remake_menus(void) {
    u64 storage[2048] = {0};
    u8 *M = (u8 *)storage;
    CPU c = {0};
    c.mem = M;
    RD64(128) = 512;
    RD64(136) = 516;
    RD64(128 + 0x78) = 520;
    WR32(512, 2);
    WR32(520, 720);
    WR32(524, 810);
    c.x[0] = 1;
    click(1500, 875);
    tantei_title(&c, 128, 0, 0, 0);
    CHECK(RD32(516) == 1 && c.x[0]);
    click(1500, 806);
    tantei_title(&c, 128, 0, 0, 0);
    CHECK(RD32(516) == 1 && !c.x[0]);
    RD64(144) = 528;
    WR32(528, 150);
    WR32(532, 366);
    c.x[19] = 2;
    mouse(WM_MOUSEMOVE, 650, 398);
    tantei_files(&c, 128, 0, 0);
    CHECK(RD32(512) == 1);
    WR32(420, 16);
    WR32(452, 18);
    RD64(256) = 1024;
    c.x[19] = 256;
    click(1060, 72);
    tantei_pause(&c, 452, 400, 0);
    CHECK(c.x[21] == 2 && RD32(1024 + 0x3428) == 2 && RD32(452) == 18);
    WR32(600, 2);
    WR32(604, 2);
    click(1110, 610);
    tantei_prompt(M, 600, 452, 400, 0);
    CHECK(RD32(608) == 1 && RD32(452) == 18);
}

int main(void) {
    profiles();
    search();
    choices();
    remake_menus();
    return 0;
}
