// Separate audout (movie audio) from audren (game BGM/SFX) so both 48 kHz
// streams mix in parallel instead of stuffing 96 kHz into one 48 kHz FIFO,
// which backpressured RequestUpdateAudioRenderer to ~1.85 s while holding the
// game's audio mutex (stalling movies to ~0.5 FPS present / ~13 FPS decode).
pub const AUDOUT_MIX_EDITS: &[(&str, &str)] = &[
    (
        "static SwrAudioQueue output_queue;",
        "static SwrAudioQueue output_queue, audout_queue;",
    ),
    (
        "    float pcm[SWR_AUDIO_FRAMES*2];\n    pm_lock(&queue_lock); swr_aq_render(&output_queue,pcm,SWR_AUDIO_FRAMES,g_opt_audio_slowdown); pm_unlock(&queue_lock);\n    host_write(pcm,SWR_AUDIO_FRAMES);",
        "    float pcm[SWR_AUDIO_FRAMES*2], out_pcm[SWR_AUDIO_FRAMES*2];\n    pm_lock(&queue_lock);\n    swr_aq_render(&output_queue,pcm,SWR_AUDIO_FRAMES,g_opt_audio_slowdown);\n    int mix_out = audout_queue.count > 0 || (audout_queue.primed && audout_queue.envelope > 0);\n    if(mix_out){\n      swr_aq_render(&audout_queue,out_pcm,SWR_AUDIO_FRAMES,g_opt_audio_slowdown);\n      if(!audout_queue.count && audout_queue.envelope <= 0){ audout_queue.primed = 0; audout_queue.waiting = 0; }\n    }\n    pm_unlock(&queue_lock);\n    if(mix_out){\n      for(unsigned i=0;i<SWR_AUDIO_FRAMES*2;i++){\n        float s = pcm[i] + out_pcm[i];\n        if(s > 1.f) s = 1.f; else if(s < -1.f) s = -1.f;\n        pcm[i] = s;\n      }\n    }\n    host_write(pcm,SWR_AUDIO_FRAMES);",
    ),
    (
        "  pm_lock(&queue_lock); swr_aq_free(&output_queue); pm_unlock(&queue_lock);",
        "  pm_lock(&queue_lock); swr_aq_free(&output_queue); swr_aq_free(&audout_queue); pm_unlock(&queue_lock);",
    ),
    (
        "  if(host_ready && swr_aq_init(&output_queue,48000)){",
        "  if(host_ready && swr_aq_init(&output_queue,48000) && swr_aq_init(&audout_queue,48000)){",
    ),
    (
        "void swr_audio_submit_at(const float* samples,unsigned frames,u64 sample_end){",
        "void swr_audout_submit_at(const float* samples,unsigned frames,u64 sample_end){\n  (void)sample_end;\n  if(!frames || frames>SWR_AUDIO_FRAMES || audio_stopping()) return;\n  if(!host_ready || !__atomic_load_n(&worker_running,__ATOMIC_ACQUIRE)) return;\n  unsigned done=0;\n  while(done<frames && !audio_stopping()){\n    pm_lock(&queue_lock);\n    if(audio_stopping()){ pm_unlock(&queue_lock); break; }\n    unsigned accepted=swr_aq_push(&audout_queue,samples+done*2,frames-done); pm_unlock(&queue_lock);\n    done+=accepted; if(done<frames) plat_sleep_ns(1000000);\n  }\n}\nvoid swr_audio_submit_at(const float* samples,unsigned frames,u64 sample_end){",
    ),
];

pub const AUDOUT_CALL_EDITS: &[(&str, &str)] = &[(
    "    swr_audio_submit_at(pcm,SWR_AUDIO_FRAMES,a->deadline);",
    "    { extern void swr_audout_submit_at(const float*,unsigned,u64); swr_audout_submit_at(pcm,SWR_AUDIO_FRAMES,a->deadline); }",
)];

// Emio's 25-minute finale anime (mv_anime.webm) is ~773 MiB, exceeding the
// pinned runtime's 300 MiB VP9 indexing cap and causing it to render black.
pub const VIDEO_EDITS: &[(&str, &str)] = &[(
    "if(len<64 || len>(300l<<20)){ fclose(f); return V; }",
    "if(len<64 || len>(1024l<<20)){ fclose(f); return V; }",
)];

// Inactive descriptors can contain a zero ID even while voice zero plays.
// They must not discard its partly consumed streaming buffers between updates.
pub const AUDIO_EDITS: &[(&str, &str)] = &[
    (
        "  int active=0;\n  for(u32 i=0;i<count;i++)",
        "  u8 in_use[NV]={0};\n  for(u32 i=0;i<count;i++){\n    const u8* vi=voices+i*stride; u32 id=rd32(vi);\n    if(vi[9] && id<NV) in_use[id]=1;\n  }\n  int active=0;\n  for(u32 i=0;i<count;i++)",
    ),
    (
        "if(id>=NV) continue; Voice* v=&a->v[id];",
        "if(id>=NV || (!vi[9] && in_use[id])) continue; Voice* v=&a->v[id];",
    ),
];

// Hooks against the pinned SwitchRecomp v190 Windows backend.
pub const INPUT_EDITS: &[(&str, &str)] = &[
    (
        "extern int g_opt_fps;",
        "#include \"tantei_input.h\"\nextern int g_opt_fps;",
    ),
    (
        "if(!strcmp(k,\"fullscreen\"))",
        "if(!strcmp(k,\"input\")) input_profile = !strcmp(v,\"touch\") ? INPUT_TOUCH : !strcmp(v,\"classic\") ? INPUT_CLASSIC : INPUT_DESKTOP;\n  else if(!strcmp(k,\"fullscreen\"))",
    ),
    (
        "static LRESULT CALLBACK wndproc(HWND h, UINT m, WPARAM w, LPARAM l){",
        "static LRESULT CALLBACK wndproc(HWND h, UINT m, WPARAM w, LPARAM l){\n  if(input_mouse(h,m,w,l)) return 0;",
    ),
    ("keys_held|=keymap(w);", "input_key(w, 1);"),
    (
        "if(w==VK_ESCAPE){ g_quit=1; return 0; }",
        r#"if(w==VK_ESCAPE){
      int hidden = g_fullscreen && input_profile==INPUT_CLASSIC;
      if(hidden) ShowCursor(TRUE);
      int answer = MessageBoxW(h, L"Quit this game? Unsaved progress will be lost.",
                               L"Quit game", MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING);
      if(hidden) ShowCursor(FALSE);
      if(answer==IDYES) g_quit=1;
      return 0;
    }"#,
    ),
    ("keys_held&=~keymap(w);", "input_key(w, 0);"),
    (
        "case WM_KILLFOCUS: keys_held=0;",
        "case WM_KILLFOCUS: input_reset();",
    ),
    (
        "u64 k=focused?keys_held:0,",
        "int mouse_lx=0, mouse_ly=0;\n  u64 k=input_poll(focused,&mouse_lx,&mouse_ly),",
    ),
    (
        "if(xget && focused){",
        "if(mouse_lx || mouse_ly){ lx=mouse_lx; ly=mouse_ly; }\n  if(xget && focused){",
    ),
    (
        "ShowCursor(FALSE); g_fullscreen=1;",
        "if(input_profile==INPUT_CLASSIC) ShowCursor(FALSE); g_fullscreen=1;",
    ),
    (
        "ShowCursor(TRUE); g_fullscreen=0;",
        "if(input_profile==INPUT_CLASSIC) ShowCursor(TRUE); g_fullscreen=0;",
    ),
    (
        "(g_fullscreen || (g_mouse_mode",
        "((g_fullscreen && input_profile==INPUT_CLASSIC) || (g_mouse_mode",
    ),
    (
        "cw_text(dc,fs,cw_keys[i][0],64,y,120,28,DT_LEFT,text); cw_text(dc,fs,cw_keys[i][1],170,y,220,28,DT_LEFT,accent); }",
        r#"int desktop=input_profile!=INPUT_CLASSIC;
    cw_text(dc,fs,desktop && i==5 ? "+ menu" : cw_keys[i][0],64,y,120,28,DT_LEFT,text);
    cw_text(dc,fs,desktop && i==5 ? "Tab" : cw_keys[i][1],170,y,220,28,DT_LEFT,accent); }
  if(input_profile==INPUT_DESKTOP && !g_mouse_mode){
    int y=ky+28+7*28;
    cw_text(dc,fs,"Mouse",64,y,120,28,DT_LEFT,text);
    cw_text(dc,fs,"Point and click to select",170,y,230,28,DT_LEFT,accent); }"#,
    ),
];

pub const KEYBOARD_EDITS: &[(&str, &str)] = &[
    (
        "static int am_lib_accessor(SvcObj* o, IpcCtx* c){",
        "#include \"tantei_keyboard.h\"\nstatic int am_lib_accessor(SvcObj* o, IpcCtx* c){",
    ),
    (
        r#"svcobj_new("ILibraryAppletAccessor",am_lib_accessor,0)"#,
        r#"svcobj_new("ILibraryAppletAccessor",am_lib_accessor,in32(c,0)==0x11 ? sizeof(TanteiKeyboard) : 0)"#,
    ),
    (
        "case 20: case 25: case 30: case 100: case 50: case 60: case 150: return 0;",
        r#"case 20: case 25: case 30: case 50: case 60: case 150: return 0;
    case 100: { /* PushInData: second storage is KeyboardConfig */
      TanteiKeyboard* kb=o->data;
      if(o->u[2]==0x11 && !o->u[3] && kb && kb->inputs++==1){
        SvcObj* st=ipc_in_obj(c,0);
        if(st && st->dispatch==storage_disp && st->data){
          StorageData* sd=st->data;
          tantei_keyboard_config(kb,sd->d,sd->size);
        }
        if(st) svcobj_unref(st);
      }
      return 0; }"#,
    ),
    (
        r#"if(id==0x11){ /* swkbd: SwkbdResult { u32 result (0 = OK); u16 text[1002]; } = 0x7D8 bytes. on windows the
                       player types it, anywhere else it's "Player" (keyboard_text= in the ini changes that) */
        u8 r[0x7D8]; memset(r,0,sizeof r); { u16 t[64]; int k=swkbd_default(t,63); memcpy(r+4,t,k*2); }
        /* on windows the player types it in a text box over the game (default text already selected) */
        { extern int plat_text_input(const u16* def, u16* out, int max); u16 def[1002], typed[1002]; memcpy(def,r+4,sizeof def); def[1001]=0;
          int k=plat_text_input(def,typed,32);
          if(k>0){ memset(r+4,0,0x7D4); memcpy(r+4,typed,k*2); LOG("applet: keyboard text typed (%d characters)\n",k); } }
        n=sizeof r; st=am_storage_new(n,r); }"#,
        r#"if(id==0x11){
        extern int tantei_text_input(const u16*, u16*, int, int, const u16*);
        const TanteiKeyboard fallback={0};
        const TanteiKeyboard* kb=o->data ? o->data : &fallback;
        TanteiKeyboardResult r; u16 def[64], typed[TANTEI_KEYBOARD_LIMIT+1];
        swkbd_default(def,63);
        int k=tantei_text_input(def,typed,tantei_keyboard_limit(kb),kb->min_length,kb->header);
        tantei_keyboard_result(&r,kb,typed,k);
        if(!r.status) LOG("applet: keyboard text typed (%d characters)\n",k);
        n=sizeof r; st=am_storage_new(n,&r); }"#,
    ),
];

pub const KEYBOARD_WINDOW_EDITS: &[(&str, &str)] = &[
    (
        "wchar_t txt[1024]; int n, max, all",
        "wchar_t txt[1024]; const wchar_t* header; int n, min_length, max, all",
    ),
    (
        r#"kb_text(d,KB.fb,L"Enter text",10,"#,
        "kb_text(d,KB.fb,KB.header,(int)wcslen(KB.header),",
    ),
    (
        "if(w==VK_RETURN){ KB.res=1;",
        "if(w==VK_RETURN){ if(KB.n>=KB.min_length) KB.res=1;",
    ),
    (
        "if(KB.hover>=0) KB.res= KB.hover? 1 : -1;",
        "if(KB.hover==0 || (KB.hover==1 && KB.n>=KB.min_length)) KB.res= KB.hover? 1 : -1;",
    ),
    (
        "int plat_text_input(const u16* def, u16* out, int max){\n  static int font_done;",
        r#"int tantei_text_input(const u16*, u16*, int, int, const u16*);
int plat_text_input(const u16* def, u16* out, int max){
  return tantei_text_input(def,out,max,0,NULL);
}
int tantei_text_input(const u16* def, u16* out, int max, int min_length, const u16* header){
  static int font_done;"#,
    ),
    (
        "memset(&KB,0,sizeof KB); KB.max=",
        r#"memset(&KB,0,sizeof KB);
  KB.header=header && *header ? (const wchar_t*)header : L"Enter text";
  KB.min_length=min_length; KB.max="#,
    ),
];

pub const VK_READBACK_EDITS: &[(&str, &str)] = &[(
    "static void vkr_stream_incr(u32 id) { vk_release_incr(id); }",
    r#"#include "tantei_vk_readback.h"
static void vkr_stream_incr(u32 id) {
    vk_lock();
    tantei_vk_flush_linear();
    vk_release_incr(id);
    vk_unlock();
}"#,
)];

pub const GL_READBACK_EDITS: &[(&str, &str)] = &[
    (
        "/* 3D RT (tile mode bit 16)",
        "#include \"tantei_gl_readback.h\"\n/* 3D RT (tile mode bit 16)",
    ),
    // Do not reuse a tiled target as a linear one when its size and format match.
    (
        "t->h==h && t->fkey==fkey){ t->last_used=g_frame;",
        "t->h==h && t->fkey==fkey && t->bl==!((tile>>12)&1)){ t->last_used=g_frame;",
    ),
    (
        "t->h==h && t->fkey==fkey && !rv) rv=t;",
        "t->h==h && t->fkey==fkey && t->bl==!((tile>>12)&1) && !rv) rv=t;",
    ),
    (
        "rt_texture(a,rt[2],rt[3],rt[4],rt[5],0)",
        "tantei_gl_color_target(a,rt)",
    ),
    (
        "rt_texture(a,q[2],q[3],q[4],q[5],0)",
        "tantei_gl_color_target(a,q)",
    ),
    // Respect guest byte order for both readback paths and the reverse upload.
    (
        "if(rt_plain(t)) glReadPixels(0,0,(GLsizei)w,(GLsizei)h,GL_RGBA,GL_UNSIGNED_BYTE,px);",
        "if(rt_plain(t)) glReadPixels(0,0,(GLsizei)w,(GLsizei)h,tantei_gl_pixel_order(t),GL_UNSIGNED_BYTE,px);",
    ),
    (
        "if(rt_plain(t)) glReadPixels(0,0,(GLsizei)w,(GLsizei)h,GL_RGBA,GL_UNSIGNED_BYTE,(void*)0);",
        "if(rt_plain(t)) glReadPixels(0,0,(GLsizei)w,(GLsizei)h,tantei_gl_pixel_order(t),GL_UNSIGNED_BYTE,(void*)0);",
    ),
    (
        "glPixelStorei(GL_UNPACK_ROW_LENGTH,0); glTexSubImage2D(GL_TEXTURE_2D,0,0,0,w,h,GL_RGBA,GL_UNSIGNED_BYTE,lin);",
        "glPixelStorei(GL_UNPACK_ROW_LENGTH,0); glTexSubImage2D(GL_TEXTURE_2D,0,0,0,w,h,tantei_gl_pixel_order(t),GL_UNSIGNED_BYTE,lin);",
    ),
    (
        "gpu_submit_now(w.ent,w.n,w.syncpt); cs_kick_async();",
        "gpu_submit_now(w.ent,w.n,w.syncpt); tantei_gl_flush_linear(); cs_kick_async();",
    ),
];

pub const MESSAGE_EDITS: &[(&str, &str)] = &[
    (
        "int logged; } RFile;",
        "int logged; u8* filtered; } RFile;\n#include \"tantei_furigana.h\"",
    ),
    (
        "if(!f->logged){ f->logged=1;",
        "if(!f->logged){ f->filtered = tantei_message_file(f, f->path + g_romdir_len); f->logged=1;",
    ),
    (
        "FILE* fp=rf_open(f->path);",
        "if(f->filtered){ memcpy(d, f->filtered + (off-f->off), n); } else {\n    FILE* fp=rf_open(f->path);",
    ),
    (
        "plat_pread(fp,d,n,off-f->off)<(int)n){ memset(d,0,n); }",
        "plat_pread(fp,d,n,off-f->off)<(int)n){ memset(d,0,n); } }",
    ),
];

// Use the same Switch language table for GetDesiredLanguage and GetLanguageCode.
// The games recognize the modern Chinese script tags (zh-Hans and zh-Hant).
pub const LANGUAGE_EDITS: &[(&str, &str)] = &[
    (
        "static int am_appfn(SvcObj* o, IpcCtx* c){",
        "static const char* current_language(void);\nstatic int am_appfn(SvcObj* o, IpcCtx* c){",
    ),
    (
        "static int set_disp(SvcObj* o, IpcCtx* c){\n  static const char* codes[]=",
        "static const char* const codes[]=",
    ),
    (
        r#""zh-Hant","pt-BR"};"#,
        r#""zh-Hant","pt-BR"};
static const char* current_language(void) {
  int i = g_opt_lang;
  if (i == 6) i = 15;
  if (i == 11) i = 16;
  return codes[i >= 0 && i < 18 ? i : 0];
}
static int set_disp(SvcObj* o, IpcCtx* c){"#,
    ),
    (
        r#"const char* l[]={"ja","en-US","fr","de","it","es","zh-CN","ko","nl","pt","ru","zh-TW","en-GB","fr-CA","es-419"};
      u64 v=0; const char* s=l[g_opt_lang%15];"#,
        "u64 v=0; const char* s=current_language();",
    ),
    (
        "const char* s=codes[g_opt_lang%18];",
        "const char* s=current_language();",
    ),
];

// Use DPI-matched big (taskbar/Alt-Tab) and small (titlebar) icons from RT_GROUP_ICON #1.
pub const ICON_EDITS: &[(&str, &str)] = &[
    (
        "  WNDCLASSA wc={0}; wc.style=CS_OWNDC; wc.lpfnWndProc=wndproc; wc.hInstance=hi; wc.hCursor=LoadCursor(NULL,IDC_ARROW);\n  wc.hIcon=LoadIcon(hi,MAKEINTRESOURCE(1)); if(!wc.hIcon) wc.hIcon=LoadIcon(NULL,IDI_APPLICATION);\n  wc.hbrBackground=(HBRUSH)GetStockObject(BLACK_BRUSH); wc.lpszClassName=\"SwitchRecompWnd\";\n  RegisterClassA(&wc);\n  RECT r={0,0,1280,720}; AdjustWindowRect(&r,WS_OVERLAPPEDWINDOW,FALSE);\n  g_hwnd=CreateWindowA(\"SwitchRecompWnd\",g_title,WS_OVERLAPPEDWINDOW|WS_VISIBLE,CW_USEDEFAULT,CW_USEDEFAULT,r.right-r.left,r.bottom-r.top,NULL,NULL,hi,NULL);",
        "  WNDCLASSEXA wc={sizeof(WNDCLASSEXA)}; wc.style=CS_OWNDC; wc.lpfnWndProc=wndproc; wc.hInstance=hi; wc.hCursor=LoadCursor(NULL,IDC_ARROW);\n  wc.hIcon=(HICON)LoadImageA(hi,MAKEINTRESOURCEA(1),IMAGE_ICON,GetSystemMetrics(SM_CXICON),GetSystemMetrics(SM_CYICON),LR_DEFAULTCOLOR);\n  if(!wc.hIcon) wc.hIcon=LoadIcon(NULL,IDI_APPLICATION);\n  wc.hIconSm=(HICON)LoadImageA(hi,MAKEINTRESOURCEA(1),IMAGE_ICON,GetSystemMetrics(SM_CXSMICON),GetSystemMetrics(SM_CYSMICON),LR_DEFAULTCOLOR);\n  if(!wc.hIconSm) wc.hIconSm=wc.hIcon;\n  wc.hbrBackground=(HBRUSH)GetStockObject(BLACK_BRUSH); wc.lpszClassName=\"SwitchRecompWnd\";\n  RegisterClassExA(&wc);\n  RECT r={0,0,1280,720}; AdjustWindowRect(&r,WS_OVERLAPPEDWINDOW,FALSE);\n  g_hwnd=CreateWindowA(\"SwitchRecompWnd\",g_title,WS_OVERLAPPEDWINDOW|WS_VISIBLE,CW_USEDEFAULT,CW_USEDEFAULT,r.right-r.left,r.bottom-r.top,NULL,NULL,hi,NULL);\n  SendMessageA(g_hwnd,WM_SETICON,ICON_BIG,(LPARAM)wc.hIcon);\n  SendMessageA(g_hwnd,WM_SETICON,ICON_SMALL,(LPARAM)wc.hIconSm);",
    ),
    (
        "  wc.hCursor=LoadCursor(NULL,IDC_ARROW); wc.hbrBackground=NULL; wc.lpszClassName=\"SwitchRecompControls\"; RegisterClassA(&wc);",
        "  wc.hIcon=(HICON)LoadImageA(hi,MAKEINTRESOURCEA(1),IMAGE_ICON,GetSystemMetrics(SM_CXSMICON),GetSystemMetrics(SM_CYSMICON),LR_DEFAULTCOLOR);\n  wc.hCursor=LoadCursor(NULL,IDC_ARROW); wc.hbrBackground=NULL; wc.lpszClassName=\"SwitchRecompControls\"; RegisterClassA(&wc);",
    ),
];
