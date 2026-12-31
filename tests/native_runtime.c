#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

#include "../native/tantei_keyboard.h"

static void keyboard(void) {
    /* Emio pushes a 0x4c8-byte config for each name, with both NewLine
       and UseUtf8 set. They are independent one-byte fields. */
    u8 data[0x4c8] = {0};
    memcpy(data + 0x24, L"First name", sizeof L"First name");
    data[0x3ac] = 10;
    data[0x3b0] = 1;
    data[0x3bc] = data[0x3bd] = 1;
    TanteiKeyboard kb = {0};
    TanteiKeyboardResult r;
    CHECK(sizeof r == 0x7d8);
    tantei_keyboard_config(&kb, data, sizeof data);
    CHECK(tantei_keyboard_limit(&kb) == 10 && kb.min_length == 1);
    CHECK(!wcscmp((const wchar_t*)kb.header, L"First name"));
    tantei_keyboard_result(&r, &kb, (const u16*)L"Greenwood", 9);
    CHECK(!r.status && !memcmp(r.text, "Greenwood", 10));
    tantei_keyboard_result(&r, &kb, (const u16*)L"Alice", 5);
    CHECK(!r.status && !memcmp(r.text, "Alice\0\0\0\0", 10));
    const u16 name[] = {0xc9, 0x540d, 0xd83d, 0xde03};
    tantei_keyboard_result(&r, &kb, name, 4);
    CHECK(!r.status && !memcmp(r.text, "\xc3\x89\xe5\x90\x8d\xf0\x9f\x98\x83", 10));
    tantei_keyboard_result(&r, &kb, (const u16*)L"1234567890", 10);
    CHECK(!r.status && !memcmp(r.text, "1234567890", 11));
    tantei_keyboard_result(&r, &kb, (const u16*)L"12345678901", 11);
    CHECK(r.status == 1);
    tantei_keyboard_result(&r, &kb, NULL, 0);
    CHECK(r.status == 1);
    tantei_keyboard_result(&r, &kb, NULL, -1);
    CHECK(r.status == 1 && !r.text[0]);

    TanteiKeyboard other = {0};
    tantei_keyboard_config(&other, data, 0x3bd);
    CHECK(!other.utf8 && tantei_keyboard_limit(&other) == 32);
    data[0x3bd] = 0;
    tantei_keyboard_config(&other, data, sizeof data);
    tantei_keyboard_result(&r, &other, (const u16*)L"Alice", 5);
    CHECK(!r.status && !memcmp(r.text, L"Alice", sizeof L"Alice") && kb.utf8);
}

/* Model v190's sorted list. A query can report more entries than it wrote. */
typedef struct {
    u64 gva;
    u32 bl, layers, drawn_at, mem_wgen, wgen;
    struct { int depth, raw; } f;
} Surf;
static Surf fixtures[34];
static u32 g_vk_present = 10;
static int vk_copies;

static int vk_rt_drawn_in(u64 lo, u64 hi, Surf** out, int limit) {
    int n = 0;
    for (int i = 0; i < 34; ++i) {
        if (fixtures[i].gva < lo || fixtures[i].gva >= hi) continue;
        if (n < limit) out[n] = &fixtures[i];
        ++n;
    }
    return n;
}
static void vk_surf_flush(Surf* s, const u8* original) {
    CHECK(!original && (s == &fixtures[0] || s == &fixtures[33]));
    s->mem_wgen = s->wgen;
    ++vk_copies;
}
#include "../native/tantei_vk_readback.h"

static void vulkan(void) {
    for (int i = 0; i < 34; ++i) {
        fixtures[i].gva = 0x500000000ull + (u64)i * 0x100000;
        fixtures[i].bl = 1;
        fixtures[i].layers = fixtures[i].wgen = fixtures[i].f.raw = 1;
        fixtures[i].drawn_at = g_vk_present;
    }
    fixtures[0].bl = fixtures[33].bl = 0;
    fixtures[1].bl = fixtures[2].bl = fixtures[3].bl = fixtures[4].bl = 0;
    fixtures[1].drawn_at--;
    fixtures[2].mem_wgen = 1;
    fixtures[3].f.depth = 1;
    fixtures[4].layers = 2;
    tantei_vk_flush_linear();
    CHECK(vk_copies == 2);
    tantei_vk_flush_linear();
    CHECK(vk_copies == 2);
}

enum { TEXH = 2 };
typedef struct Tex {
    struct Tex* next;
    u64 gva;
    u32 is_rt, bl, gpu_written, last_used, fkey;
} Tex;
#define GL_RGBA 0x1908
#define GL_BGRA 0x80e1
typedef struct { u32 bpp; } GlFmt;
static u32 g_frame = 5, gl_width, gl_copies;
static Tex linear = {NULL, 42, 1, 0, 1, 5, 0xd5};
static Tex tiled = {NULL, 43, 1, 1, 1, 5, 0xcf};
static Tex* texh[TEXH] = {&linear, &tiled};
static GlFmt rt_format(u32 fmt) {
    GlFmt f = {fmt == 0xd5 ? 4u : 0u};
    return f;
}
static Tex* rt_texture(u64 addr, u32 w, u32 h, u32 fmt, u32 tile, int depth) {
    CHECK(addr && h == 270 && fmt == 0xd5 && !depth);
    gl_width = w;
    return tile ? &linear : &tiled;
}
static int rt_plain(Tex* t) { return t != NULL; }
void gpu_gl_rt_flush(u64 gva) {
    CHECK(gva == linear.gva);
    linear.gpu_written = 0;
    ++gl_copies;
}
#include "../native/tantei_gl_readback.h"

static void opengl(void) {
    CHECK(tantei_gl_pixel_order(&tiled) == GL_RGBA);
    CHECK(tantei_gl_pixel_order(&linear) == GL_RGBA);
    linear.fkey = 0xcf;
    CHECK(tantei_gl_pixel_order(&linear) == GL_BGRA);
    linear.fkey = 0xd0;
    CHECK(tantei_gl_pixel_order(&linear) == GL_BGRA);
    linear.fkey = 0xd5;
    u32 rt[] = {0, 0, 1920, 270, 0xd5, 0};
    CHECK(tantei_gl_color_target(43, rt) == &tiled && gl_width == 1920);
    tantei_gl_flush_linear();
    CHECK(!gl_copies);
    rt[5] = 1u << 12;
    CHECK(tantei_gl_color_target(42, rt) == &linear && gl_width == 480);
    tantei_gl_flush_linear();
    CHECK(gl_copies == 1);
    tantei_gl_color_target(42, rt);
    tantei_gl_flush_linear();
    CHECK(gl_copies == 1);
    rt[4] = 0;
    CHECK(!tantei_gl_color_target(42, rt));
}

int main(void) {
    keyboard();
    vulkan();
    opengl();
    return 0;
}
