/* Included by the virtual RomFS reader. Only Japanese MES v1 message files
   from the two remakes use this two-byte glyph format. */
int tantei_show_furigana = 1;

static u32 mes_word(const u8* p) {
    u32 v;
    memcpy(&v, p, sizeof v);
    return v;
}

static size_t mes_glyphs(const u8* p, size_t size) {
    size_t i = 0;
    while (size - i >= 2 && p[i] >= 0x80 && p[i] != 0xff) i += 2;
    return i;
}

/* Stop at an unknown control so a byte in its payload cannot be mistaken
   for a ruby marker. Move the terminator with the text, preserving offsets. */
static int mes_hide_readings(u8* row, size_t size) {
    size_t r = 0, w = 0;
    int removed = 0;
    while (r < size) {
        unsigned op = row[r];
        size_t n = 1;
        if (op == 9) {
            size_t base = mes_glyphs(row+r+1, size-r-1);
            size_t mid = r+1+base;
            if (!base || mid >= size || row[mid] != 10) break;
            size_t kana = mes_glyphs(row+mid+1, size-mid-1);
            size_t end = mid+1+kana;
            if (end >= size || row[end] != 11) break;
            memmove(row+w, row+r+1, base);
            w += base;
            r = end+1;
            removed++;
            continue;
        }
        if (op == 0xff) break;
        if (op >= 0x80) n = 2;
        else if (op == 4) {
            while (n < size-r && row[r+n]) {
                unsigned token = row[r+n];
                static const unsigned lengths[] = {2,3,4,6};
                n += token < 128 ? 2 : lengths[(token >> 5) & 3];
            }
            ++n;
        } else switch (op) {
            case 0x0c: case 0x11: case 0x12: case 0x13: case 0x19: case 0x1a: n = 3; break;
            case 0x15: n = 11; break;
            case 0: case 1: case 2: case 3: case 5: case 0x0e: case 0x0f: case 0x18:
            case 0x20: case 0x21: case 0x22: case 0x24: case 0x30: break;
            default: goto finish;
        }
        if (n > size-r) break;
        if (r != w) memmove(row+w, row+r, n);
        w += n;
        r += n;
    }
finish:
    if (removed) {
        memmove(row+w, row+r, size-r);
        memset(row+w+(size-r), 0xff, r-w);
    }
    return removed;
}

static int mes_filter(u8* file, size_t size) {
    if (size < 16 || memcmp(file, "MES\0", 4) || mes_word(file+4) != 1) return 0;
    size_t count = mes_word(file+8), start = mes_word(file+12);
    if (start < 16 || start > size || count > (start-16)/8) return 0;
    /* These banks store messages in slot order. Bound each parse to its slot,
       and leave other layouts alone. 0xffffffff denotes an empty slot. */
    size_t limit = size-start;
    for (size_t i=count; i>0; --i) {
        u32 off = mes_word(file+20+8*(i-1));
        if (off == UINT32_MAX) continue;
        if (off > limit) return 0;
        limit = off;
    }
    limit = size-start;
    int removed = 0;
    for (size_t i=count; i>0; --i) {
        u32 off = mes_word(file+20+8*(i-1));
        if (off == UINT32_MAX) continue;
        removed += mes_hide_readings(file+start+off, limit-off);
        limit = off;
    }
    return removed;
}

static u8* tantei_message_file(const RFile* f, const char* relative) {
    if (tantei_show_furigana ||
        (g_title_id != 0x0100B4500F7AE000ull && g_title_id != 0x010078400F7B0000ull) ||
        strncmp(relative, "/script/mes00/", 14) || f->size > 16*1024*1024) return NULL;
    const char* ext = strrchr(relative, '.');
    if (!ext || strcmp(ext, ".msb")) return NULL;
    FILE* fp = fopen(f->path, "rb");
    if (!fp) return NULL;
    u8* bytes = malloc(f->size);
    int removed = bytes && fread(bytes, 1, f->size, fp) == f->size ? mes_filter(bytes, f->size) : 0;
    fclose(fp);
    if (!removed) { free(bytes); return NULL; }
    LOG("Tantei: hid %d furigana readings in %s\n", removed, relative);
    return bytes;
}
