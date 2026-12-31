static int rt_plain(Tex* t);
void gpu_gl_rt_flush(u64 gva);
static int tantei_linear_pending;

/* OpenGL stores color attachments in logical RGBA order. The remakes read
   the red and green bytes of a linear BGRA map as the object ID. Let GL
   convert on transfer so the CPU sees the same bytes as on Vulkan. */
static u32 tantei_gl_pixel_order(const Tex* t) {
    if (!t->bl) {
        switch (t->fkey & 0xff) {
            case 0xcf: case 0xd0: case 0xe6: case 0xe7: return GL_BGRA;
        }
    }
    return GL_RGBA;
}

/* Maxwell's 3D colour registers specify a byte pitch for linear surfaces,
   but a pixel width for tiled ones. The 2D engine already uses pixels. */
static Tex* tantei_gl_color_target(u64 addr, const u32* rt) {
    u32 w = rt[2];
    if (rt[5] & (1u << 12)) {
        u32 bpp = rt_format(rt[4]).bpp;
        if (!bpp || w < bpp || w % bpp) return NULL;
        w /= bpp;
        tantei_linear_pending = 1;
    }
    return rt_texture(addr, w, rt[3], rt[4], rt[5], 0);
}

/* As in Vulkan, make CPU-readable interaction maps and thumbnails visible
   before the submission completes. Skip the cache walk for ordinary draws. */
static void tantei_gl_flush_linear(void) {
    if (!tantei_linear_pending) return;
    tantei_linear_pending = 0;
    for (int k = 0; k < TEXH; ++k)
        for (Tex* t = texh[k]; t; t = t->next)
            if (t->is_rt && !t->bl && t->gpu_written && t->last_used == g_frame &&
                t->gva != ~0ull && rt_plain(t))
                gpu_gl_rt_flush(t->gva);
}
