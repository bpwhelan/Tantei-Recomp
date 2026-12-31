/* Included by the Windows runtime after rt.h. Cache only pixels produced by the
   original game decoder, while the game is loading its title screen. */
#include <bcrypt.h>
#include <wchar.h>

static volatile LONG boot_title;
static ULONGLONG boot_deadline;
static LONG boot_hits, boot_misses;

/* Only enable the poll-site shortcuts on the measured base executables. */
static const struct { u64 title; u8 build[20]; u32 poll_bias; int is_remake; } boot_games[] = {
    {0x0100B4500F7AE000ull,{0x88,0xc9,0x30,0x4e,0x66,0xa4,0x1f,0xa1,0x17,0xc2,0x78,0x02,0x4c,0xeb,0x1f,0xe3,0x67,0x88,0xc5,0xc5},0x0000,1},
    {0x010033F0126F4000ull,{0x4b,0x3f,0xea,0xad,0x90,0xed,0xcc,0x12,0xac,0xc2,0x67,0x2e,0x9e,0x1b,0xd7,0xcc,0x29,0x42,0x82,0xa6},0x0110,1},
    {0x010078400F7B0000ull,{0x9d,0x20,0x3a,0x63,0x5a,0x7b,0x25,0xbe,0x45,0xcc,0xbf,0x1a,0xb3,0xee,0x36,0x4f,0xc1,0xbd,0x43,0xed},0x3080,1},
    {0x0100D670126F6000ull,{0x44,0xe3,0x68,0x3b,0x8e,0xfb,0x4e,0x5d,0x5d,0x60,0xbf,0x10,0x8f,0x56,0xd8,0xba,0x9b,0x6c,0x9c,0xcd},0x3090,1},
    {0x0100A9501759E000ull,{0xa6,0x8c,0x14,0x46,0x2e,0x9e,0xc9,0xfd,0x16,0x82,0xf8,0x44,0x8f,0x25,0x35,0x02,0x76,0x88,0x83,0x14},0x0000,0}
};

static void boot_begin(void){
    for(unsigned i=0;i<sizeof(boot_games)/sizeof(boot_games[0]);i++) for(unsigned m=0;m<g_mod->nmods;m++){
        const SwrModInfo* mod=&g_mod->mods[m];
        if(g_title_id==boot_games[i].title && !strcmp(mod->name,"main") && !memcmp(mod->build_id,boot_games[i].build,20)){
            boot_deadline=GetTickCount64()+20000;
            InterlockedExchange(&boot_title,(LONG)i+1);
            return;
        }
    }
}

void tantei_boot_finish(void){
    if(InterlockedExchange(&boot_title,0))
        LOG("Tantei: normal frame pacing; startup textures %ld cached, %ld decoded\n",boot_hits,boot_misses);
}

static int boot_active(void){
    if(!boot_title) return 0;
    if(GetTickCount64()<boot_deadline) return 1;
    tantei_boot_finish();
    return 0;
}

int tantei_file_poll(u64 lr, i64 ns){
    LONG game=boot_title;
    if(game<1 || game>(LONG)(sizeof(boot_games)/sizeof(boot_games[0])) || !boot_games[game-1].is_remake) return 0;
    lr+=boot_games[game-1].poll_bias;
    /* A timer wake for every 1 us chunk pause can cost more than the file read.
       The other two sites poll the read queue and its completion flag. */
    if(!((lr==0x809760c && ns==1000) ||
         ((lr==0x80970d4 || lr==0x809727c) && ns==1000000)) || !boot_active()) return 0;
    if(ns==1000){ u64 end=plat_ns()+1000; while(plat_ns()<end) YieldProcessor(); }
    else plat_sleep_ns(50000);
    return 1;
}

static INIT_ONCE cache_once=INIT_ONCE_STATIC_INIT;
static BCRYPT_ALG_HANDLE cache_sha;
static wchar_t cache_dir[MAX_PATH];

static BOOL CALLBACK cache_init(PINIT_ONCE once,void* arg,void** result){
    (void)once; (void)arg; (void)result;
    DWORD n=GetModuleFileNameW(NULL,cache_dir,MAX_PATH);
    if(!n || n>=MAX_PATH) return TRUE;
    wchar_t* slash=wcsrchr(cache_dir,L'\\');
    if(!slash || slash-cache_dir>MAX_PATH-106) return TRUE;
    wcscpy(slash+1,L"startup-cache");
    if(!CreateDirectoryW(cache_dir,NULL) && GetLastError()!=ERROR_ALREADY_EXISTS) return TRUE;
    BCryptOpenAlgorithmProvider(&cache_sha,BCRYPT_SHA256_ALGORITHM,NULL,0);
    return TRUE;
}

static int cache_hash(const void* data,DWORD size,u8 digest[32]){
    BCRYPT_HASH_HANDLE h;
    if(BCryptCreateHash(cache_sha,&h,NULL,0,NULL,0,0)<0) return 0;
    int ok=BCryptHashData(h,(PUCHAR)data,size,0)>=0 && BCryptFinishHash(h,digest,32,0)>=0;
    BCryptDestroyHash(h);
    return ok;
}

static u32 cache_rd32(const u8* p){
    u32 v;
    memcpy(&v,p,4);
    return v;
}

static u32 cache_lz4_hash(u32 v){
    return (v*2654435761u)>>18;
}

static u32 cache_lz4_emit_len(u8* dst,u32 op,u32 len){
    while(len>=255){ dst[op++]=255; len-=255; }
    dst[op++]=(u8)len;
    return op;
}

/* Pure-C LZ4 block codec so startup-cache does not depend on cabinet.dll's
   Windows Compression API (which Wine/Proton leaves as an unimplemented stub). */
static u32 cache_lz4_compress(const u8* src,u32 slen,u8* dst,u32 cap){
    if(!slen || !cap) return 0;
    u32 op=0,anchor=0;
    if(slen>=13){
        u32* tab=calloc(16384,sizeof(u32));
        if(!tab) return 0;
        u32 mflimit=slen-12,matchlimit=slen-5;
        tab[cache_lz4_hash(cache_rd32(src))]=0;
        u32 ip=1;
        for(;;){
            u32 ref,step=1,search=1u<<6;
            for(;;){
                if(ip>=mflimit) goto tail;
                u32 v=cache_rd32(src+ip);
                u32 h=cache_lz4_hash(v);
                ref=tab[h];
                tab[h]=ip;
                if(ip>ref && ip-ref<=65535 && cache_rd32(src+ref)==v) break;
                if(step>mflimit-ip) goto tail;
                ip+=step;
                step=(search++)>>6;
            }
            while(ip>anchor && ref>0 && src[ip-1]==src[ref-1]){ ip--; ref--; }
            u32 lit=ip-anchor;
            u32 ml=4;
            while(ip+ml+8<=matchlimit){
                u64 a,b;
                memcpy(&a,src+ref+ml,8);
                memcpy(&b,src+ip+ml,8);
                if(a!=b){ ml+=(u32)__builtin_ctzll(a^b)>>3; goto matched; }
                ml+=8;
            }
            while(ip+ml<matchlimit && src[ref+ml]==src[ip+ml]) ml++;
        matched:;
            u32 mc=ml-4;
            u32 need=1+(lit>=15?(lit-15)/255+1:0)+lit+2+(mc>=15?(mc-15)/255+1:0);
            if(need>cap-op){ free(tab); return 0; }
            dst[op++]=(u8)(((lit>=15?15:lit)<<4)|(mc>=15?15:mc));
            if(lit>=15) op=cache_lz4_emit_len(dst,op,lit-15);
            if(lit){ memcpy(dst+op,src+anchor,lit); op+=lit; }
            u32 off=ip-ref;
            dst[op++]=(u8)off;
            dst[op++]=(u8)(off>>8);
            if(mc>=15) op=cache_lz4_emit_len(dst,op,mc-15);
            ip+=ml;
            anchor=ip;
            if(ip>=mflimit) break;
            tab[cache_lz4_hash(cache_rd32(src+ip-2))]=ip-2;
        }
    tail:
        free(tab);
    }
    u32 lit=slen-anchor;
    u32 need=1+(lit>=15?(lit-15)/255+1:0)+lit;
    if(need>cap-op) return 0;
    dst[op++]=(u8)((lit>=15?15:lit)<<4);
    if(lit>=15) op=cache_lz4_emit_len(dst,op,lit-15);
    if(lit){ memcpy(dst+op,src+anchor,lit); op+=lit; }
    return op;
}

static int cache_lz4_decompress(const u8* src,u32 slen,u8* dst,u32 dlen){
    u32 i=0,o=0;
    while(i<slen){
        u8 tok=src[i++];
        u32 lit=tok>>4;
        if(lit==15){
            u8 b;
            do{
                if(i>=slen) return 0;
                b=src[i++];
                if(lit>dlen-o || b>(dlen-o)-lit) return 0;
                lit+=b;
            }while(b==255);
        }
        if(lit>slen-i || lit>dlen-o) return 0;
        if(lit){ memcpy(dst+o,src+i,lit); i+=lit; o+=lit; }
        if(i==slen) break;
        if(slen-i<2) return 0;
        u32 off=(u32)src[i]|((u32)src[i+1]<<8);
        i+=2;
        if(!off || off>o) return 0;
        u32 m=(tok&15)+4;
        if((tok&15)==15){
            u8 b;
            do{
                if(i>=slen) return 0;
                b=src[i++];
                if(m>dlen-o || b>(dlen-o)-m) return 0;
                m+=b;
            }while(b==255);
        }
        if(m>dlen-o) return 0;
        if(off>=m){
            memcpy(dst+o,dst+o-off,m);
            o+=m;
        } else if(off==1){
            memset(dst+o,dst[o-1],m);
            o+=m;
        } else {
            u32 rep=off;
            while(m){
                u32 chunk=rep<m?rep:m;
                memcpy(dst+o,dst+o-rep,chunk);
                o+=chunk;
                m-=chunk;
                if(rep<=(1u<<16)) rep<<=1;
            }
        }
    }
    return o==dlen;
}

/* SHA-256 of the compressed payload also detects a torn/corrupt cache before
   any of its pixels reach the game. The original decoder is always available. */
static int cache_load(const wchar_t* path,u8* pixels,DWORD bytes){
    FILE* f=_wfopen(path,L"rb");
    if(!f) return 0;
    u8 saved[32],actual[32]; long len=0; int ok=0;
    if(fseek(f,0,SEEK_END)==0) len=ftell(f);
    rewind(f);
    if(len>32 && (unsigned long)len-32<=bytes && fread(saved,1,32,f)==32){
        DWORD n=(DWORD)len-32;
        u8* packed=malloc(n);
        if(packed && fread(packed,1,n,f)==n && cache_hash(packed,n,actual) && !memcmp(saved,actual,32))
            ok=cache_lz4_decompress(packed,n,pixels,bytes);
        free(packed);
    }
    fclose(f);
    return ok;
}

static void cache_store(const wchar_t* path,const u8* pixels,DWORD bytes){
    u8* packed=malloc(bytes);
    u32 n=packed?cache_lz4_compress(pixels,bytes,packed,bytes):0;
    u8 digest[32];
    if(n && cache_hash(packed,n,digest)){
        wchar_t tmp[MAX_PATH];
        if(GetTempFileNameW(cache_dir,L"img",0,tmp)){
            FILE* f=_wfopen(tmp,L"wb");
            if(f){
                int ok=fwrite(digest,1,32,f)==32 && fwrite(packed,1,n,f)==n;
                if(fclose(f)==0 && ok) MoveFileExW(tmp,path,MOVEFILE_REPLACE_EXISTING);
            }
            DeleteFileW(tmp);
        }
    }
    free(packed);
}

static u32 boot_be32(const u8* p){
    return (u32)p[0]<<24 | (u32)p[1]<<16 | (u32)p[2]<<8 | p[3];
}

__declspec(dllexport) void tantei_boot_decode(CPU* c,GuestFn decode,u64 entry,unsigned codec,u32 height){
    const int webp=codec==1;
    u64 dst=c->x[webp?2:0], capacity=(u32)c->x[webp?3:1];
    u64 src=c->x[webp?0:2], size=(u32)c->x[webp?1:3];
    if(!boot_active() || !src || size<33 || size>(64u<<20) || src>=AS_SIZE || size>AS_SIZE-src) goto original;
    u8* input=c->mem+src;
    u64 bytes,layout;
    if(webp){
        u32 stride=(u32)c->x[4];
        if(!stride || (stride&3) || memcmp(input,"RIFF",4) || memcmp(input+8,"WEBP",4)) goto original;
        bytes=(u64)stride*height; layout=stride;
    } else {
        if(memcmp(input,"\x89PNG\r\n\x1a\n",8) || memcmp(input+12,"IHDR",4)
            || input[24]!=8 || input[25]!=6 || c->x[4]) goto original;
        /* The remakes' eight-argument decoder also accepts format and optional
           output parameters. Emio's five-argument decoder ends at x4. */
        if(codec==0 && (c->x[5] || c->x[6] || c->x[7])) goto original;
        u32 w=boot_be32(input+16),h=boot_be32(input+20);
        if(w>32768 || h>32768) goto original;
        bytes=(u64)w*h*4; layout=w*4;
        if(bytes!=capacity) goto original;
    }
    if(!dst || bytes<16384 || bytes>(128u<<20) || bytes>capacity || dst>=AS_SIZE || bytes>AS_SIZE-dst) goto original;
    InitOnceExecuteOnce(&cache_once,cache_init,NULL,NULL);
    u8 hash[32];
    if(!cache_sha || !cache_hash(input,(DWORD)size,hash)) goto original;
    wchar_t path[MAX_PATH],hex[65];
    for(int i=0;i<32;i++) swprintf(hex+2*i,3,L"%02x",(unsigned)hash[i]);
    if(swprintf(path,MAX_PATH,L"%ls\\v2-%u-%x-%x-%ls",cache_dir,codec,(u32)layout,(u32)bytes,hex)<0) goto original;
    u8* pixels=c->mem+dst;
    if(cache_load(path,pixels,(DWORD)bytes)){
        InterlockedIncrement(&boot_hits);
        c->x[0]=webp?dst:0; c->pc=c->x[30]; return;
    }
    u64 ret=c->x[30];
    decode(c,entry);
    if(c->pc==ret && (webp?c->x[0]==dst:c->x[0]==0)){
        InterlockedIncrement(&boot_misses);
        cache_store(path,pixels,(DWORD)bytes);
    }
    return;
original:
    decode(c,entry);
}
