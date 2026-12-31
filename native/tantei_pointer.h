/* Included in the translated input routines of matching base games only.
   Older runtimes lack these exports and keep the original pad behavior. */
#include <windows.h>

static void tantei_cursor(u64 *x, u64 *y) {
    typedef void (*Aim)(u64 *, u64 *);
    Aim aim = (Aim)GetProcAddress(GetModuleHandleW(NULL), "tantei_aim");
    if (aim) aim(x, y);
}

static void tantei_search_confirm(u64 *confirm) {
    typedef void (*Examine)(u64 *);
    Examine examine = (Examine)GetProcAddress(GetModuleHandleW(NULL), "tantei_examine");
    if (examine) examine(confirm);
}

static int tantei_point(u64 confirm, int *x, int *y) {
    typedef int (*Pointer)(int, int *, int *);
    Pointer point = (Pointer)GetProcAddress(GetModuleHandleW(NULL), "tantei_pointer");
    return point ? point(confirm != 0, x, y) : 0;
}

/* These screens read the game's pending buttons directly. Clear only the
   mapped confirm bit on a miss. A key or controller press always passes. */
static void tantei_title(CPU *c, u64 rows, u64 page, u64 pad, u64 bindings) {
    u8 *M = c->mem;
    int x, y;
    u32 confirm = pad ? RD32(bindings + 20) : 0;
    int event = tantei_point(pad ? RD32(pad) & confirm : c->x[0], &x, &y);
    if (!event) return;
    int count = (int)RD32(RD64(rows) + page * 4);
    int row = -1;
    if (pad) {
        /* Emio stacks upwards from the last choice. */
        int top = 868 - (count - 1) * 84;
        if (x >= 1180 && x < 1850 && y >= top) row = (y - top) / 84;
    } else if (count >= 1 && count <= 3) {
        /* The remakes have different title layouts before the first save,
           after a save, and after finishing the story. */
        u64 positions = RD64(rows + (count == 1 ? 0x88 : count == 2 ? 0x78 : 0x98));
        for (int i = 0; i < count; ++i) {
            int top = (int)RD32(positions + i * 4);
            if (x >= 1302 && x < 1702 && y >= top && y < top + 84) row = i;
        }
    }
    if (row >= 0 && row < count) {
        WR32(RD64(rows + (pad ? 16 : 8)) + page * 4, row);
    } else if (event == 2) {
        if (pad) WR32(pad, RD32(pad) & ~confirm);
        else c->x[0] = 0;
    }
}

static void tantei_pause(CPU *c, u64 pad, u64 bindings, int emio) {
    u8 *M = c->mem;
    int x, y;
    u32 confirm = RD32(bindings + 20);
    int event = tantei_point(RD32(pad) & confirm, &x, &y);
    if (!event) return;
    static const int remake_left[] = {100, 516, 996, 1440};
    int top = emio ? 50 : 36;
    for (int i = 0; i < (emio ? 3 : 4); ++i) {
        int left = emio ? 190 + i * 536 : remake_left[i];
        if (x < left || x >= left + (emio ? 444 : 408) || y < top || y >= top + 74) continue;
        /* The game has cached this field before it checks for confirmation. */
        c->x[21] = i;
        WR32(RD64(c->x[emio ? 20 : 19]) + (emio ? 0x3410 : 0x3428), i);
        return;
    }
    if (event == 2) WR32(pad, RD32(pad) & ~confirm);
}

static void tantei_files(CPU *c, u64 slots, u64 pad, u64 bindings) {
    u8 *M = c->mem;
    int x, y;
    u32 confirm = pad ? RD32(bindings + 20) : 0;
    int event = tantei_point(pad ? RD32(pad) & confirm : c->x[0], &x, &y);
    if (!event) return;
    /* Leave scroll offsets, empty slots, autosaves and locks to the game. */
    u64 selected = RD64(slots);
    int count = pad ? 3 : (int)c->x[19];
    for (int i = 0; i < count; ++i) {
        int top = pad ? 166 + i * 286 : (int)RD32(RD64(slots + 16) + i * 4);
        if (x < (pad ? 490 : 143) || x >= (pad ? 1834 : 1777)) continue;
        if (y >= top && y < top + (pad ? 222 : 196)) {
            WR32(selected, i);
            return;
        }
    }
    if (event == 2) {
        if (pad) WR32(pad, RD32(pad) & ~confirm);
        else c->x[0] = 0;
    }
}

static void tantei_prompt(u8 *M, u64 box, u64 pad, u64 bindings, int emio) {
    int count = emio ? RD16(box + 2) : (int)RD32(box + 4);
    if (!count) return; /* A message without options accepts a click anywhere. */
    int x, y;
    u32 confirm = RD32(bindings + 20);
    int event = tantei_point(RD32(pad) & confirm, &x, &y);
    if (!event) return;
    int lines = emio ? RD16(box) : (int)RD32(box);
    int choice = -1;
    if (emio && RD32(box + 0xac) == 2) {
        /* Stacked text choices, 56 units per prompt line and 60 per item. */
        int top = 548 + lines * 28 - count * 30;
        if (y >= top && y < top + count * 60) {
            int i = (y - top) / 60;
            int width = (int)RD32(box + 0x80 + i * 4);
            if (x >= (1920 - width) / 2 - 24 && x < (1920 + width) / 2 + 24)
                choice = i;
        }
    } else {
        /* One centered button or a pair, below a variable-height message. */
        int top = 528 + lines * 28;
        for (int i = 0; i < count; ++i) {
            int left = count == 1 ? 817 : 666 + i * 320;
            if (x >= left && x < left + 268 && y >= top && y < top + 54) choice = i;
        }
    }
    if (choice >= 0) {
        if (emio) WR16(box + 4, choice);
        else WR32(box + 8, choice);
    } else if (event == 2) {
        WR32(pad, RD32(pad) & ~confirm);
    }
}

/* Each command window shows up to ten rows. Its selection is relative to
   the first visible entry. Leave paging, eligibility and confirmation to
   the game. The third panel can also appear without a middle panel. */
static void tantei_commands(CPU *c, unsigned level, u64 selection, GuestFn count,
                            u64 entry, u64 widths) {
    int x, y;
    if (level > 2) return;
    int event = tantei_point(c->x[0], &x, &y);
    if (!event) return;
    u8 *M = c->mem;
    /* This leaf only reads the game's choice list. Use a private register
       file so that querying the number of enabled entries preserves flags. */
    CPU query = *c;
    query.x[0] = level;
    count(&query, entry);
    int rows = (int)query.x[0] - RDS8(RD64(selection - 8) + level);
    if (rows > 10) rows = 10;
    int emio = widths != 0;
    /* Mirror the draw routine's visibility test. Ask/Listen can open a
       level-two list directly, in the space normally used by level one. */
    int panel = (int)level;
    if (level == 2 && (int)RD32(RD64(selection - (emio ? 56 : 48)) + 4) <= 0)
        panel = 1;
    int pitch = emio ? 66 : 72;
    int left = 146 + panel * (emio ? 234 : 48);
    int top = 54 + panel * (emio ? 88 : 48) + (emio ? 17 : 32);
    int width = emio ? (int)RD32(widths + (level ? level : 3) * 4) : 432;
    int row = (y - top) / pitch;
    if (x >= left && x < left + width && y >= top && row < rows) {
        WR8(RD64(selection) + level, row);
    } else if (event == 2) {
        c->x[0] = 0;
    }
}
