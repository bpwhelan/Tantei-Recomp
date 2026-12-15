/* Included in the translated texture loader for a matching ExeFS build. */
#include <windows.h>
static void tantei_pixels(CPU* c, GuestFn decode, u64 entry, unsigned codec, u32 height){
    typedef void (*BootDecode)(CPU*,GuestFn,u64,unsigned,u32);
    BootDecode fast=(BootDecode)GetProcAddress(GetModuleHandleW(NULL),"tantei_boot_decode");
    if(fast) fast(c,decode,entry,codec,height);
    else decode(c,entry);
}
