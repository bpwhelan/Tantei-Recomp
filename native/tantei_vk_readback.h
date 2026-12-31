/* Emio reads its interaction map and save thumbnails directly from mapped
   memory. No DMA operation asks v190 to copy these pixels back to the CPU.
   Publish newly drawn linear colour targets before signalling the guest. */
static void tantei_vk_flush_linear(void) {
    enum { BATCH = 32 };
    Surf* targets[BATCH];
    u64 from = 0;
    for (;;) {
        /* vk_rt_drawn_in returns the total count, in GPU address order, but
           only fills BATCH entries. Parked aliases aren't in this range. */
        int count = vk_rt_drawn_in(from, 1ull << 40, targets, BATCH);
        for (int i = 0; i < count && i < BATCH; ++i) {
            Surf* s = targets[i];
            if (!s->bl && !s->f.depth && s->f.raw && s->layers == 1 &&
                s->drawn_at == g_vk_present && s->mem_wgen != s->wgen)
                vk_surf_flush(s, NULL);
        }
        if (count <= BATCH) break;
        from = targets[BATCH - 1]->gva + 1;
    }
}
