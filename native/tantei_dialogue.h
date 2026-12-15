/* Included only in the generated translation unit containing the message function.
   CPU, u8 and u64 come from SwitchRecomp's cpu.h. */
#include <windows.h>

__declspec(dllexport) const unsigned tantei_text_version = 1;

/* Refuse malformed or unterminated guest strings. VirtualQuery is only needed
   on entry and when a message actually crosses a memory region. */
static size_t tantei_readable(const u8 *p, size_t limit) {
    size_t n = 0;
    while (n < limit) {
        MEMORY_BASIC_INFORMATION m;
        if (!VirtualQuery(p+n, &m, sizeof m) || m.State != MEM_COMMIT ||
            (m.Protect & (PAGE_NOACCESS | PAGE_GUARD)) || m.Protect == PAGE_EXECUTE) break;
        size_t left = m.RegionSize - ((uintptr_t)(p+n) - (uintptr_t)m.BaseAddress);
        if (left >= limit-n) return limit;
        n += left;
    }
    return n;
}

static void tantei_dialogue(CPU *cpu, unsigned width) {
    static const char prefix[] = "TANTEI-TEXT/1 ";
    static const char digits[] = "0123456789abcdef";
    static INIT_ONCE once = INIT_ONCE_STATIC_INIT;
    BOOL first;
    void *sink = NULL;
    if (!InitOnceBeginInitialize(&once, 0, &first, &sink)) return;
    if (first) {
        /* INIT_ONCE requires aligned context pointers. Use the handle directly
           only when this launcher opted in and provided a private output pipe. */
        HANDLE h = GetStdHandle(STD_OUTPUT_HANDLE);
        if (GetEnvironmentVariableA("TANTEI_TEXT_STREAM", NULL, 0) &&
            GetFileType(h) == FILE_TYPE_PIPE) sink = h;
        InitOnceComplete(&once, 0, sink);
    }
    if (!sink || !cpu->x[0] || cpu->x[0] > UINTPTR_MAX - (uintptr_t)cpu->mem - 16384) return;
    const u8 *p = cpu->mem + cpu->x[0];
    size_t end = tantei_readable(p, 16384), i = 0;
    char frame[16384];
    memcpy(frame, prefix, sizeof(prefix)-1);
    size_t n = sizeof(prefix)-1;
    int hidden = 0;
    while (i < end && n + 5 < sizeof frame) {
        unsigned c = p[i++];
        if (c == 0xff) {
            if (n > sizeof(prefix)-1) {
                DWORD written;
                frame[n++] = '\n';
                WriteFile(sink, frame, (DWORD)n, &written, NULL);
            }
            return;
        }
        if (c >= 0x80) {
            if (end-i < width-1) return;
            unsigned glyph = c & 0x7f;
            for (unsigned j=1; j<width; ++j) glyph = (glyph << 8) | p[i++];
            if (glyph > 0xffff) return;
            if (!hidden) {
                for (int shift=12; shift>=0; shift-=4) frame[n++] = digits[(glyph >> shift) & 15];
            }
        } else switch (c) {
            case 1: case 2: /* speaker begins / body begins */
                n = sizeof(prefix)-1;
                hidden = 0;
                break;
            case 0: if (!hidden) frame[n++] = '|'; break;
            case 0x0a: hidden = 1; break; /* ruby reading */
            case 0x0b: hidden = 0; break;
            case 4: /* color expression */
                while (i < end && p[i]) {
                    unsigned token = p[i];
                    const unsigned lengths[] = {2,3,4,6};
                    i += token < 128 ? 2 : lengths[(token >> 5) & 3];
                }
                ++i;
                break;
            case 0x0c: case 0x11: case 0x12: case 0x13: case 0x19: case 0x1a: i+=2; break;
            case 0x15: i+=10; break;
            case 0x20: if (!hidden) frame[n++] = 'S'; break;
            case 0x21: if (!hidden) frame[n++] = 'G'; break;
            case 0x24: if (!hidden) frame[n++] = '_'; break;
            default: break; /* one-byte formatting */
        }
    }
}
