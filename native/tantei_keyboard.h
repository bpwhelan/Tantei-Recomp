/* Normal (non-inline) software keyboard. The applet receives CommonArguments,
   KeyboardConfig, then work storage. Keep the settings with that accessor.
   https://switchbrew.org/wiki/Software_Keyboard#KeyboardConfig */
enum { TANTEI_KEYBOARD_LIMIT = 500 };

typedef struct {
    u16 header[65];
    int inputs, min_length, max_length, utf8;
} TanteiKeyboard;

typedef struct {
    u32 status;
    u8 text[0x7d4];
} TanteiKeyboardResult;

static void tantei_keyboard_config(TanteiKeyboard* kb, const u8* data, u64 size) {
    /* The common prefix is the same across KeyboardConfig versions. */
    if (!data || size < 0x3be) return;
    u32 max_length, min_length;
    memcpy(&max_length, data + 0x3ac, sizeof max_length);
    memcpy(&min_length, data + 0x3b0, sizeof min_length);
    memcpy(kb->header, data + 0x24, sizeof kb->header);
    kb->header[64] = 0;
    kb->max_length = max_length && max_length <= TANTEI_KEYBOARD_LIMIT
                         ? (int)max_length : TANTEI_KEYBOARD_LIMIT;
    kb->min_length = min_length <= (u32)kb->max_length ? (int)min_length : 0;
    kb->utf8 = data[0x3bd] != 0;
}

static int tantei_keyboard_limit(const TanteiKeyboard* kb) {
    return kb->max_length ? kb->max_length : 32; /* v190 fallback without a config */
}

/* The status and total size stay fixed for both encodings. Sending a UTF-16
   zero high byte to a UTF-8 reader ends the name early. */
static void tantei_keyboard_result(TanteiKeyboardResult* r, const TanteiKeyboard* kb,
                                   const u16* text, int n) {
    memset(r, 0, sizeof *r);
    if (n < kb->min_length || n > tantei_keyboard_limit(kb)) {
        r->status = 1; /* cancelled */
    } else if (n && kb->utf8) {
        if (!WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, (const wchar_t*)text, n,
                                 (char*)r->text, sizeof r->text - 1, NULL, NULL))
            r->status = 1;
    } else if (n) {
        memcpy(r->text, text, n * sizeof *text);
    }
}
