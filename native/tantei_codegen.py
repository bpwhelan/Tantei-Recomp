"""Translation hooks for the supported base NSOs."""
import pathlib
import re


def tantei_pointer_sites(game):
    # Cursor after stick input, search A test, command A test, command row
    # pointer (immediately after scroll offset pointer), visible count leaf.
    aim, examine, menu, row, count = {
        "MissingHeir":          (0x8040AB0, 0x80840B0, 0x80836E4, 0x8422998, 0x805B640),
        "MissingHeirUS":        (0x8040A90, 0x8083F90, 0x80835C8, 0x8422990, 0x805B5A0),
        "GirlWhoStandsBehind":   (0x803D430, 0x8081000, 0x8080634, 0x841E9A0, 0x8058680),
        "GirlWhoStandsBehindUS": (0x803D410, 0x8080FE0, 0x8080614, 0x841E9A0, 0x80585F0),
        "Emio":                 (0x8052280, 0x8094CBC, 0x8094354, 0x8613AB0, 0x807EF40),
    }[game]
    # Emio sizes the command windows from the localized text every frame.
    x, y, depth, widths = (8, 9, 26, 0x9A6B290) if game == "Emio" else (19, 20, 27, 0)
    back = examine - (0x74 if game == "Emio" else 0x40)
    sites = {
        aim: f'tantei_cursor(&c->x[{x}], &c->x[{y}]);',
        back: 'if (c->x[0]) tantei_search_confirm(NULL);',
        examine: 'tantei_search_confirm(&c->x[0]);',
        menu: (f'tantei_commands(c, RD32(c->x[{depth}]), {row:#x}, '
               f'F_{count:X}, {count:#x}, {widths:#x});'),
    }
    # Title choices and modal dialogs use separate input paths. Intervene
    # immediately before each accepts A, after any keyboard navigation.
    if game == "Emio":
        sites.update({
            0x8040CC8: 'tantei_pause(c, RD64(0x8612380), RD64(0x86123b0), 1);',
            0x8045004: 'tantei_title(c, 0x8613160, c->x[19], RD64(0x8612380), c->x[25]);',
            0x8047B9C: 'tantei_files(c, 0x8613070, RD64(0x8612380), RD64(0x86123b0));',
            0x804AA1C: 'tantei_prompt(M, c->x[20], RD64(0x8612380), c->x[21], 1);',
        })
    else:
        title, prompt, pause, files = {
            "MissingHeir":          (0x802A47C, 0x803A750, 0x802774C, 0x802D72C),
            "MissingHeirUS":        (0x802A44C, 0x803A720, 0x802771C, 0x802D6FC),
            "GirlWhoStandsBehind":   (0x802A5DC, 0x8036E10, 0x802782C, 0x802D8BC),
            "GirlWhoStandsBehindUS": (0x802A5AC, 0x8036DE0, 0x80277FC, 0x802D88C),
        }[game]
        heir = game.startswith("MissingHeir")
        rows, slots, pad = ((0x8422158, 0x8422098, 0x8421B08) if heir else
                            (0x841E160, 0x841E098, 0x841DB08))
        buttons = f'RD64({pad:#x}), RD64({pad - 16:#x})'
        sites[title] = f'tantei_title(c, {rows:#x}, 0, 0, 0);'
        sites[prompt] = f'tantei_prompt(M, c->x[22] - 4, {buttons}, 0);'
        sites[pause] = f'tantei_pause(c, {buttons}, 0);'
        sites[files] = f'tantei_files(c, {slots:#x}, 0, 0);'
    return sites


def tantei_pointer_chunk(sites, text, header):
    changed = False
    for pc in list(sites):
        label = f'\nL_{pc:X}:\n'
        if label in text:
            text = text.replace(label, label + ' ' + sites.pop(pc) + '\n', 1)
            changed = True
    return header + '\n' + text if changed else text


def tantei_image_call(game, text, header):
    # Only replace the call made by the memory-backed texture loader. Other
    # decoder clients can request different layouts or extra metadata.
    sites = {
        "MissingHeir": [(0x80D8D18, 0x80D8410, '0,0')],
        "MissingHeirUS": [(0x80D8C08, 0x80D8300, '0,0')],
        "GirlWhoStandsBehind": [(0x80D5C98, 0x80D5390, '0,0')],
        "GirlWhoStandsBehindUS": [(0x80D5C88, 0x80D5380, '0,0')],
        "Emio": [(0x80E6524, 0x8118060, '1,RD32(c->x[29]+24)'),
                 (0x80E4EE8, 0x80E5950, '2,0')],
    }[game]
    edited = text
    for ret, decoder, layout in sites:
        call = 'c->x[30]=%d; F_%X(c,%d);' % (ret, decoder, decoder)
        fast = 'c->x[30]=%d; tantei_pixels(c,F_%X,%d,%s);' % (ret, decoder, decoder, layout)
        edited = edited.replace(call, fast, 1)
    # Emio clears two 2 MiB draw lists every loading frame. The main NSO imports
    # libc memset through this PLT slot. Keep the guest path for another binding.
    if game == 'Emio':
        for ret in (0x80E9234, 0x80E924C):
            call = 'c->x[30]=%d; F_8219550(c,136418640);' % ret
            clear = ('c->x[30]=%d; if (RD64(0x8611538)==0x14b4ae10) { '
                     'memset(M+c->x[0],0,2097120); c->pc=c->x[30]; '
                     '} else F_8219550(c,136418640);' % ret)
            edited = edited.replace(call, clear, 1)
    return header + '\n' + edited if edited != text else text


# These libpng and zlib leaves only update integer registers, flags and guest memory.
# The guest image and the emulated register file occupy separate allocations. Keeping
# their pointers distinct lets GCC keep loop counters in registers across guest stores.
_png_leaves = {
    "GirlWhoStandsBehind": {0x8122520, 0x81225C0, 0x8122630, 0x81226D0, 0x8122750,
                            0x81278E0, 0x8127B60, 0x8127CA0, 0x81280F0, 0x812AB70},
    "GirlWhoStandsBehindUS": {0x8122510, 0x81225B0, 0x8122620, 0x81226C0, 0x8122740,
                              0x81278D0, 0x8127B50, 0x8127C90, 0x81280E0, 0x812AB60},
    "MissingHeir": {0x81255A0, 0x8125640, 0x81256B0, 0x8125750, 0x81257D0,
                    0x812A950, 0x812ABD0, 0x812AD10, 0x812B160, 0x812DBE0},
    "MissingHeirUS": {0x8125490, 0x8125530, 0x81255A0, 0x8125640, 0x81256C0,
                      0x812A840, 0x812AAC0, 0x812AC00, 0x812B050, 0x812DAD0},
}


# List traversal, shutdown traversal, removal, and insertion respectively.
# Leave the guest's audio event wait and renderer update outside the lock.
_voice_lists = {
    0x808CB20: (0x808CB9C, 0x808CBBC),
    0x808DF40: (0x808DF60, 0x808DF90),
    0x808EAB0: (0x808EAE8, 0x808EB64),
    0x808EC00: (0x808ECC4, 0x808ED78),
}

_voice_offsets = {
    "GirlWhoStandsBehind": 0,
    "GirlWhoStandsBehindUS": -0x10,
    "MissingHeir": 0x3080,
    "MissingHeirUS": 0x2F70,
}


def tantei_remake_function(game, pc, source):
    offset = _voice_offsets[game]
    if pc - offset in _voice_lists:
        start, end = (a + offset for a in _voice_lists[pc - offset])
        guard = (' extern void tantei_voices_enter(int*), tantei_voices_leave(int*);\n'
                 ' int held __attribute__((cleanup(tantei_voices_leave))) = 0;\n'
                 ' if (e > %#x && e < %#x) tantei_voices_enter(&held);\n' % (start, end))
        for label, action in [(start, 'enter'), (end, 'leave')]:
            marker = '\nL_%X:\n' % label
            if source.count(marker) != 1:
                raise ValueError('Missing voice-list boundary at %#x' % label)
            source = source.replace(marker, marker + ' tantei_voices_%s(&held);\n' % action)
        return source.replace(' u8* const M=c->mem;\n', ' u8* const M=c->mem;\n' + guard, 1)
    if pc not in _png_leaves.get(game, ()):
        return source
    # SWR_FN is the compiler's own ABI-compatible prologue for non-aliasing CPU
    # and memory arguments. These leaf routines have no calls into the guest.
    prologue = 'void F_%X(CPU* RESTRICT c, u64 e){\n u8* const M=c->mem;' % pc
    if not source.startswith(prologue):
        return source
    return ('#pragma GCC push_options\n#pragma GCC optimize ("O3")\n' +
            source.replace(prologue, 'SWR_FN(F_%X)' % pc, 1) + '\n#pragma GCC pop_options')

def tantei_simd_helpers(runtime, words):
    # Specialize the existing ARM operations for the instruction shapes in Emio's
    # WebP decoder. Register indices remain dynamic and the original dispatcher
    # handles every other shape, including opcodes beyond the profiled routines.
    src = (pathlib.Path(runtime) / 'cpu_helpers.c').read_text(encoding='utf-8')
    families = re.compile(r'if\(\(w&(0x[0-9A-F]+)u\)==(0x[0-9A-F]+)u\) return (simd_\w+)\(c,w,0\);')
    specialized = 0
    for branch in list(families.finditer(src)):
        mask, value, name = branch.groups()
        if name not in {'simd_3same', 'simd_3diff', 'simd_shimm', 'simd_elem', 'simd_2misc'}:
            continue
        mask, value = int(mask, 16), int(value, 16)
        regs = 0x1f03ff if name in ('simd_3same', 'simd_3diff') else 0x3ff
        keys = sorted({w & ~regs for w in words if w & mask == value})
        if not keys:
            continue
        src = src.replace('static int ' + name + '(', 'SWR_INLINE int ' + name + '(')
        cases = ['case %#xu: return %s(c,(w & %#xu) | %#xu,0);' % (k, name, regs, k) for k in keys]
        # ARM encoding classes overlap. Keep each switch at its original dispatch priority.
        src = src.replace(branch[0], 'if ((w & %#xu) == %#xu) { switch(w & %#xu){\n%s\n'
                          'default: return %s(c,w,0);\n} }' %
                          (mask, value, 0xffffffff ^ regs, '\n'.join(cases), name))
        specialized += 1
    if not specialized:
        raise ValueError('Unexpected SIMD dispatcher in pinned compiler')
    return ('#pragma GCC push_options\n#pragma GCC optimize ("O3")\n' +
            src + '\n#pragma GCC pop_options')


def tantei_module_helpers(runtime, prog):
    words = {prog.word(a) for f in prog.funcs.values()
             if 0x8125000 <= f.start < 0x8132000 or f.start == 0x81617C0
             for a in f.addrs}
    return tantei_simd_helpers(runtime, words)

